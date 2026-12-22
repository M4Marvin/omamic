mod capture;

use super::mic::{Control, render};
use crate::audio::supervisor::{
    AudioBackend, AudioSupervisor, BoxError, ServeOutcome, SupervisorAction, SupervisorEvent,
    SupervisorState, classify_serve_outcome,
};
use crate::log::{debug, error, info, warning};
use crate::server::{
    ActiveAdmit, ActiveSequencer, AudioHardware, CaptureCommand, CaptureOperation, Demand,
    route_reply_open,
};
use omamic_core::pcm::{self, PcmConsumer};
use omamic_core::protocol::Route;
use omamic_core::wake::Wake;
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use spa::param::audio::{AudioFormat, AudioInfoRaw};
use std::cell::{Cell, RefCell};
use std::error::Error;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone)]
pub struct CommandSender {
    commands: pw::channel::Sender<CaptureCommand>,
    power_resume: Option<pw::channel::Sender<()>>,
}

impl CommandSender {
    pub(super) fn new(
        commands: pw::channel::Sender<CaptureCommand>,
        power_resume: pw::channel::Sender<()>,
    ) -> Self {
        Self {
            commands,
            power_resume: Some(power_resume),
        }
    }

    #[cfg(test)]
    pub(crate) fn from_commands(commands: pw::channel::Sender<CaptureCommand>) -> Self {
        Self {
            commands,
            power_resume: None,
        }
    }

    pub fn send(&self, command: CaptureCommand) -> std::result::Result<(), CaptureCommand> {
        self.commands.send(command)
    }

    pub fn notify_power_resume(&self) {
        if let Some(power_resume) = &self.power_resume {
            let _ = power_resume.send(());
        }
    }
}

fn dispatch_supervisor(
    supervisor: &RefCell<AudioSupervisor>,
    ui: Option<&crate::ui_state::UiState>,
    event: SupervisorEvent,
) {
    let (action, label, generation, state_summary) = {
        let mut sup = supervisor.borrow_mut();
        let action = sup.transition(event);
        let summary = match sup.state() {
            SupervisorState::Stopped => "stopped".to_owned(),
            SupervisorState::Starting => "starting".to_owned(),
            SupervisorState::Running {
                endpoint_id,
                generation,
            } => format!("running(gen={generation}, endpoint={endpoint_id:?})"),
            SupervisorState::Rebinding { reason, attempt } => {
                format!("rebinding(attempt={attempt}, reason={reason})")
            }
            SupervisorState::Faulted { code, remediation } => {
                format!("faulted(code={code}, remediation={remediation})")
            }
        };
        (action, sup.state_label(), sup.generation(), summary)
    };
    if let Some(ui) = ui {
        ui.set_audio_state(label);
    }
    match action {
        SupervisorAction::None => {}
        SupervisorAction::StartBackend => debug!("audio supervisor: {state_summary}"),
        SupervisorAction::RebindAfter { delay, attempt } => {
            info!(
                "audio supervisor: {state_summary}; retry attempt {attempt} in {} ms (gen={generation})",
                delay.as_millis()
            );
        }
        SupervisorAction::PauseForSuspend => debug!("audio supervisor: {state_summary}"),
        SupervisorAction::ResumeAfterSettle { settle } => {
            info!(
                "audio supervisor: {state_summary}; settling for {} ms",
                settle.as_millis()
            );
        }
        SupervisorAction::EmitFault { code, remediation } => {
            error!("audio supervisor fault [{code}]: {remediation}");
        }
        SupervisorAction::Shutdown => info!("audio supervisor: {state_summary}"),
    }
}

#[derive(Clone)]
struct LoopExit {
    stopped: Rc<Cell<bool>>,
    fatal: Rc<RefCell<Option<String>>>,
    core_fault: Rc<RefCell<Option<String>>>,
    mic_fault: Rc<RefCell<Option<String>>>,
}

impl LoopExit {
    fn new(stopped: &Rc<Cell<bool>>) -> Self {
        Self {
            stopped: stopped.clone(),
            fatal: Rc::new(RefCell::new(None)),
            core_fault: Rc::new(RefCell::new(None)),
            mic_fault: Rc::new(RefCell::new(None)),
        }
    }

    fn should_run(&self) -> bool {
        !self.stopped.get()
            && self.fatal.borrow().is_none()
            && self.core_fault.borrow().is_none()
            && self.mic_fault.borrow().is_none()
    }

    fn run_if_alive(&self, mainloop: &pw::main_loop::MainLoopRc) {
        if self.should_run() {
            mainloop.run();
        }
    }

    fn classify(
        &self,
        engine_finish: std::result::Result<(), BoxError>,
        fallback_err: Option<BoxError>,
    ) -> ServeOutcome {
        let core_fault = self.core_fault.borrow_mut().take();
        let mic_fault = self.mic_fault.borrow_mut().take();
        let backend_err = core_fault
            .or(mic_fault)
            .map(|fault| -> BoxError { fault.into() })
            .or(fallback_err);
        classify_serve_outcome(
            self.fatal.borrow_mut().take(),
            engine_finish,
            self.stopped.get(),
            backend_err,
        )
    }
}

pub struct PipeWireBackend {
    _signals: (
        pw::loop_::SignalSource<'static>,
        pw::loop_::SignalSource<'static>,
    ),
    mainloop: pw::main_loop::MainLoopRc,
    stopped: Rc<Cell<bool>>,
    claim: crate::server::Claim,
    route: Option<Route>,
    trusted: Option<bool>,
    supervisor: Rc<RefCell<AudioSupervisor>>,
    last_ui: Option<Arc<crate::ui_state::UiState>>,
}

impl PipeWireBackend {
    pub fn new(
        claim: crate::server::Claim,
        route: Option<Route>,
        trusted: Option<bool>,
    ) -> Result<Self> {
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None)?;
        let stopped = Rc::new(Cell::new(false));
        let on_signal = || {
            let stopped = stopped.clone();
            let mainloop = mainloop.clone();
            move || {
                stopped.set(true);
                mainloop.quit();
            }
        };
        let term = mainloop
            .loop_()
            .add_signal_local(pw::loop_::Signal::TERM, on_signal());
        let int = mainloop
            .loop_()
            .add_signal_local(pw::loop_::Signal::INT, on_signal());
        // SAFETY: the backend stores `mainloop` beside these sources and drops
        // `_signals` first, so the loop outlives every source.
        let term = unsafe {
            std::mem::transmute::<pw::loop_::SignalSource<'_>, pw::loop_::SignalSource<'static>>(
                term,
            )
        };
        // SAFETY: same invariant as `term` above.
        let int = unsafe {
            std::mem::transmute::<pw::loop_::SignalSource<'_>, pw::loop_::SignalSource<'static>>(
                int,
            )
        };
        Ok(Self {
            _signals: (term, int),
            mainloop,
            stopped,
            claim,
            route,
            trusted,
            supervisor: Rc::new(RefCell::new(AudioSupervisor::new())),
            last_ui: None,
        })
    }
}

impl AudioBackend for PipeWireBackend {
    fn name(&self) -> &'static str {
        "PipeWire"
    }

    fn serve_once(&mut self) -> ServeOutcome {
        if self.stopped.get() {
            dispatch_supervisor(
                &self.supervisor,
                self.last_ui.as_deref(),
                SupervisorEvent::Stop,
            );
            return ServeOutcome::CleanStop;
        }
        serve(
            &self.claim,
            &self.mainloop,
            &self.stopped,
            self.route.as_ref(),
            self.trusted,
            &self.supervisor,
            &mut self.last_ui,
        )
    }

    fn wait_for_retry(&mut self, delay: Duration) -> bool {
        if self.stopped.get() {
            dispatch_supervisor(
                &self.supervisor,
                self.last_ui.as_deref(),
                SupervisorEvent::Stop,
            );
            return true;
        }
        dispatch_supervisor(
            &self.supervisor,
            self.last_ui.as_deref(),
            SupervisorEvent::AudioServerRestart {
                reason: "pipewire_retry".into(),
            },
        );
        let deadline = Instant::now() + delay;
        loop {
            if self.stopped.get() {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let mainloop = self.mainloop.clone();
            let timer = mainloop.loop_().add_timer({
                let mainloop = mainloop.clone();
                move |_| mainloop.quit()
            });
            if let Err(error) = timer.update_timer(Some(remaining), None).into_result() {
                warning!("PipeWire retry timer failed: {error}");
                while !self.stopped.get() {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    std::thread::sleep(remaining.min(Duration::from_millis(50)));
                }
                return self.stopped.get();
            }
            if self.stopped.get() {
                break;
            }
            mainloop.run();
            if self.stopped.get() {
                break;
            }
        }
        self.stopped.get()
    }
}

fn serve(
    claim: &crate::server::Claim,
    mainloop: &pw::main_loop::MainLoopRc,
    stopped: &Rc<Cell<bool>>,
    route: Option<&Route>,
    trusted: Option<bool>,
    supervisor: &Rc<RefCell<AudioSupervisor>>,
    last_ui: &mut Option<Arc<crate::ui_state::UiState>>,
) -> ServeOutcome {
    let exit = LoopExit::new(stopped);
    let saved = crate::server::load_startup_settings(claim);
    let trusted_override = trusted;
    let route = route
        .cloned()
        .unwrap_or_else(|| crate::server::core_route(&saved.settings.route));
    let route_state = crate::server::state_route(&route);
    let label = crate::server::saved_label(&saved.settings, &route_state);
    let paired_empty = saved.paired_empty;
    let ui = {
        let ui = crate::ui_state::UiState::new(true);
        ui.set_paired_empty(paired_empty);
        ui
    };
    *last_ui = Some(ui.clone());
    dispatch_supervisor(supervisor, Some(&ui), SupervisorEvent::Start);
    let context = match pw::context::ContextRc::new(mainloop, None) {
        Ok(context) => context,
        Err(error) => {
            dispatch_supervisor(
                supervisor,
                Some(&ui),
                SupervisorEvent::Fault {
                    code: "pipewire_context".into(),
                    remediation: error.to_string(),
                },
            );
            return exit.classify(Ok(()), Some(error.into()));
        }
    };
    let core = match context.connect_rc(None) {
        Ok(core) => core,
        Err(error) => {
            dispatch_supervisor(
                supervisor,
                Some(&ui),
                SupervisorEvent::AudioServerRestart {
                    reason: format!("pipewire_connect:{error}"),
                },
            );
            return exit.classify(Ok(()), Some(error.into()));
        }
    };
    let _core_listener = watch_core(&core, mainloop, &exit, supervisor, &ui);
    let graph = match capture::Graph::new(&core, mainloop) {
        Ok(graph) => Rc::new(graph),
        Err(error) => {
            dispatch_supervisor(
                supervisor,
                Some(&ui),
                SupervisorEvent::AudioServerRestart {
                    reason: format!("pipewire_graph:{error}"),
                },
            );
            return exit.classify(Ok(()), Some(error));
        }
    };
    if !exit.should_run() {
        dispatch_supervisor(supervisor, Some(&ui), SupervisorEvent::Stop);
        return exit.classify(Ok(()), None);
    }
    let wake = match Wake::try_new() {
        Ok(wake) => wake,
        Err(error) => return exit.classify(Ok(()), Some(error.into())),
    };
    let capture_active = Rc::new(Cell::new(false));
    let capture_env = capture::CaptureEnv {
        mainloop: mainloop.clone(),
        active: capture_active.clone(),
        on_rebinding: {
            let supervisor = supervisor.clone();
            let ui = ui.clone();
            Rc::new(move |reason, _attempt| {
                dispatch_supervisor(
                    &supervisor,
                    Some(&ui),
                    SupervisorEvent::AudioServerRestart {
                        reason: reason.to_owned(),
                    },
                );
            })
        },
        on_running: {
            let supervisor = supervisor.clone();
            let ui = ui.clone();
            Rc::new(move |endpoint_id| {
                dispatch_supervisor(
                    &supervisor,
                    Some(&ui),
                    SupervisorEvent::Running { endpoint_id },
                );
            })
        },
        on_fault: {
            let supervisor = supervisor.clone();
            let ui = ui.clone();
            Rc::new(move |code, remediation| {
                dispatch_supervisor(
                    &supervisor,
                    Some(&ui),
                    SupervisorEvent::Fault { code, remediation },
                );
            })
        },
    };
    let (capture, opened) = match capture::open(&core, &graph, &capture_env, &route, wake.clone()) {
        Ok((mut capture, opened)) => {
            capture.commit_watch(&graph);
            (Some(capture), Some(opened))
        }
        Err(error) => {
            warning!(
                "desktop output capture unavailable at startup ({error}); playback will reject with RouteConflict until a valid route is opened"
            );
            let endpoint_id = match &route {
                Route::Mirror { name: Some(name) } => name.clone(),
                Route::Mirror { name: None } => "default".to_owned(),
            };
            dispatch_supervisor(
                supervisor,
                Some(&ui),
                SupervisorEvent::DeviceUnplugged {
                    endpoint_id,
                    fallback_available: true,
                },
            );
            (None, None)
        }
    };
    let capture_slot = Rc::new(RefCell::new(capture));
    let (commands, operations) = pw::channel::channel::<CaptureCommand>();
    let (power_resume_tx, power_resume_rx) = pw::channel::channel::<()>();
    let commands_attachment = operations.attach(
        mainloop.loop_(),
        answer(
            core.clone(),
            graph.clone(),
            capture_env,
            capture_slot.clone(),
            capture_active.clone(),
            wake.clone(),
        ),
    );
    let last_followed = Rc::new(RefCell::new(graph.followed()));
    let _power_resume_attachment = power_resume_rx.attach(mainloop.loop_(), {
        let graph = graph.clone();
        let capture_slot = capture_slot.clone();
        let capture_active = capture_active.clone();
        let supervisor = supervisor.clone();
        let ui = ui.clone();
        let last_followed = last_followed.clone();
        move |()| {
            let needs_suspend = !matches!(
                supervisor.borrow().state(),
                SupervisorState::Rebinding { reason, .. } if reason == "power_suspend"
            );
            if needs_suspend {
                dispatch_supervisor(&supervisor, Some(&ui), SupervisorEvent::PowerSuspend);
            }
            dispatch_supervisor(&supervisor, Some(&ui), SupervisorEvent::PowerResume);
            let followed = graph.followed();
            let default_changed = *last_followed.borrow() != followed;
            if default_changed {
                *last_followed.borrow_mut() = followed.clone();
                dispatch_supervisor(
                    &supervisor,
                    Some(&ui),
                    SupervisorEvent::DefaultDeviceChanged {
                        endpoint_id: followed.clone(),
                    },
                );
            }
            let mut healthy = true;
            if let Some(capture) = capture_slot.borrow_mut().as_mut() {
                match capture.revalidate_follow(&graph, capture_active.get()) {
                    Ok(is_healthy) => healthy = is_healthy,
                    Err(error) => {
                        healthy = false;
                        warning!("capture follow revalidate after wake failed: {error}");
                    }
                }
            }
            if let Some(event) = wake_recovery_event(healthy, default_changed, followed) {
                dispatch_supervisor(&supervisor, Some(&ui), event);
            }
        }
    });
    let (producer, consumer) = pcm::channel();
    let control = Arc::new(Control::default());
    let (demand, demands) = rtrb::RingBuffer::new(8);
    let backend_closed = Arc::new(AtomicBool::new(false));
    let mic_available = Arc::new(AtomicBool::new(true));
    let hardware = AudioHardware {
        rig: crate::media_pump::SessionAudioRig {
            mic: producer,
            demand: demands,
            wake: wake.clone(),
            reset: control.reset.clone(),
            capture: opened,
        },
        mic_available: mic_available.clone(),
        route: route_state.clone(),
        label,
        outputs: graph.changes(),
        commands: crate::audio::CommandSender::PipeWire(CommandSender::new(
            commands,
            power_resume_tx,
        )),
        command_slots: Arc::new(tokio::sync::Semaphore::new(8)),
        backend_closed: backend_closed.clone(),
        loaded: saved,
        trusted_override,
        ui: ui.clone(),
    };
    let (failed, failure) = pw::channel::channel::<String>();
    let _failure = failure.attach(mainloop.loop_(), {
        let (mainloop, fatal) = (mainloop.clone(), exit.fatal.clone());
        let supervisor = supervisor.clone();
        let ui = ui.clone();
        move |message: String| {
            dispatch_supervisor(
                &supervisor,
                Some(&ui),
                SupervisorEvent::Fault {
                    code: "engine_fatal".into(),
                    remediation: message.clone(),
                },
            );
            *fatal.borrow_mut() = Some(message);
            mainloop.quit();
        }
    });
    let failed = move |message: String| {
        let _ = failed.send(message);
    };
    let network = match crate::server::start(claim, hardware, failed) {
        Ok(network) => Some(network),
        Err(error) => {
            dispatch_supervisor(
                supervisor,
                Some(&ui),
                SupervisorEvent::Fault {
                    code: "server_start".into(),
                    remediation: error.to_string(),
                },
            );
            return exit.classify(Ok(()), Some(error));
        }
    };
    if !exit.should_run() {
        backend_closed.store(true, Ordering::Release);
        drop(commands_attachment);
        drop(capture_slot.borrow_mut().take());
        let finished = network.map_or(Ok(()), crate::server::Network::finish);
        control.report();
        dispatch_supervisor(supervisor, Some(&ui), SupervisorEvent::Stop);
        return exit.classify(finished, None);
    }
    let priority = claim.default_priority().unwrap_or(500);
    let on_available = {
        let mic_available = mic_available.clone();
        let ui = ui.clone();
        let supervisor = supervisor.clone();
        Box::new(move |available: bool| {
            mic_available.store(available, Ordering::Release);
            ui.set_mic_available(available);
            if available {
                dispatch_supervisor(
                    &supervisor,
                    Some(&ui),
                    SupervisorEvent::Running {
                        endpoint_id: Some("omamic.microphone".into()),
                    },
                );
            }
        })
    };
    let on_unconnected = {
        let supervisor = supervisor.clone();
        let ui = ui.clone();
        Box::new(move || {
            dispatch_supervisor(
                &supervisor,
                Some(&ui),
                SupervisorEvent::AudioServerRestart {
                    reason: "microphone_unconnected".into(),
                },
            );
        })
    };
    let on_error = {
        let supervisor = supervisor.clone();
        let ui = ui.clone();
        Box::new(move |message: String| {
            dispatch_supervisor(
                &supervisor,
                Some(&ui),
                SupervisorEvent::Fault {
                    code: "microphone_error".into(),
                    remediation: message,
                },
            );
        })
    };
    let microphone = match Microphone::open(
        &core,
        mainloop,
        &control,
        consumer,
        demand,
        wake,
        MicCallbacks {
            exit: exit.clone(),
            priority,
            on_available,
            on_unconnected,
            on_error,
        },
    ) {
        Ok(microphone) => microphone,
        Err(error) => {
            backend_closed.store(true, Ordering::Release);
            drop(commands_attachment);
            drop(capture_slot.borrow_mut().take());
            let finished = network.map_or(Ok(()), crate::server::Network::finish);
            control.report();
            dispatch_supervisor(
                supervisor,
                Some(&ui),
                SupervisorEvent::Fault {
                    code: "microphone_open".into(),
                    remediation: error.to_string(),
                },
            );
            return exit.classify(finished, Some(error));
        }
    };
    exit.run_if_alive(mainloop);
    backend_closed.store(true, Ordering::Release);
    drop(commands_attachment);
    drop(capture_slot.borrow_mut().take());
    drop(microphone);
    let finished = network.map_or(Ok(()), crate::server::Network::finish);
    control.report();
    if exit.stopped.get() {
        dispatch_supervisor(supervisor, Some(&ui), SupervisorEvent::Stop);
    }
    exit.classify(
        finished,
        Some("PipeWire main loop exited unexpectedly".into()),
    )
}
fn watch_core(
    core: &pw::core::CoreRc,
    mainloop: &pw::main_loop::MainLoopRc,
    exit: &LoopExit,
    supervisor: &Rc<RefCell<AudioSupervisor>>,
    ui: &Arc<crate::ui_state::UiState>,
) -> pw::core::Listener {
    let mainloop = mainloop.clone();
    let core_fault = exit.core_fault.clone();
    let supervisor = supervisor.clone();
    let ui = ui.clone();
    core.add_listener_local()
        .error(move |id, _, res, message| {
            if core_failure_requires_restart(id, res) {
                error!("PipeWire core error {res}: {message}");
                dispatch_supervisor(
                    &supervisor,
                    Some(&ui),
                    SupervisorEvent::AudioServerRestart {
                        reason: format!("pipewire_core_error:{res}"),
                    },
                );
                *core_fault.borrow_mut() = Some(format!("PipeWire core error {res}: {message}"));
                mainloop.quit();
            }
        })
        .register()
}

fn answer(
    core: pw::core::CoreRc,
    graph: Rc<capture::Graph>,
    capture_env: capture::CaptureEnv,
    capture: Rc<RefCell<Option<capture::Capture>>>,
    capture_active: Rc<Cell<bool>>,
    wake: Wake,
) -> impl Fn(CaptureCommand) {
    let active_seq = RefCell::new(ActiveSequencer::new());
    move |(ticket, operation, _permit)| {
        if ticket.is_cancelled() {
            return;
        }
        match operation {
            CaptureOperation::Active(active, reply) => {
                let applied = match active_seq.borrow_mut().admit(&ticket) {
                    ActiveAdmit::Cancelled => return,
                    ActiveAdmit::Stale => false,
                    ActiveAdmit::Apply => match capture.borrow().as_ref() {
                        Some(capture) => capture.set_active(active).is_ok(),
                        None => super::active_without_capture_result(),
                    },
                };
                if !active || applied {
                    capture_active.set(active);
                }
                let _ = reply.send(applied);
            }
            CaptureOperation::Inventory(reply) => {
                if !reply.is_closed() {
                    let _ = reply.send(Ok(graph.endpoints()));
                }
            }
            CaptureOperation::Route(route, reply) => {
                if !route_reply_open(&ticket, &reply) {
                    return;
                }
                match capture::open(&core, &graph, &capture_env, &route, wake.clone()) {
                    Ok((mut next, opened)) => {
                        if !route_reply_open(&ticket, &reply) {
                            drop(next);
                            return;
                        }
                        if capture_active.get()
                            && let Err(error) = next.set_active(true)
                        {
                            warning!("capture route activation failed: {error}");
                            drop(next);
                            let _ = reply.send(None);
                            return;
                        }
                        if !route_reply_open(&ticket, &reply) {
                            drop(next);
                            return;
                        }
                        next.commit_watch(&graph);
                        let old = capture.borrow_mut().replace(next);
                        drop(old);
                        let _ = reply.send(Some(opened));
                    }
                    Err(error) => {
                        warning!("capture route unavailable: {error}");
                        let _ = reply.send(None);
                    }
                }
            }
        }
    }
}

struct MicCallbacks {
    exit: LoopExit,
    priority: i32,
    on_available: Box<dyn Fn(bool)>,
    on_unconnected: Box<dyn Fn()>,
    on_error: Box<dyn Fn(String)>,
}

struct Microphone<'c> {
    _state: pw::stream::StreamListener<()>,
    _process: pw::stream::StreamListener<PcmConsumer>,
    stream: pw::stream::StreamBox<'c>,
}

impl Drop for Microphone<'_> {
    fn drop(&mut self) {
        let _ = self.stream.disconnect();
    }
}

impl<'c> Microphone<'c> {
    fn open(
        core: &'c pw::core::CoreRc,
        mainloop: &pw::main_loop::MainLoopRc,
        control: &Arc<Control>,
        consumer: PcmConsumer,
        demand: rtrb::Producer<Demand>,
        wake: Wake,
        callbacks: MicCallbacks,
    ) -> Result<Self> {
        let priority_str = callbacks.priority.to_string();
        let stream = pw::stream::StreamBox::new(
            core,
            "omamic Microphone",
            properties! {
                "node.name" => "omamic.microphone",
                "node.description" => "omamic Microphone",
                "media.name" => "omamic Microphone",
                // Raw `pw_stream` is not a `spa_audio_adapter`; `Audio/Source/Virtual` causes
                // WirePlumber 0.5's `WpSiAudioAdapter` to attempt `PortConfig` DSP setup on a
                // stream with 0 ports, stalling `WpEventDispatcher` across the entire desktop.
                "media.class" => "Audio/Source",
                "media.type" => "Audio",
                "media.category" => "Capture",
                "media.role" => "Communication",
                "node.virtual" => "true",
                "audio.rate" => "48000",
                "audio.channels" => "1",
                "audio.position" => "[ MONO ]",
                "priority.session" => priority_str.as_str(),
                "node.latency" => "512/48000",
                "node.always-process" => "false",
                "node.pause-on-idle" => "true",
            },
        )?;
        let state = Self::watch(&stream, control, mainloop, callbacks)?;
        let process = Self::feed(&stream, control.clone(), consumer, demand, wake)?;
        let format = format(&[spa::sys::SPA_AUDIO_CHANNEL_MONO])?;
        let pod = spa::pod::Pod::from_bytes(&format).ok_or("format pod")?;
        stream.connect(
            spa::utils::Direction::Output,
            None,
            pw::stream::StreamFlags::MAP_BUFFERS | pw::stream::StreamFlags::RT_PROCESS,
            &mut [pod],
        )?;
        Ok(Self {
            _state: state,
            _process: process,
            stream,
        })
    }

    fn watch(
        stream: &pw::stream::StreamBox<'c>,
        control: &Arc<Control>,
        mainloop: &pw::main_loop::MainLoopRc,
        callbacks: MicCallbacks,
    ) -> Result<pw::stream::StreamListener<()>> {
        let MicCallbacks {
            exit,
            priority: _,
            on_available,
            on_unconnected,
            on_error,
        } = callbacks;
        let state_fault = exit.mic_fault.clone();
        let param_fault = exit.mic_fault;
        let listener = stream
            .add_local_listener_with_user_data(())
            .state_changed({
                let (control, mainloop) = (control.clone(), mainloop.clone());
                move |_, _, old, new| {
                    debug!("stream {old:?} -> {new:?}");
                    if !matches!(new, pw::stream::StreamState::Streaming) {
                        control.reset.store(true, Ordering::Release);
                    }
                    on_available(stream_state_is_available(&new));
                    match new {
                        pw::stream::StreamState::Unconnected => {
                            warning!(
                                "PipeWire microphone stream unconnected; keeping QUIC server alive"
                            );
                            on_unconnected();
                        }
                        pw::stream::StreamState::Error(_) => {
                            let message = format!("PipeWire microphone stream stopped: {new:?}");
                            error!("{message}");
                            on_error(message.clone());
                            *state_fault.borrow_mut() = Some(message);
                            mainloop.quit();
                        }
                        _ => {}
                    }
                }
            })
            .param_changed({
                let (control, mainloop) = (control.clone(), mainloop.clone());
                move |_, _, id, param| {
                    if id != spa::param::ParamType::Format.as_raw() {
                        return;
                    }
                    let valid = param.is_some_and(|pod| accepts(pod, 1));
                    control.format_ready.store(valid, Ordering::Release);
                    control.reset.store(true, Ordering::Release);
                    if param.is_some() && !valid {
                        warning!("rejected unexpected stream format");
                        *param_fault.borrow_mut() =
                            Some("PipeWire rejected unexpected microphone format".into());
                        mainloop.quit();
                    }
                }
            })
            .register()?;
        Ok(listener)
    }

    fn feed(
        stream: &pw::stream::StreamBox<'c>,
        control: Arc<Control>,
        consumer: PcmConsumer,
        mut demand: rtrb::Producer<Demand>,
        wake: Wake,
    ) -> Result<pw::stream::StreamListener<PcmConsumer>> {
        let listener = stream
            .add_local_listener_with_user_data(consumer)
            .process(move |stream, consumer| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                let requested = buffer.requested();
                let Some(data) = buffer.datas_mut().first_mut() else {
                    return;
                };
                let reset = control.reset.load(Ordering::Acquire);
                let size = data
                    .data()
                    .map_or(0, |bytes| render(consumer, &control, bytes, requested));
                let chunk = data.chunk_mut();
                *chunk.offset_mut() = 0;
                *chunk.stride_mut() = size_of::<f32>() as i32;
                *chunk.size_mut() = size as u32;
                let _ = demand.push(Demand {
                    frames: size / size_of::<f32>(),
                    at: Instant::now(),
                    reset,
                });
                wake.signal();
            })
            .register()?;
        Ok(listener)
    }
}

fn format(positions: &[u32]) -> Result<Vec<u8>> {
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::F32LE);
    info.set_rate(pcm::RATE);
    info.set_channels(u32::try_from(positions.len())?);
    let mut all = [0; spa::param::audio::MAX_CHANNELS];
    all.get_mut(..positions.len())
        .ok_or("too many channels")?
        .copy_from_slice(positions);
    info.set_position(all);
    let (bytes, _) = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(spa::pod::Object {
            type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
            id: spa::param::ParamType::EnumFormat.as_raw(),
            properties: info.into(),
        }),
    )?;
    Ok(bytes.into_inner())
}

fn accepts(pod: &spa::pod::Pod, channels: u32) -> bool {
    let mut info = AudioInfoRaw::new();
    spa::param::format_utils::parse_format(pod).is_ok_and(|(kind, subtype)| {
        kind == spa::param::format::MediaType::Audio
            && subtype == spa::param::format::MediaSubtype::Raw
    }) && info.parse(pod).is_ok()
        && info.format() == AudioFormat::F32LE
        && info.rate() == pcm::RATE
        && info.channels() == channels
}

fn core_failure_requires_restart(id: u32, result: i32) -> bool {
    id == pw::core::PW_ID_CORE && result != -libc::ENOENT
}

fn stream_state_is_available(state: &pw::stream::StreamState) -> bool {
    matches!(
        state,
        pw::stream::StreamState::Paused | pw::stream::StreamState::Streaming
    )
}

fn wake_recovery_event(
    healthy: bool,
    default_changed: bool,
    endpoint_id: Option<String>,
) -> Option<SupervisorEvent> {
    (healthy && !default_changed).then_some(SupervisorEvent::Running { endpoint_id })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retired_route_object_does_not_restart_the_core() {
        assert!(!core_failure_requires_restart(
            pw::core::PW_ID_CORE,
            -libc::ENOENT
        ));
        assert!(core_failure_requires_restart(
            pw::core::PW_ID_CORE,
            -libc::EPIPE
        ));
        assert!(core_failure_requires_restart(
            pw::core::PW_ID_CORE,
            -libc::ECONNRESET
        ));
        assert!(!core_failure_requires_restart(7, -libc::ENOENT));
    }

    #[test]
    fn stream_state_availability_includes_paused_and_streaming() {
        assert!(stream_state_is_available(&pw::stream::StreamState::Paused));
        assert!(stream_state_is_available(
            &pw::stream::StreamState::Streaming
        ));
        assert!(!stream_state_is_available(
            &pw::stream::StreamState::Connecting
        ));
        assert!(!stream_state_is_available(
            &pw::stream::StreamState::Unconnected
        ));
        assert!(!stream_state_is_available(&pw::stream::StreamState::Error(
            "fault".to_string()
        )));
    }

    #[test]
    fn healthy_wake_emits_running_event_to_clear_power_resume_rebinding() {
        let event = wake_recovery_event(true, false, Some("alsa_output.speakers".into()));
        assert!(matches!(
            event,
            Some(SupervisorEvent::Running { endpoint_id: Some(ref id) })
                if id == "alsa_output.speakers"
        ));
        assert!(wake_recovery_event(false, false, None).is_none());
        assert!(wake_recovery_event(true, true, None).is_none());
    }
}
