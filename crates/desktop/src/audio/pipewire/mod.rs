mod capture;

use super::mic::{Control, render};
use crate::audio::supervisor::{AudioBackend, BoxError, ServeOutcome, classify_serve_outcome};
use crate::log::{debug, error, warning};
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
    // Signals must be dropped before the loop they are registered on.
    _signals: (
        pw::loop_::SignalSource<'static>,
        pw::loop_::SignalSource<'static>,
    ),
    mainloop: pw::main_loop::MainLoopRc,
    stopped: Rc<Cell<bool>>,
    claim: crate::server::Claim,
    tone: bool,
    route: Option<Route>,
    trusted: Option<bool>,
}

impl PipeWireBackend {
    pub fn new(
        claim: crate::server::Claim,
        tone: bool,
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
            tone,
            route,
            trusted,
        })
    }
}

impl AudioBackend for PipeWireBackend {
    fn name(&self) -> &'static str {
        "PipeWire"
    }

    fn serve_once(&mut self) -> ServeOutcome {
        if self.stopped.get() {
            return ServeOutcome::CleanStop;
        }
        serve(
            &self.claim,
            &self.mainloop,
            &self.stopped,
            self.tone,
            self.route.as_ref(),
            self.trusted,
        )
    }

    fn wait_for_retry(&mut self, delay: Duration) -> bool {
        if self.stopped.get() {
            return true;
        }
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
    tone: bool,
    route: Option<&Route>,
    trusted: Option<bool>,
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
    let context = match pw::context::ContextRc::new(mainloop, None) {
        Ok(context) => context,
        Err(error) => return exit.classify(Ok(()), Some(error.into())),
    };
    let core = match context.connect_rc(None) {
        Ok(core) => core,
        Err(error) => return exit.classify(Ok(()), Some(error.into())),
    };
    let _core_listener = watch_core(&core, mainloop, &exit);
    let graph = match capture::Graph::new(&core, mainloop) {
        Ok(graph) => Rc::new(graph),
        Err(error) => return exit.classify(Ok(()), Some(error)),
    };
    if !exit.should_run() {
        return exit.classify(Ok(()), None);
    }
    let wake = match Wake::try_new() {
        Ok(wake) => wake,
        Err(error) => return exit.classify(Ok(()), Some(error.into())),
    };
    let (capture, opened) = match capture::open(&core, &graph, &route, wake.clone()) {
        Ok((mut capture, opened)) => {
            capture.commit_watch(&graph);
            (Some(capture), Some(opened))
        }
        Err(error) => {
            warning!(
                "desktop output capture unavailable at startup ({error}); playback will reject with RouteConflict until a valid route is opened"
            );
            (None, None)
        }
    };
    let capture_slot = Rc::new(RefCell::new(capture));
    let (commands, operations) = pw::channel::channel::<CaptureCommand>();
    let commands_attachment = operations.attach(
        mainloop.loop_(),
        answer(
            core.clone(),
            graph.clone(),
            capture_slot.clone(),
            wake.clone(),
        ),
    );
    let (producer, consumer) = pcm::channel();
    let control = Arc::new(Control::default());
    let (demand, demands) = rtrb::RingBuffer::new(8);
    let backend_closed = Arc::new(AtomicBool::new(false));
    let hardware = AudioHardware {
        rig: crate::media_pump::SessionAudioRig {
            mic: producer,
            demand: demands,
            wake: wake.clone(),
            reset: control.reset.clone(),
            capture: opened,
        },
        mic_available: Arc::new(AtomicBool::new(true)),
        route: route_state.clone(),
        label,
        outputs: graph.changes(),
        commands: crate::audio::CommandSender::PipeWire(commands),
        command_slots: Arc::new(tokio::sync::Semaphore::new(8)),
        backend_closed: backend_closed.clone(),
        loaded: saved,
        trusted_override,
        ui: {
            let ui = crate::ui_state::UiState::new(true);
            ui.set_paired_empty(paired_empty);
            ui
        },
    };
    let (failed, failure) = pw::channel::channel::<String>();
    let _failure = failure.attach(mainloop.loop_(), {
        let (mainloop, fatal) = (mainloop.clone(), exit.fatal.clone());
        move |message: String| {
            *fatal.borrow_mut() = Some(message);
            mainloop.quit();
        }
    });
    let failed = move |message: String| {
        let _ = failed.send(message);
    };
    let Started {
        network,
        fixture: _fixture,
        on_streaming,
    } = match start(claim, hardware, failed, tone) {
        Ok(started) => started,
        Err(error) => return exit.classify(Ok(()), Some(error)),
    };
    if !exit.should_run() {
        backend_closed.store(true, Ordering::Release);
        drop(commands_attachment);
        drop(capture_slot.borrow_mut().take());
        let finished = network.map_or(Ok(()), crate::server::Network::finish);
        control.report();
        return exit.classify(finished, None);
    }
    let microphone = match Microphone::open(
        &core,
        mainloop,
        &control,
        consumer,
        demand,
        wake,
        MicCallbacks {
            exit: exit.clone(),
            on_streaming,
        },
    ) {
        Ok(microphone) => microphone,
        Err(error) => {
            backend_closed.store(true, Ordering::Release);
            drop(commands_attachment);
            drop(capture_slot.borrow_mut().take());
            let finished = network.map_or(Ok(()), crate::server::Network::finish);
            control.report();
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
    exit.classify(
        finished,
        Some("PipeWire main loop exited unexpectedly".into()),
    )
}
fn watch_core(
    core: &pw::core::CoreRc,
    mainloop: &pw::main_loop::MainLoopRc,
    exit: &LoopExit,
) -> pw::core::Listener {
    let mainloop = mainloop.clone();
    let core_fault = exit.core_fault.clone();
    core.add_listener_local()
        .error(move |id, _, res, message| {
            // Route replacement can leave queued commands for a node the
            // server has already removed (ENOENT). That is not a lost core.
            if core_failure_requires_restart(id, res) {
                error!("PipeWire core error {res}: {message}");
                *core_fault.borrow_mut() = Some(format!("PipeWire core error {res}: {message}"));
                mainloop.quit();
            }
        })
        .register()
}

#[cfg(feature = "test-tone")]
type Fixture = Option<super::tone::Fixture>;
#[cfg(not(feature = "test-tone"))]
type Fixture = ();

struct Started {
    network: Option<crate::server::Network>,
    fixture: Fixture,
    /// Told whether the microphone streams.
    on_streaming: Box<dyn Fn(bool)>,
}

/// Starts serving phones, or with `tone` only the tone fixture.
fn start(
    claim: &crate::server::Claim,
    hardware: AudioHardware,
    failed: impl FnOnce(String) + Send + 'static,
    tone: bool,
) -> Result<Started> {
    #[cfg(feature = "test-tone")]
    if tone {
        let fixture = super::tone::Fixture::new(hardware.rig.mic, true);
        let control = fixture.control();
        return Ok(Started {
            network: None,
            fixture: Some(fixture),
            on_streaming: Box::new(move |on| control.set_streaming(on)),
        });
    }
    let _ = tone;
    Ok(Started {
        network: Some(crate::server::start(claim, hardware, failed)?),
        fixture: Fixture::default(),
        on_streaming: Box::new(|_| {}),
    })
}

/// Answers the network side's capture commands on the PipeWire thread.
fn answer(
    core: pw::core::CoreRc,
    graph: Rc<capture::Graph>,
    capture: Rc<RefCell<Option<capture::Capture>>>,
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
                        Some(capture) => capture.stream.set_active(active).is_ok(),
                        None => super::active_without_capture_result(active),
                    },
                };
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
                match capture::open(&core, &graph, &route, wake.clone()) {
                    Ok((mut next, opened)) => {
                        if !route_reply_open(&ticket, &reply) {
                            drop(next);
                            return;
                        }
                        if reply.send(Some(opened)).is_err() {
                            drop(next);
                            return;
                        }
                        next.commit_watch(&graph);
                        let _old = capture.borrow_mut().replace(next);
                        drop(_old);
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
    on_streaming: Box<dyn Fn(bool)>,
}

/// The virtual source recording apps see, fed from the phone's audio.
struct Microphone<'c> {
    // Listeners must be dropped before the stream they were registered on.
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
        let stream = pw::stream::StreamBox::new(
            core,
            "omamic Microphone",
            properties! {
                "node.name" => "omamic.microphone",
                "node.description" => "omamic Microphone",
                "media.class" => "Audio/Source",
                "media.type" => "Audio",
                "media.category" => "Capture",
                "media.role" => "Communication",
                "node.virtual" => "true",
                "audio.channels" => "1",
                "audio.position" => "[ MONO ]",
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

    /// Restarts omamic's PipeWire side when the source dies or the server
    /// settles on another format; any pause resets the phone's audio.
    fn watch(
        stream: &pw::stream::StreamBox<'c>,
        control: &Arc<Control>,
        mainloop: &pw::main_loop::MainLoopRc,
        callbacks: MicCallbacks,
    ) -> Result<pw::stream::StreamListener<()>> {
        let MicCallbacks { exit, on_streaming } = callbacks;
        let state_fault = exit.mic_fault.clone();
        let param_fault = exit.mic_fault;
        let listener = stream
            .add_local_listener_with_user_data(())
            .state_changed({
                let (control, mainloop) = (control.clone(), mainloop.clone());
                move |_, _, old, new| {
                    debug!("stream {old:?} -> {new:?}");
                    let streaming = matches!(new, pw::stream::StreamState::Streaming);
                    if !streaming {
                        control.reset.store(true, Ordering::Release);
                    }
                    on_streaming(streaming);
                    if matches!(
                        new,
                        pw::stream::StreamState::Error(_) | pw::stream::StreamState::Unconnected
                    ) {
                        *state_fault.borrow_mut() =
                            Some(format!("PipeWire microphone stream stopped: {new:?}"));
                        mainloop.quit();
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

    /// Fills each buffer the server asks for with the phone's voice, on the
    /// realtime thread.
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

/// The one format omamic streams: 32-bit float at the protocol rate, with one
/// channel per entry of `positions`.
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

/// Whether the server settled on the format `format` offered.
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
}
