mod capture;

use crate::audio::backoff::Backoff;
use crate::log::{error, warning};
use crate::server::{
    ActiveAdmit, ActiveSequencer, AudioHardware, CaptureCommand, CaptureOperation, CaptureRoute,
    CommandTicket, Demand, RouteGenTracker, route_reply_open,
};
use capture::{Capture, Result};
use omamic_core::wake::Wake;
use omamic_core::{
    pcm,
    protocol::{Endpoint, Route},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use wasapi::{
    AudioClient, AudioRenderClient, DeviceEnumerator, DeviceEventCallbacks, Direction, Handle,
    Role, SampleType, StreamMode, WaveFormat,
};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Parent, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW,
    CR_BUFFER_SMALL, CR_SUCCESS,
};
use windows_sys::Win32::Devices::Properties::{DEVPKEY_Device_Service, DEVPROPTYPE};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::{
    CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects,
};

static STOP: AtomicBool = AtomicBool::new(false);
static STOP_SIGNAL: Mutex<isize> = Mutex::new(0);
fn stop() {
    STOP.store(true, Ordering::Release);
    let signal = lock_stop_signal();
    if *signal != 0 {
        // SAFETY: the guard keeps run() from closing the event behind us.
        unsafe { SetEvent(*signal as HANDLE) };
    }
}

fn lock_stop_signal() -> std::sync::MutexGuard<'static, isize> {
    STOP_SIGNAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
unsafe extern "system" fn shutdown(_: u32) -> i32 {
    stop();
    1
}

/// An auto-reset event the audio loop sleeps on besides the device events.
struct Signal(HANDLE);
// SAFETY: an event may be set and waited on from any thread.
unsafe impl Send for Signal {}
// SAFETY: as above; setting an event needs no exclusive access.
unsafe impl Sync for Signal {}
impl Signal {
    fn new() -> Result<Self> {
        // SAFETY: default security, auto-reset, initially unset and unnamed.
        let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(handle))
    }
    fn set(&self) {
        // SAFETY: the event stays open until this Signal is dropped.
        unsafe { SetEvent(self.0) };
    }
}
impl Drop for Signal {
    fn drop(&mut self) {
        // SAFETY: this Signal owns the handle and nothing uses it afterwards.
        unsafe { CloseHandle(self.0) };
    }
}

/// How the device thread hands work to the audio loop. Dropping it wakes the
/// loop too, so the loop notices the device thread has stopped.
struct Handoff {
    ready: mpsc::SyncSender<Ready>,
    signal: Arc<Signal>,
}
impl Handoff {
    fn send(&self, ready: Ready) -> std::result::Result<(), mpsc::SendError<Ready>> {
        self.ready.send(ready)?;
        self.signal.set();
        Ok(())
    }
}
impl Drop for Handoff {
    fn drop(&mut self) {
        self.signal.set();
    }
}
struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        wasapi::deinitialize();
    }
}

/// Identifies VB-CABLE by the driver service of the adapter its endpoint
/// hangs off, never by an endpoint name people can rename in Sound settings
/// or a driver that decorates its own interface registration (VB-CABLE
/// prefixes deduped installs: "2- VB-Audio Virtual Cable"). Every endpoint
/// lives under a `SWD\MMDEVAPI\` device node whose parent is the adapter
/// device; the adapter reports its driver service (`VBAudioVACMME` for
/// VB-CABLE) as a device property.
fn is_cable(device: &wasapi::Device) -> bool {
    device.get_id().is_ok_and(|id| is_cable_id(&id))
}

/// Whether an MMDevice endpoint id hangs off the VB-CABLE adapter. The
/// pairing window reuses this on raw endpoint ids from IMMDevice::GetId.
pub fn is_cable_id(id: &str) -> bool {
    let mut node_id: Vec<u16> = format!("SWD\\MMDEVAPI\\{id}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut node = 0;
    // SAFETY: the node id buffer stays alive for the duration of the call.
    let located =
        unsafe { CM_Locate_DevNodeW(&mut node, node_id.as_mut_ptr(), CM_LOCATE_DEVNODE_NORMAL) };
    if located != CR_SUCCESS {
        return false;
    }
    let mut parent = 0;
    // SAFETY: parent is written by the call and is plain u32.
    if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS {
        return false;
    }
    adapter_service(parent) == Some("VBAudioVACMME".to_string())
}

/// Reads the driver service of an adapter device node. The property call
/// rejects a null property type, so one is always supplied.
fn adapter_service(node: u32) -> Option<String> {
    let mut property_type: DEVPROPTYPE = 0;
    let mut len = 0;
    // SAFETY: len is written by the call; the other pointers are constants.
    let sized = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            &DEVPKEY_Device_Service,
            &mut property_type,
            std::ptr::null_mut(),
            &mut len,
            0,
        )
    };
    if sized != CR_BUFFER_SMALL || len == 0 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    let mut property_type: DEVPROPTYPE = 0;
    // SAFETY: buf is sized to len and only read from after the call.
    let filled = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            &DEVPKEY_Device_Service,
            &mut property_type,
            buf.as_mut_ptr(),
            &mut len,
            0,
        )
    };
    if filled != CR_SUCCESS {
        return None;
    }
    // SAFETY: len was set by the call above to the bytes written into buf,
    // which holds that many bytes of UTF-16 data.
    let units = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u16, len as usize / 2) };
    String::from_utf16_lossy(units)
        .trim_end_matches('\0')
        .to_string()
        .into()
}

/// Returns `true` if a VB-CABLE render endpoint is present and active.
pub fn vbcable_present() -> bool {
    let com_init = wasapi::initialize_mta().is_ok();
    let found = (|| -> Result<bool> {
        let devices = DeviceEnumerator::new()?.get_device_collection(Direction::Render)?;
        let count = devices.get_nbr_devices()?;
        Ok((0..count)
            .filter_map(|i| devices.get_device_at_index(i).ok())
            .any(|device| is_cable(&device)))
    })()
    .unwrap_or(false);
    if com_init {
        wasapi::deinitialize();
    }
    found
}

struct MicSink(Render);

impl MicSink {
    fn open() -> Result<Self> {
        Render::open().map(Self)
    }

    fn event_handle(&self) -> HANDLE {
        self.0.event.as_handle().0
    }

    fn write_period(
        &self,
        consumer: &mut pcm::PcmConsumer,
        demand: &mut rtrb::Producer<Demand>,
        reset: &AtomicBool,
        mono: &mut [u8],
        stereo: &mut [u8],
    ) -> Result<()> {
        let restart = reset.swap(false, Ordering::AcqRel);
        if restart {
            consumer.clear();
        }
        let render = &self.0;
        let frames = render.client.get_available_space_in_frames()? as usize;
        // A stalled device (VB-CABLE backlog) can report more space than
        // our period buffers hold: render one bufferful now, the rest on
        // the next period, instead of killing the virtual mic.
        let frames = frames.min(pcm::CAPACITY);
        consumer.render(&mut mono[..frames * 4]);
        for (source, dest) in mono[..frames * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(stereo.as_chunks_mut::<8>().0.iter_mut())
        {
            dest[..4].copy_from_slice(source);
            dest[4..].copy_from_slice(source);
        }
        render.render.write_to_device(&stereo[..frames * 8], None)?;
        if frames > 0
            && demand
                .push(Demand {
                    frames,
                    at: Instant::now(),
                    reset: restart,
                })
                .is_err()
        {
            reset.store(true, Ordering::Release);
        }
        Ok(())
    }
}

struct Render {
    client: AudioClient,
    render: AudioRenderClient,
    event: Handle,
}
impl Render {
    fn open() -> Result<Self> {
        let devices = DeviceEnumerator::new()?.get_device_collection(Direction::Render)?;
        let device = (0..devices.get_nbr_devices()?)
            .filter_map(|i| devices.get_device_at_index(i).ok())
            .filter(is_cable)
            .min_by_key(|device| {
                !device
                    .get_description()
                    .is_ok_and(|pin| pin == "CABLE Input")
            })
            .ok_or("VB-CABLE is not installed; install VB-CABLE and select CABLE Output in calling apps (listen-back remains available)")?;
        let mut client = device.get_iaudioclient()?;
        client.initialize_client(
            &WaveFormat::new(32, 32, SampleType::Float, pcm::RATE as usize, 2, None),
            Direction::Render,
            StreamMode::EventsShared {
                autoconvert: true,
                buffer_duration_hns: 200000,
            },
            None,
        )?;
        let event = client.set_get_eventhandle()?;
        let render = client.get_audiorenderclient()?;
        client.start_stream()?;
        Ok(Self {
            client,
            render,
            event,
        })
    }
}
impl Drop for Render {
    fn drop(&mut self) {
        let _ = self.client.stop_stream();
    }
}

/// A WASAPI object on its way from the device thread to the audio thread.
struct Opened<T>(T);
// SAFETY: COM objects made in the multithreaded apartment may be called from
// any thread that joined it, which both threads do, and only the thread that
// holds the value uses it.
unsafe impl<T> Send for Opened<T> {}

type Permit = tokio::sync::OwnedSemaphorePermit;

pub enum DeviceWork {
    Command(CaptureCommand),
    RouteFinished {
        route_gen: u64,
        committed: Option<(Route, Option<String>)>,
    },
    Reopen,
    /// An endpoint appeared, went away or was reconfigured.
    Changed,
    Closed,
}

struct Commands(mpsc::Sender<DeviceWork>);
impl Drop for Commands {
    fn drop(&mut self) {
        let _ = self.0.send(DeviceWork::Closed);
    }
}

/// The network's handle on the device thread. Notifications also queue
/// work there, so the thread stops when the last of these handles is dropped,
/// not when its channel disconnects.
#[derive(Clone)]
pub struct CommandSender(Arc<Commands>);
impl CommandSender {
    pub fn channel() -> (Self, mpsc::Receiver<DeviceWork>) {
        let (sender, work) = mpsc::channel();
        (Self(Arc::new(Commands(sender))), work)
    }
    pub fn send(
        &self,
        command: CaptureCommand,
    ) -> std::result::Result<(), mpsc::SendError<DeviceWork>> {
        self.0.0.send(DeviceWork::Command(command))
    }
    fn notifier(&self) -> mpsc::Sender<DeviceWork> {
        self.0.0.clone()
    }
    pub fn notify_power_resume(&self) {
        let _ = self.0.0.send(DeviceWork::Changed);
    }
}

/// What is left for the audio thread once the slow COM work is done.
enum Ready {
    Active(
        CommandTicket,
        bool,
        tokio::sync::oneshot::Sender<bool>,
        Permit,
    ),
    Route {
        route_gen: u64,
        ticket: CommandTicket,
        capture: Option<Opened<Box<Capture>>>,
        follows: bool,
        route: Route,
        capture_id: Option<String>,
        reply: tokio::sync::oneshot::Sender<Option<CaptureRoute>>,
        _permit: Permit,
    },
    Render(Opened<MicSink>),
    Moved {
        route_gen: u64,
        capture: Option<Opened<Box<Capture>>>,
    },
}

fn reopen_route(route: &Route, capture: &mut Option<String>, route_gen: u64) -> Ready {
    let opened = Capture::open(route)
        .inspect_err(|error| warning!("capture route unavailable: {error}"))
        .ok();
    *capture = opened.as_ref().map(|c| c.id.clone());
    Ready::Moved {
        route_gen,
        capture: opened.map(Box::new).map(Opened),
    }
}

fn check_devices(
    route: &Route,
    capture: &mut Option<String>,
    route_gen: u64,
    last_outputs: &mut Vec<Endpoint>,
    outputs: &tokio::sync::watch::Sender<()>,
    mic_available: &AtomicBool,
    ready: &Handoff,
) -> std::result::Result<Option<Ready>, ()> {
    // The 3 s poll also lands here: only a real device change
    // may wake the phone's route list, not the timer.
    let current = capture::outputs().unwrap_or_default();
    if current != *last_outputs {
        outputs.send_replace(());
        *last_outputs = current;
    }
    if !mic_available.load(Ordering::Acquire)
        && let Ok(sink) = MicSink::open()
    {
        ready.send(Ready::Render(Opened(sink))).map_err(|_| ())?;
    }
    let follow = matches!(route, Route::Mirror { name: None });
    let selected = capture::select(route)
        .ok()
        .and_then(|device| device.get_id().ok());
    Ok((follow && (*capture).as_deref() != selected.as_deref())
        .then(|| reopen_route(route, capture, route_gen)))
}

/// Enumerates and opens devices, which can take far longer than an audio
/// period, so the audio thread never does. `route` and `capture` describe what
/// the audio thread currently captures.
fn serve_devices(
    work: mpsc::Receiver<DeviceWork>,
    notify: mpsc::Sender<DeviceWork>,
    ready: Handoff,
    mic_available: Arc<AtomicBool>,
    outputs: tokio::sync::watch::Sender<()>,
    mut route: Route,
    mut capture: Option<String>,
) {
    if wasapi::initialize_mta().ok().is_err() {
        error!("COM unavailable on the device thread; no device changes will be seen");
        return;
    }
    let _com = Com;
    let mut committed_gen: u64 = 0;
    let mut next_route_gen: u64 = 1;
    let mut in_flight_routes: usize = 0;
    let mut devices_dirty: bool = false;
    let mut last_outputs: Vec<Endpoint> = capture::outputs().unwrap_or_default();
    let mut callbacks = DeviceEventCallbacks::new();
    let default = notify.clone();
    callbacks.set_default_device_callback(move |direction, role, _| {
        if direction == Direction::Render && role == Role::Console {
            let _ = default.send(DeviceWork::Reopen);
        }
    });
    let state = notify.clone();
    callbacks.set_device_state_callback(move |_, _| drop(state.send(DeviceWork::Changed)));
    let added = notify.clone();
    callbacks.set_device_added_callback(move |_| drop(added.send(DeviceWork::Changed)));
    let removed = notify.clone();
    callbacks.set_device_removed_callback(move |_| drop(removed.send(DeviceWork::Changed)));
    callbacks.set_property_value_callback(move |_, _| drop(notify.send(DeviceWork::Changed)));
    // Without notifications the thread must still follow devices, so the
    // receive below falls back to a periodic poll.
    let registration = DeviceEnumerator::new()
        .and_then(|devices| devices.register_notification_callback(callbacks))
        .inspect_err(|error| {
            warning!(
                "device notifications unavailable: {error}; falling back to periodic device poll"
            )
        })
        .ok();
    loop {
        let follow = matches!(route, Route::Mirror { name: None });
        let received = if registration.is_some() {
            work.recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else {
            work.recv_timeout(Duration::from_secs(3))
        };
        let received = match received {
            Ok(received) => received,
            // Poll for device changes when notifications are unavailable.
            Err(mpsc::RecvTimeoutError::Timeout) => DeviceWork::Changed,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        let next = match received {
            DeviceWork::Command((ticket, operation, permit)) => {
                if ticket.is_cancelled() {
                    None
                } else {
                    match operation {
                        CaptureOperation::Inventory(reply) => {
                            let _ = reply.send(capture::outputs().map_err(|e| e.to_string()));
                            None
                        }
                        CaptureOperation::Active(active, reply) => {
                            Some(Ready::Active(ticket, active, reply, permit))
                        }
                        CaptureOperation::Route(request, reply) => {
                            if !route_reply_open(&ticket, &reply) {
                                None
                            } else {
                                match Capture::open(&request) {
                                    Ok(opened) => {
                                        if !route_reply_open(&ticket, &reply) {
                                            drop(opened);
                                            None
                                        } else {
                                            let route_gen = next_route_gen;
                                            next_route_gen += 1;
                                            in_flight_routes += 1;
                                            let capture_id = Some(opened.id.clone());
                                            let follows =
                                                matches!(request, Route::Mirror { name: None });
                                            Some(Ready::Route {
                                                route_gen,
                                                ticket,
                                                capture: Some(Opened(Box::new(opened))),
                                                follows,
                                                route: request,
                                                capture_id,
                                                reply,
                                                _permit: permit,
                                            })
                                        }
                                    }
                                    Err(error) => {
                                        warning!("capture route unavailable: {error}");
                                        let _ = reply.send(None);
                                        None
                                    }
                                }
                            }
                        }
                    }
                }
            }
            DeviceWork::RouteFinished {
                route_gen,
                committed,
            } => {
                in_flight_routes = in_flight_routes.saturating_sub(1);
                let mut next = None;
                if let Some((committed_route, committed_capture)) = committed
                    && route_gen > committed_gen
                {
                    committed_gen = route_gen;
                    route = committed_route;
                    capture = committed_capture;
                    if devices_dirty {
                        devices_dirty = false;
                        match check_devices(
                            &route,
                            &mut capture,
                            committed_gen,
                            &mut last_outputs,
                            &outputs,
                            &mic_available,
                            &ready,
                        ) {
                            Ok(ready_item) => next = ready_item,
                            Err(()) => return,
                        }
                    }
                }
                if in_flight_routes == 0 {
                    devices_dirty = false;
                }
                next
            }
            DeviceWork::Reopen => {
                if in_flight_routes > 0 {
                    devices_dirty = true;
                }
                follow.then(|| reopen_route(&route, &mut capture, committed_gen))
            }
            DeviceWork::Changed => {
                if in_flight_routes > 0 {
                    devices_dirty = true;
                }
                match check_devices(
                    &route,
                    &mut capture,
                    committed_gen,
                    &mut last_outputs,
                    &outputs,
                    &mic_available,
                    &ready,
                ) {
                    Ok(next) => next,
                    Err(()) => return,
                }
            }
            DeviceWork::Closed => return,
        };
        if let Some(next) = next
            && ready.send(next).is_err()
        {
            return;
        }
    }
}

pub fn run(
    claim: &crate::server::Claim,
    tone: bool,
    route: Option<Route>,
    trusted: Option<bool>,
) -> Result<()> {
    if tone {
        return Err("The PipeWire tone fixture is Linux-only".into());
    }
    // SAFETY: static handler only stores an atomic flag; no UI or allocation.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(shutdown), 1);
    }
    let mut backoff = Backoff::default();
    while !STOP.load(Ordering::Acquire) {
        let started = Instant::now();
        let served = serve(claim, route.clone(), trusted);
        if STOP.load(Ordering::Acquire) {
            return served;
        }
        if let Err(error) = served {
            warning!("{error}");
        }
        // A session that ran a while earns a fresh, short backoff.
        if started.elapsed() >= Duration::from_secs(30) {
            backoff = Backoff::default();
        }
        let delay = backoff.next();
        warning!("restarting WASAPI audio in {} ms", delay.as_millis());
        std::thread::sleep(delay);
    }
    Ok(())
}

fn serve(claim: &crate::server::Claim, route: Option<Route>, trusted: Option<bool>) -> Result<()> {
    wasapi::initialize_mta().ok()?;
    let _com = Com;
    crate::platform::pro_audio_thread();
    let saved = crate::server::load_startup_settings(claim);
    let trusted_override = trusted;
    let route = route.unwrap_or_else(|| crate::server::core_route(&saved.settings.route));
    let route_state = crate::server::state_route(&route);
    let label = crate::server::saved_label(&saved.settings, &route_state);
    let paired_empty = saved.paired_empty;
    let check_updates = saved.settings.check_updates;
    let backend_closed = Arc::new(AtomicBool::new(false));
    let mut render = MicSink::open()
        .inspect_err(|error| warning!("virtual microphone unavailable: {error}"))
        .ok();
    let mut capture = Capture::open(&route)
        .inspect_err(|error| warning!("capture route unavailable: {error}"))
        .ok();
    let wake = Wake::try_new()?;
    let reset = Arc::new(AtomicBool::new(true));
    let mic_available = Arc::new(AtomicBool::new(render.is_some()));
    let mut fault = Arc::new(AtomicBool::new(false));
    let mut follow = matches!(route, Route::Mirror { name: None });
    let mut listening = false;
    let (mic, mut consumer) = pcm::channel();
    let (mut captured, samples) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
    let (mut demand, requests) = rtrb::RingBuffer::new(8);
    let (commands, work) = CommandSender::channel();
    let notify = commands.notifier();
    let reopen = commands.notifier();
    let route_finished = commands.notifier();
    let (outputs_changed, outputs) = tokio::sync::watch::channel(());
    let (mut resolved, output) =
        tokio::sync::watch::channel(capture.as_ref().map(|c| c.id.clone()));
    // While following the default, this loop reopens the device itself and
    // keeps feeding the same ring, so the capture exists even with no device.
    let opened = if follow || capture.is_some() {
        Some(CaptureRoute {
            samples,
            fault: fault.clone(),
            resolved: output,
        })
    } else {
        None
    };
    let ui = crate::ui_state::UiState::new(render.is_some());
    let network = crate::server::start(
        claim,
        AudioHardware {
            rig: crate::media_pump::SessionAudioRig {
                mic,
                demand: requests,
                wake: wake.clone(),
                reset: reset.clone(),
                capture: opened,
            },
            mic_available: mic_available.clone(),
            route: route_state.clone(),
            label,
            outputs,
            commands,
            command_slots: Arc::new(tokio::sync::Semaphore::new(8)),
            backend_closed: backend_closed.clone(),
            loaded: saved,
            trusted_override,
            ui: ui.clone(),
        },
        stop,
    )?;
    let _tray = crate::windows::tray::start(ui.clone(), paired_empty, check_updates, stop);
    let signal = Arc::new(Signal::new()?);
    let (prepared, ready) = mpsc::sync_channel(4);
    let prepared = Handoff {
        ready: prepared,
        signal: signal.clone(),
    };
    let devices = {
        let mic_available = mic_available.clone();
        let capture = capture.as_ref().map(|c| c.id.clone());
        std::thread::Builder::new()
            .name("omamic-devices".into())
            .spawn(move || {
                serve_devices(
                    work,
                    notify,
                    prepared,
                    mic_available,
                    outputs_changed,
                    route,
                    capture,
                )
            })?
    };
    let mut mono = [0u8; pcm::CAPACITY * 4];
    let mut stereo = [0u8; pcm::CAPACITY * 8];
    *lock_stop_signal() = signal.0 as isize;
    let mut active_seq = ActiveSequencer::new();
    let mut audio_route_gen = RouteGenTracker::new();
    while !STOP.load(Ordering::Acquire) && !devices.is_finished() {
        while let Ok(next) = ready.try_recv() {
            match next {
                Ready::Active(ticket, active, reply, _permit) => match active_seq.admit(&ticket) {
                    ActiveAdmit::Cancelled => {}
                    ActiveAdmit::Stale => {
                        let _ = reply.send(false);
                    }
                    ActiveAdmit::Apply => {
                        let ok = match &mut capture {
                            Some(c) => c.set_active(active).is_ok(),
                            None => follow,
                        };
                        listening = active && ok;
                        let _ = reply.send(ok);
                    }
                },
                Ready::Route {
                    route_gen,
                    ticket,
                    capture: opened,
                    follows,
                    route: new_route,
                    capture_id,
                    reply,
                    _permit,
                } => {
                    if !audio_route_gen.is_newer(route_gen) || !route_reply_open(&ticket, &reply) {
                        let _ = route_finished.send(DeviceWork::RouteFinished {
                            route_gen,
                            committed: None,
                        });
                        continue;
                    }
                    let Some(Opened(next)) = opened else {
                        let _ = reply.send(None);
                        let _ = route_finished.send(DeviceWork::RouteFinished {
                            route_gen,
                            committed: None,
                        });
                        continue;
                    };
                    let next = *next;
                    let (producer, samples) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
                    let new_fault = Arc::new(AtomicBool::new(false));
                    let (resolved_tx, output) = tokio::sync::watch::channel(Some(next.id.clone()));
                    let route = CaptureRoute {
                        samples,
                        fault: new_fault.clone(),
                        resolved: output,
                    };
                    if reply.send(Some(route)).is_err() {
                        let _ = route_finished.send(DeviceWork::RouteFinished {
                            route_gen,
                            committed: None,
                        });
                        continue;
                    }
                    let _ = audio_route_gen.admit_route(route_gen);
                    captured = producer;
                    fault = new_fault;
                    follow = follows;
                    listening = false;
                    resolved = resolved_tx;
                    capture = Some(next);
                    let _ = route_finished.send(DeviceWork::RouteFinished {
                        route_gen,
                        committed: Some((new_route, capture_id)),
                    });
                }
                Ready::Render(Opened(next)) => {
                    render = Some(next);
                    mic_available.store(true, Ordering::Release);
                    ui.set_mic_available(true);
                }
                Ready::Moved {
                    route_gen,
                    capture: next,
                } => {
                    if !audio_route_gen.admit_moved(route_gen) {
                        continue;
                    }
                    capture = next.map(|Opened(next)| *next);
                    if listening
                        && let Some(c) = &mut capture
                        && c.set_active(true).is_err()
                    {
                        capture = None;
                    }
                    resolved.send_replace(capture.as_ref().map(|c| c.id.clone()));
                }
            }
        }
        if let Some(c) = &mut capture
            && let Err(error) = c.drain(&mut captured)
        {
            warning!("{error}");
            if follow {
                capture = None;
                resolved.send_replace(None);
                let _ = reopen.send(DeviceWork::Reopen);
            } else {
                let _ = c.set_active(false);
                fault.store(true, Ordering::Release);
                wake.signal();
            }
        }
        if let Some(r) = &render {
            let result = r.write_period(&mut consumer, &mut demand, &reset, &mut mono, &mut stereo);
            if let Err(error) = result {
                warning!("{error}");
                render = None;
                mic_available.store(false, Ordering::Release);
                ui.set_mic_available(false);
                consumer.clear();
            }
        }
        wake.signal();
        let mut events = [signal.0; 3];
        let mut count = 1;
        if let Some(r) = &render {
            events[count] = r.event_handle();
            count += 1;
        }
        if let Some(c) = capture.as_ref().filter(|c| c.active) {
            events[count] = c.event.as_handle().0;
            count += 1;
        }
        // SAFETY: each handle stays open across the wait: the signal for the
        // whole loop, the device events while `render` and `capture` own them.
        unsafe { WaitForMultipleObjects(count as u32, events.as_ptr(), 0, INFINITE) };
    }
    // Clear the handle under the same lock that `stop()` reads, so the
    // event can never be signalled after it is closed.
    *lock_stop_signal() = 0;
    backend_closed.store(true, Ordering::Release);
    // Release the port before the loop rebinds it, but a teardown error is
    // not what the retry is for.
    if let Err(error) = network.finish() {
        warning!("network shutdown failed: {error}");
    }
    if !STOP.load(Ordering::Acquire) {
        return Err("the device thread stopped".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_are_listed_and_failed_routes_reply_without_the_audio_thread() {
        let (commands, work) = CommandSender::channel();
        let notify = commands.notifier();
        let signal = Arc::new(Signal::new().unwrap());
        let woken = || {
            // SAFETY: the test holds the signal open across the check.
            unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(signal.0, 0) == 0 }
        };
        let missing = Route::Mirror {
            name: Some("no such output".into()),
        };
        let (prepared, _ready) = mpsc::sync_channel(4);
        let prepared = Handoff {
            ready: prepared,
            signal: signal.clone(),
        };
        let initial = missing.clone();
        let devices = std::thread::spawn(move || {
            serve_devices(
                work,
                notify,
                prepared,
                Arc::new(AtomicBool::new(true)),
                tokio::sync::watch::channel(()).0,
                initial,
                None,
            )
        });
        let slots = Arc::new(tokio::sync::Semaphore::new(2));
        let (listed, inventory) = tokio::sync::oneshot::channel();
        commands
            .send((
                CommandTicket::new(1),
                CaptureOperation::Inventory(listed),
                slots.clone().try_acquire_owned().unwrap(),
            ))
            .unwrap();
        // Nothing drains `ready` here: the answer cannot depend on the audio loop.
        assert!(inventory.blocking_recv().is_ok());
        let (opened, route_reply) = tokio::sync::oneshot::channel();
        commands
            .send((
                CommandTicket::new(2),
                CaptureOperation::Route(missing, opened),
                slots.try_acquire_owned().unwrap(),
            ))
            .unwrap();
        assert!(
            matches!(route_reply.blocking_recv(), Ok(None)),
            "failed route open must answer None without handing work to the audio thread"
        );
        drop(commands);
        devices.join().unwrap();
        assert!(woken(), "a stopped device thread must wake the audio loop");
    }

    #[test]
    fn stale_moved_after_route_commit_is_ignored() {
        let mut generations = RouteGenTracker::new();
        assert!(generations.admit_route(1), "route gen 1 commits");
        let stale = Ready::Moved {
            route_gen: 0,
            capture: None,
        };
        let Ready::Moved { route_gen, .. } = stale else {
            panic!("constructed Ready::Moved");
        };
        assert!(
            !generations.admit_moved(route_gen),
            "Ready::Moved(0) after route gen 1 must be discarded"
        );
        assert!(
            generations.admit_moved(1),
            "Moved for the committed route generation is accepted"
        );
    }
}
