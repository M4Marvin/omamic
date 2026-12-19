use super::mic::{Control, render};
use crate::audio::supervisor::{AudioBackend, BoxError, ServeOutcome, classify_serve_outcome};
use crate::log::warning;
use crate::server::{
    ActiveAdmit, ActiveSequencer, AudioHardware, CaptureCommand, CaptureOperation, CommandTicket,
    Demand, route_reply_open,
};
use libpulse_binding as pulse;
use omamic_core::{pcm, protocol::Route, wake::Wake};
use pulse::context::{Context, FlagSet as ContextFlags, State as ContextState};
use pulse::def::BufferAttr;
use pulse::mainloop::api::Mainloop as _;
use pulse::mainloop::standard::Mainloop;
use pulse::proplist::{Proplist, properties};
use pulse::sample::{Format, Spec};
use pulse::stream::{FlagSet as StreamFlags, SeekMode, State as StreamState, Stream};
use pulse::time::MicroSeconds;
use std::cell::{Cell, RefCell};
use std::os::fd::AsRawFd;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

mod capture;
use capture::Capture;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const MIC_SINK: &str = "omamic.microphone_sink";
const MIC_SOURCE: &str = "omamic.microphone";

#[derive(Clone)]
pub struct CommandSender {
    queue: mpsc::Sender<CaptureCommand>,
    power_resume: Arc<AtomicBool>,
    wake: Wake,
}

impl CommandSender {
    pub fn send(&self, command: CaptureCommand) -> std::result::Result<(), CaptureCommand> {
        self.queue.send(command).map_err(|error| error.0)?;
        self.wake.signal();
        Ok(())
    }

    pub fn notify_power_resume(&self) {
        self.power_resume.store(true, Ordering::Release);
        self.wake.signal();
    }
}

#[derive(Clone)]
pub(super) struct Server {
    pub(super) inner: Rc<RefCell<ServerInner>>,
    pub(super) mainloop: Rc<RefCell<Mainloop>>,
}

pub(super) struct ServerInner {
    pub(super) context: Context,
    pending: Rc<Cell<usize>>,
}

impl Drop for ServerInner {
    fn drop(&mut self) {
        self.context.disconnect();
    }
}

impl Server {
    fn connect() -> Result<Self> {
        let mut mainloop = Mainloop::new().ok_or("PulseAudio mainloop")?;
        let mut props = Proplist::new().ok_or("PulseAudio properties")?;
        let _ = props.set_str(properties::APPLICATION_NAME, "omamic");
        let _ = props.set_str(properties::APPLICATION_ICON_NAME, "audio-input-microphone");
        let mut context =
            Context::new_with_proplist(&mainloop, "omamic", &props).ok_or("PulseAudio context")?;
        context.connect(None, ContextFlags::NOAUTOSPAWN, None)?;
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match context.get_state() {
                ContextState::Ready => break,
                ContextState::Failed | ContextState::Terminated => {
                    return Err("no PulseAudio server".into());
                }
                _ if Instant::now() >= deadline => {
                    return Err("PulseAudio connection timeout".into());
                }
                _ => step(&mut mainloop, Some(MicroSeconds(20_000)))?,
            }
        }
        Ok(Self {
            inner: Rc::new(RefCell::new(ServerInner {
                context,
                pending: Rc::default(),
            })),
            mainloop: Rc::new(RefCell::new(mainloop)),
        })
    }

    fn healthy(&self) -> bool {
        self.inner.borrow().context.get_state() == ContextState::Ready
    }

    fn settle(&self, done: impl Fn() -> bool) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !done() {
            if self.inner.borrow().context.get_state() != ContextState::Ready {
                return Err("PulseAudio connection lost".into());
            }
            if Instant::now() >= deadline {
                return Err("PulseAudio request timeout".into());
            }
            self.step(Some(MicroSeconds(20_000)))?;
        }
        Ok(())
    }

    fn step(&self, timeout: Option<MicroSeconds>) -> Result<()> {
        step(&mut self.mainloop.borrow_mut(), timeout)
    }

    pub(super) fn wait<T: 'static>(
        &self,
        request: impl FnOnce(&mut Context, Rc<RefCell<Option<T>>>),
    ) -> Result<T> {
        let answer = Rc::new(RefCell::new(None));
        request(&mut self.inner.borrow_mut().context, answer.clone());
        self.settle(|| answer.borrow().is_some())?;
        match answer.borrow_mut().take() {
            Some(value) => Ok(value),
            None => Err("PulseAudio response missing".into()),
        }
    }

    fn server_name(&self) -> Result<String> {
        self.wait(|context, answer| {
            context.introspect().get_server_info(move |info| {
                *answer.borrow_mut() = Some(info.server_name.as_deref().unwrap_or("").to_owned());
            });
        })
    }

    pub(super) fn default_sink(&self) -> Result<Option<String>> {
        self.wait(|context, answer| {
            context.introspect().get_server_info(move |info| {
                *answer.borrow_mut() = Some(info.default_sink_name.as_deref().map(str::to_owned));
            });
        })
    }

    pub(super) fn load(&self, module: &str, argument: &str) -> Result<u32> {
        let index = self.wait(|context, answer| {
            context
                .introspect()
                .load_module(module, argument, move |index| {
                    *answer.borrow_mut() = Some(index);
                });
        })?;
        if index == pulse::def::INVALID_INDEX {
            return Err(format!("PulseAudio refused {module}").into());
        }
        Ok(index)
    }

    pub(super) fn unload(&self, index: u32) {
        let inner = self.inner.borrow();
        let pending = inner.pending.clone();
        pending.set(pending.get() + 1);
        inner.context.introspect().unload_module(index, move |_| {
            pending.set(pending.get() - 1);
        });
    }

    fn finish(&self) -> Result<()> {
        let pending = self.inner.borrow().pending.clone();
        self.settle(|| pending.get() == 0)
    }

    fn remove_stale(&self) -> Result<()> {
        let stale = self.wait(|context, answer| {
            let mut found = Vec::new();
            context
                .introspect()
                .get_module_info_list(move |item| match item {
                    pulse::callbacks::ListResult::Item(module) => {
                        if module.argument.as_deref().is_some_and(owned_by_omamic) {
                            found.push(module.index);
                        }
                    }
                    _ => *answer.borrow_mut() = Some(std::mem::take(&mut found)),
                });
        })?;
        for index in stale {
            self.unload(index);
        }
        self.finish()
    }
}
fn owned_by_omamic(argument: &str) -> bool {
    [MIC_SINK, MIC_SOURCE].iter().any(|name| {
        argument.starts_with(&format!("sink_name={name} "))
            || argument.starts_with(&format!("source_name={name} "))
    })
}

fn step(mainloop: &mut Mainloop, timeout: Option<MicroSeconds>) -> Result<()> {
    mainloop.prepare(timeout)?;
    mainloop.poll()?;
    mainloop.dispatch()?;
    Ok(())
}

pub fn serves_audio() -> bool {
    Server::connect()
        .and_then(|server| server.server_name())
        .is_ok_and(|name| !name.to_ascii_lowercase().contains("pipewire"))
}

trait ModuleServer {
    fn unload(&self, index: u32);
    fn finish(&self) -> Result<()>;
}

impl ModuleServer for Server {
    fn unload(&self, index: u32) {
        Server::unload(self, index);
    }

    fn finish(&self) -> Result<()> {
        Server::finish(self)
    }
}

struct ModuleGuard<S: ModuleServer> {
    server: S,
    modules: Vec<u32>,
}

impl<S: ModuleServer> ModuleGuard<S> {
    fn new(server: S) -> Self {
        Self {
            server,
            modules: Vec::new(),
        }
    }

    fn track(&mut self, index: u32) {
        self.modules.push(index);
    }

    fn unload_all(&mut self) {
        for module in self.modules.drain(..).rev() {
            self.server.unload(module);
        }
        if let Err(error) = self.server.finish() {
            warning!("PulseAudio module unload failed: {error}");
        }
    }
}

impl<S: ModuleServer> Drop for ModuleGuard<S> {
    fn drop(&mut self) {
        if !self.modules.is_empty() {
            self.unload_all();
        }
    }
}

struct Microphone {
    stream: Rc<RefCell<Stream>>,
    modules: ModuleGuard<Server>,
}

impl Microphone {
    fn open(
        server: &Server,
        consumer: pcm::PcmConsumer,
        control: Arc<Control>,
        demand: rtrb::Producer<Demand>,
        wake: Wake,
    ) -> Result<Self> {
        let mut modules = ModuleGuard::new(server.clone());
        let sink = server.load(
            "module-null-sink",
            &format!(
                "sink_name={MIC_SINK} format=float32le rate={} channels=1 \
                 sink_properties='device.description=\"omamic Microphone input\"'",
                pcm::RATE
            ),
        )?;
        modules.track(sink);
        let source = server.load(
            "module-remap-source",
            &format!(
                "source_name={MIC_SOURCE} master={MIC_SINK}.monitor channels=1 \
                 source_properties='device.description=\"omamic Microphone\" \
                 device.icon_name=audio-input-microphone'"
            ),
        )?;
        modules.track(source);
        let stream = Self::feed(server, consumer, control, demand, wake)?;
        Ok(Self { stream, modules })
    }

    fn feed(
        server: &Server,
        mut consumer: pcm::PcmConsumer,
        control: Arc<Control>,
        mut demand: rtrb::Producer<Demand>,
        wake: Wake,
    ) -> Result<Rc<RefCell<Stream>>> {
        let spec = Spec {
            format: Format::F32le,
            rate: pcm::RATE,
            channels: 1,
        };
        let mut props = Proplist::new().ok_or("PulseAudio properties")?;
        let _ = props.set_str(properties::MEDIA_ROLE, "phone");
        let stream = {
            let mut inner = server.inner.borrow_mut();
            Stream::new_with_proplist(
                &mut inner.context,
                "omamic Microphone",
                &spec,
                None,
                &mut props,
            )
            .ok_or("PulseAudio microphone stream")?
        };
        let stream = Rc::new(RefCell::new(stream));
        let writer = Rc::downgrade(&stream);
        let mut bytes = [0u8; pcm::CAPACITY * 4];
        control.format_ready.store(true, Ordering::Release);
        stream
            .borrow_mut()
            .set_write_callback(Some(Box::new(move |requested| {
                let Some(stream) = writer.upgrade() else {
                    return;
                };
                let reset = control.reset.load(Ordering::Acquire);
                let frames = (requested / size_of::<f32>()) as u64;
                let size = render(&mut consumer, &control, &mut bytes, frames);
                if size == 0 {
                    return;
                }
                let _ = stream
                    .borrow_mut()
                    .write_copy(&bytes[..size], 0, SeekMode::Relative);
                let _ = demand.push(Demand {
                    frames: size / size_of::<f32>(),
                    at: Instant::now(),
                    reset,
                });
                wake.signal();
            })));
        let frame = size_of::<f32>() as u32;
        let attr = BufferAttr {
            maxlength: u32::MAX,
            tlength: 1024 * frame,
            prebuf: 0,
            minreq: 256 * frame,
            fragsize: u32::MAX,
        };
        stream.borrow_mut().connect_playback(
            Some(MIC_SINK),
            Some(&attr),
            StreamFlags::DONT_MOVE | StreamFlags::ADJUST_LATENCY,
            None,
            None,
        )?;
        let ready = stream.clone();
        server.settle(|| ready.borrow().get_state() == StreamState::Ready)?;
        Ok(stream)
    }

    fn alive(&self) -> bool {
        self.stream.borrow().get_state().is_good()
    }
}

impl Drop for Microphone {
    fn drop(&mut self) {
        {
            let mut stream = self.stream.borrow_mut();
            stream.set_write_callback(None);
            let _ = stream.disconnect();
        }
        self.modules.unload_all();
    }
}
static STOPPED: AtomicBool = AtomicBool::new(false);
static STOP_WAKE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn stop(_: libc::c_int) {
    STOPPED.store(true, Ordering::Release);
    let fd = STOP_WAKE.load(Ordering::Acquire);
    if fd >= 0 {
        let one = 1u64;
        // SAFETY: write is async-signal-safe; fd is the eventfd PulseBackend keeps
        // open for the life of the process, and the 8-byte value is on this frame.
        unsafe {
            libc::write(fd, (&one as *const u64).cast(), 8);
        }
    }
}

fn stopped() -> bool {
    STOPPED.load(Ordering::Acquire)
}

pub struct PulseBackend {
    claim: crate::server::Claim,
    route: Option<Route>,
    trusted: Option<bool>,
    stop_wake: Wake,
}

impl PulseBackend {
    pub fn new(
        claim: crate::server::Claim,
        route: Option<Route>,
        trusted: Option<bool>,
    ) -> Result<Self> {
        let stop_wake = Wake::try_new()?;
        STOPPED.store(false, Ordering::Release);
        STOP_WAKE.store(stop_wake.as_raw_fd(), Ordering::Release);
        for signal in [libc::SIGTERM, libc::SIGINT] {
            // SAFETY: the handler only stores an atomic and writes to an eventfd,
            // both async-signal-safe.
            unsafe {
                libc::signal(
                    signal,
                    stop as extern "C" fn(libc::c_int) as libc::sighandler_t,
                );
            }
        }
        Ok(Self {
            claim,
            route,
            trusted,
            stop_wake,
        })
    }
}

impl Drop for PulseBackend {
    fn drop(&mut self) {
        STOP_WAKE.store(-1, Ordering::Release);
        for signal in [libc::SIGTERM, libc::SIGINT] {
            // SAFETY: restoring the default disposition during backend teardown.
            unsafe {
                libc::signal(signal, libc::SIG_DFL);
            }
        }
    }
}

impl AudioBackend for PulseBackend {
    fn name(&self) -> &'static str {
        "PulseAudio"
    }

    fn serve_once(&mut self) -> ServeOutcome {
        if stopped() {
            return ServeOutcome::CleanStop;
        }
        match serve(
            &self.claim,
            self.route.as_ref(),
            self.trusted,
            &self.stop_wake,
        ) {
            Ok(outcome) => outcome,
            Err(error) => classify_serve_outcome(None, Ok(()), stopped(), Some(error)),
        }
    }

    fn wait_for_retry(&mut self, delay: Duration) -> bool {
        let deadline = Instant::now() + delay;
        loop {
            if stopped() {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let timeout = i32::try_from(remaining.as_millis().max(1)).unwrap_or(i32::MAX);
            let mut stop = [libc::pollfd {
                fd: self.stop_wake.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            }];
            // SAFETY: one pollfd for the eventfd this backend keeps open for the call.
            let rc = unsafe { libc::poll(stop.as_mut_ptr(), 1, timeout) };
            if rc > 0 {
                let _ = self.stop_wake.drain();
                if stopped() {
                    return true;
                }
                continue;
            }
            if rc == 0 {
                return stopped();
            }
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            warning!("PulseAudio retry poll failed: {error}");
            while !stopped() {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                std::thread::sleep(remaining.min(Duration::from_millis(50)));
            }
            return stopped();
        }
    }
}

fn serve(
    claim: &crate::server::Claim,
    route: Option<&Route>,
    trusted: Option<bool>,
    stop_wake: &Wake,
) -> Result<ServeOutcome> {
    let saved = crate::server::load_startup_settings(claim);
    let route = route
        .cloned()
        .unwrap_or_else(|| crate::server::core_route(&saved.settings.route));
    let server = Server::connect()?;
    let drained = stop_wake.clone();
    let _stop_event = server
        .mainloop
        .borrow_mut()
        .new_io_event(
            stop_wake.as_raw_fd(),
            pulse::mainloop::events::io::FlagSet::INPUT,
            Box::new(move |_, _, _| {
                let _ = drained.drain();
            }),
        )
        .ok_or_else(|| "failed to register PulseAudio wakeup event".to_string())?;
    let fatal_error = Arc::new(Mutex::new(None));
    let (engine_finish, backend_err) =
        match serve_connected(claim, &server, route, saved, trusted, &fatal_error) {
            Ok(result) => result,
            Err(error) => (Ok(()), Some(error)),
        };
    let fatal = fatal_error
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .take();
    Ok(classify_serve_outcome(
        fatal,
        engine_finish,
        stopped(),
        backend_err,
    ))
}

fn serve_connected(
    claim: &crate::server::Claim,
    server: &Server,
    route: Route,
    saved: crate::persistence::LoadedSettings,
    trusted: Option<bool>,
    fatal_error: &Arc<Mutex<Option<String>>>,
) -> Result<(std::result::Result<(), BoxError>, Option<BoxError>)> {
    server.remove_stale()?;
    let (producer, consumer) = pcm::channel();
    let control = Arc::new(Control::default());
    let wake = Wake::try_new()?;
    let (demand_tx, demand_rx) = rtrb::RingBuffer::new(8);
    let microphone = Microphone::open(server, consumer, control.clone(), demand_tx, wake.clone())?;
    let (capture, opened) = match Capture::open(server, &route, wake.clone()) {
        Ok((capture, opened)) => (Some(capture), Some(opened)),
        Err(error) => {
            warning!(
                "desktop output capture unavailable at startup ({error}); playback will reject with RouteConflict until a valid route is opened"
            );
            (None, None)
        }
    };
    let (changed, outputs) = subscribe(server);
    let commands_wake = Wake::try_new()?;
    let power_resume = Arc::new(AtomicBool::new(false));
    let (queue, commands) = mpsc::channel();
    let drained = commands_wake.clone();
    let _commands_event = server
        .mainloop
        .borrow_mut()
        .new_io_event(
            commands_wake.as_raw_fd(),
            pulse::mainloop::events::io::FlagSet::INPUT,
            Box::new(move |_, _, _| {
                let _ = drained.drain();
            }),
        )
        .ok_or_else(|| "failed to register PulseAudio wakeup event".to_string())?;
    let route_state = crate::server::state_route(&route);
    let label = crate::server::saved_label(&saved.settings, &route_state);
    let paired_empty = saved.paired_empty;
    let backend_closed = Arc::new(AtomicBool::new(false));
    let failure_wake = commands_wake.clone();
    let hardware = AudioHardware {
        rig: crate::media_pump::SessionAudioRig {
            mic: producer,
            demand: demand_rx,
            wake: wake.clone(),
            reset: control.reset.clone(),
            capture: opened,
        },
        mic_available: Arc::new(AtomicBool::new(true)),
        route: route_state,
        label,
        outputs,
        commands: super::CommandSender::Pulse(CommandSender {
            queue,
            power_resume: power_resume.clone(),
            wake: commands_wake,
        }),
        command_slots: Arc::new(tokio::sync::Semaphore::new(8)),
        backend_closed: backend_closed.clone(),
        loaded: saved,
        trusted_override: trusted,
        ui: {
            let ui = crate::ui_state::UiState::new(true);
            ui.set_paired_empty(paired_empty);
            ui
        },
    };
    let fatal = fatal_error.clone();
    let network = crate::server::start(claim, hardware, move |message| {
        *fatal.lock().unwrap_or_else(|error| error.into_inner()) = Some(message);
        failure_wake.signal();
    })?;
    let result = pump(
        server,
        &microphone,
        &mut PumpCapture {
            current: capture,
            active: false,
            retired_watches: Vec::new(),
        },
        &commands,
        &PumpSignals {
            power_resume: &power_resume,
            changed: &changed,
            fatal_error,
        },
        &wake,
    );
    backend_closed.store(true, Ordering::Release);
    drop(commands);
    let engine_finish = network.finish();
    control.report();
    Ok((engine_finish, result.err()))
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DefaultSinkAction {
    Follow,
    KeepLastKnown,
    ServerDead,
}

pub(crate) fn classify_default_sink_result<T, E>(
    result: &std::result::Result<T, E>,
    server_healthy: bool,
) -> DefaultSinkAction {
    match result {
        Ok(_) => DefaultSinkAction::Follow,
        Err(_) if server_healthy => DefaultSinkAction::KeepLastKnown,
        Err(_) => DefaultSinkAction::ServerDead,
    }
}

fn subscribe(server: &Server) -> (Rc<Cell<bool>>, tokio::sync::watch::Receiver<()>) {
    use pulse::context::subscribe::{Facility, InterestMaskSet, Operation};
    let changed = Rc::new(Cell::new(false));
    let (outputs_changed, outputs) = tokio::sync::watch::channel(());
    let on_change = changed.clone();
    let mut inner = server.inner.borrow_mut();
    inner
        .context
        .set_subscribe_callback(Some(Box::new(move |facility, operation, _| {
            on_change.set(true);
            if facility == Some(Facility::Sink)
                && matches!(operation, Some(Operation::New | Operation::Removed))
            {
                outputs_changed.send_replace(());
            }
        })));
    inner
        .context
        .subscribe(InterestMaskSet::SERVER | InterestMaskSet::SINK, |_| {});
    (changed, outputs)
}

fn fatal_pending(fatal_error: &Mutex<Option<String>>) -> bool {
    fatal_error
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .is_some()
}

struct PumpSignals<'a> {
    power_resume: &'a AtomicBool,
    changed: &'a Cell<bool>,
    fatal_error: &'a Mutex<Option<String>>,
}

fn pump(
    server: &Server,
    microphone: &Microphone,
    capture: &mut PumpCapture,
    commands: &mpsc::Receiver<CaptureCommand>,
    signals: &PumpSignals<'_>,
    wake: &Wake,
) -> Result<()> {
    let mut active_seq = ActiveSequencer::new();
    while !stopped() && !fatal_pending(signals.fatal_error) {
        server.step(None)?;
        if fatal_pending(signals.fatal_error) {
            break;
        }
        if !server.healthy() {
            return Err("PulseAudio connection lost".into());
        }
        if !microphone.alive() {
            return Err("PulseAudio closed the virtual microphone".into());
        }
        if signals.power_resume.swap(false, Ordering::AcqRel) {
            signals.changed.set(true);
        }
        if signals.changed.replace(false)
            && let Some(capture) = capture.current.as_mut()
        {
            let sink_res = server.default_sink();
            match classify_default_sink_result(&sink_res, server.healthy()) {
                DefaultSinkAction::Follow => {
                    if let Ok(sink) = sink_res {
                        capture.follow(sink);
                    }
                }
                DefaultSinkAction::KeepLastKnown => {
                    if let Err(error) = sink_res {
                        warning!(
                            "could not read the default output: {error}; keeping the last known route"
                        );
                    }
                }
                DefaultSinkAction::ServerDead => {
                    sink_res?;
                }
            }
        }
        while let Ok((ticket, operation, _permit)) = commands.try_recv() {
            if !ticket.is_cancelled() {
                handle(server, capture, &ticket, operation, wake, &mut active_seq)?;
            }
            if !server.healthy() {
                return Err("PulseAudio connection lost".into());
            }
        }
        capture.prune_retired();
    }
    Ok(())
}

struct PumpCapture {
    current: Option<Capture>,
    active: bool,
    retired_watches: Vec<tokio::sync::watch::Sender<Option<String>>>,
}

impl PumpCapture {
    fn prune_retired(&mut self) {
        self.retired_watches
            .retain(|sender| sender.receiver_count() > 0);
    }
}

fn handle(
    server: &Server,
    capture: &mut PumpCapture,
    ticket: &CommandTicket,
    operation: CaptureOperation,
    wake: &Wake,
    active_seq: &mut ActiveSequencer,
) -> Result<()> {
    match operation {
        CaptureOperation::Active(active, reply) => {
            let applied = match active_seq.admit(ticket) {
                ActiveAdmit::Cancelled => None,
                ActiveAdmit::Stale => Some(false),
                ActiveAdmit::Apply => Some(match capture.current.as_mut() {
                    Some(capture) => capture.set_active(server, active).is_ok(),
                    None => super::active_without_capture_result(),
                }),
            };
            if let Some(applied) = applied {
                if !active || applied {
                    capture.active = active;
                }
                let _ = reply.send(applied);
            }
        }
        CaptureOperation::Inventory(reply) => {
            if !reply.is_closed() {
                let _ = reply.send(capture::outputs(server).map_err(|e| e.to_string()));
            }
        }
        CaptureOperation::Route(route, reply) => {
            if route_reply_open(ticket, &reply) {
                match Capture::open(server, &route, wake.clone()) {
                    Ok((mut next, opened)) => {
                        if !route_reply_open(ticket, &reply) {
                            next.close();
                        } else {
                            let activated = !capture.active
                                || match next.set_active(server, true) {
                                    Ok(()) => true,
                                    Err(error) => {
                                        warning!("capture route activation failed: {error}");
                                        false
                                    }
                                };
                            if !activated {
                                next.close();
                                let _ = reply.send(None);
                            } else if !route_reply_open(ticket, &reply) {
                                next.close();
                            } else {
                                capture.prune_retired();
                                if let Some(old) = capture.current.replace(next) {
                                    capture.retired_watches.push(old.close_into_watch());
                                }
                                let _ = reply.send(Some(opened));
                            }
                        }
                    }
                    Err(error) => {
                        warning!("capture route unavailable: {error}");
                        let _ = reply.send(None);
                    }
                }
            }
        }
    }
    if server.healthy() {
        Ok(())
    } else {
        Err("PulseAudio connection lost".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_omamic_devices_count_as_stale() {
        assert!(owned_by_omamic(
            "sink_name=omamic.microphone_sink format=float32le rate=48000 channels=1"
        ));
        assert!(owned_by_omamic("source_name=omamic.microphone master=x"));
        assert!(!owned_by_omamic("sink_name=omamic.microphone_sink2 rate=1"));
        assert!(!owned_by_omamic(
            "sink_name=headphones master=omamic.microphone"
        ));
    }

    #[test]
    fn default_sink_classification_keeps_session_on_transient_failure() {
        let ok: std::result::Result<Option<String>, &str> = Ok(Some("sink".into()));
        assert_eq!(
            classify_default_sink_result(&ok, true),
            DefaultSinkAction::Follow
        );
        let failed: std::result::Result<Option<String>, &str> = Err("rpc timeout");
        assert_eq!(
            classify_default_sink_result(&failed, true),
            DefaultSinkAction::KeepLastKnown
        );
        assert_eq!(
            classify_default_sink_result(&failed, false),
            DefaultSinkAction::ServerDead
        );
    }

    #[test]
    fn retired_watches_prune_when_receivers_drop() {
        let mut capture = PumpCapture {
            current: None,
            active: false,
            retired_watches: Vec::new(),
        };
        let (active_tx, active_rx) = tokio::sync::watch::channel(None);
        let (retired_tx, retired_rx) = tokio::sync::watch::channel(None);
        capture.retired_watches.push(retired_tx);
        capture.retired_watches.push(active_tx);
        capture.prune_retired();
        assert_eq!(
            capture.retired_watches.len(),
            2,
            "live receivers keep retired senders"
        );
        drop(retired_rx);
        capture.prune_retired();
        assert_eq!(
            capture.retired_watches.len(),
            1,
            "dropped receiver prunes its retired sender"
        );
        assert_eq!(capture.retired_watches[0].receiver_count(), 1);
        drop(active_rx);
        capture.prune_retired();
        assert!(
            capture.retired_watches.is_empty(),
            "all dropped receivers prune all retired senders"
        );
    }

    struct MockServer {
        events: Rc<RefCell<Vec<String>>>,
    }
    impl ModuleServer for MockServer {
        fn unload(&self, index: u32) {
            self.events.borrow_mut().push(format!("unload:{index}"));
        }
        fn finish(&self) -> Result<()> {
            self.events.borrow_mut().push("finish".into());
            Ok(())
        }
    }
    fn mock(events: &Rc<RefCell<Vec<String>>>) -> MockServer {
        MockServer {
            events: events.clone(),
        }
    }

    #[test]
    fn raii_module_guard_unloads_reverse_on_normal_exit() {
        let events = Rc::new(RefCell::new(Vec::new()));
        {
            let mut guard = ModuleGuard::new(mock(&events));
            guard.track(1);
            guard.track(2);
        }
        assert_eq!(&*events.borrow(), &["unload:2", "unload:1", "finish"]);
    }

    #[test]
    fn raii_module_guard_unloads_reverse_on_early_error() {
        fn fail() -> Result<()> {
            Err("early".into())
        }
        fn open_then_fail(server: MockServer) -> Result<()> {
            let mut guard = ModuleGuard::new(server);
            guard.track(10);
            guard.track(20);
            fail()?;
            Ok(())
        }
        let events = Rc::new(RefCell::new(Vec::new()));
        assert!(open_then_fail(mock(&events)).is_err());
        assert_eq!(&*events.borrow(), &["unload:20", "unload:10", "finish"]);
    }

    #[test]
    fn raii_module_guard_unloads_reverse_on_panic_unwind() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut guard = ModuleGuard::new(mock(&events));
            guard.track(100);
            guard.track(200);
            panic!("panic unwind");
        }));
        assert!(result.is_err());
        assert_eq!(&*events.borrow(), &["unload:200", "unload:100", "finish"]);
    }
}
