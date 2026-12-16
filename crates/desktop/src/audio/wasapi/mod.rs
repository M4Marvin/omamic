mod capture;

use crate::audio::active_without_capture_result;
use crate::audio::supervisor::{
    AudioBackend, OpenDisposition, ServeOutcome, SingleOwnerRouteState, WorkerThreadGuard,
    classify_serve_outcome,
};
use crate::log::{error, warning};
use crate::server::{
    ActiveAdmit, ActiveSequencer, AudioHardware, CaptureCommand, CaptureOperation, CaptureRoute,
    CommandTicket, Demand, route_reply_open,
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
    thread,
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
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_FAILED};
use windows_sys::Win32::System::Threading::{
    CreateEventW, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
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

    fn reset(&self) {
        // SAFETY: the event stays open until this Signal is dropped.
        unsafe { ResetEvent(self.0) };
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
    ready: Option<mpsc::SyncSender<Ready>>,
    signal: Arc<Signal>,
}
impl Handoff {
    fn send(&self, item: Ready) -> bool {
        let Some(sender) = self.ready.as_ref() else {
            return false;
        };
        if sender.send(item).is_err() {
            return false;
        }
        self.signal.set();
        true
    }
}
impl Drop for Handoff {
    fn drop(&mut self) {
        // Drop the sender FIRST so any consumer woken by `signal.set()` is causally
        // guaranteed to observe `TryRecvError::Disconnected` after draining buffered items.
        drop(self.ready.take());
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

pub enum DeviceWork {
    Inventory {
        reply: tokio::sync::oneshot::Sender<std::result::Result<Vec<Endpoint>, String>>,
        _permit: tokio::sync::OwnedSemaphorePermit,
    },
    OpenCapture {
        generation: u64,
        route: Route,
    },
    OpenMicSink,
    Changed,
    PowerResume,
    Closed,
    #[cfg(test)]
    Command(CaptureCommand),
}

#[derive(Clone)]
enum CommandSink {
    Direct(mpsc::Sender<CaptureCommand>),
    #[cfg(test)]
    Compat(mpsc::Sender<DeviceWork>),
}

/// The network's handle on the audio thread.
#[derive(Clone)]
pub struct CommandSender {
    sink: CommandSink,
    device: mpsc::Sender<DeviceWork>,
    signal: Option<Arc<Signal>>,
}

impl CommandSender {
    fn new(
        commands: mpsc::Sender<CaptureCommand>,
        device: mpsc::Sender<DeviceWork>,
        signal: Arc<Signal>,
    ) -> Self {
        Self {
            sink: CommandSink::Direct(commands),
            device,
            signal: Some(signal),
        }
    }

    #[cfg(test)]
    pub fn channel() -> (Self, mpsc::Receiver<DeviceWork>) {
        let (device_tx, device_rx) = mpsc::channel();
        (
            Self {
                sink: CommandSink::Compat(device_tx.clone()),
                device: device_tx,
                signal: None,
            },
            device_rx,
        )
    }

    pub fn send(&self, command: CaptureCommand) -> std::result::Result<(), CaptureCommand> {
        let result = match &self.sink {
            CommandSink::Direct(sender) => sender.send(command).map_err(|error| error.0),
            #[cfg(test)]
            CommandSink::Compat(sender) => match sender.send(DeviceWork::Command(command)) {
                Ok(()) => Ok(()),
                Err(error) => match error.0 {
                    DeviceWork::Command(command) => Err(command),
                    _ => Ok(()),
                },
            },
        };
        if result.is_ok()
            && let Some(signal) = &self.signal
        {
            signal.set();
        }
        result
    }

    pub fn notify_power_resume(&self) {
        let _ = self.device.send(DeviceWork::PowerResume);
    }
}

/// What is left for the audio thread once the slow COM work is done.
enum Ready {
    CaptureOpened {
        generation: u64,
        capture: Option<Opened<Box<Capture>>>,
        capture_id: Option<String>,
    },
    Render(Option<Opened<MicSink>>),
    DevicesChanged {
        default_render_id: Option<String>,
    },
}

struct PendingRoute {
    generation: u64,
    route: Route,
    ticket: CommandTicket,
    reply: tokio::sync::oneshot::Sender<Option<CaptureRoute>>,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

/// Enumerates and opens devices, which can take far longer than an audio
/// period, so the audio thread never does. This worker is stateless: route
/// ownership, capture IDs and generations live only on the audio thread.
fn serve_devices(
    work: mpsc::Receiver<DeviceWork>,
    notify: mpsc::Sender<DeviceWork>,
    ready: Handoff,
    outputs: tokio::sync::watch::Sender<()>,
) {
    if wasapi::initialize_mta().ok().is_err() {
        error!("COM unavailable on the device thread; no device changes will be seen");
        return;
    }
    let _com = Com;
    let mut last_outputs: Vec<Endpoint> = capture::outputs().unwrap_or_default();
    let mut callbacks = DeviceEventCallbacks::new();
    let default = notify.clone();
    callbacks.set_default_device_callback(move |direction, role, _| {
        if direction == Direction::Render && role == Role::Console {
            let _ = default.send(DeviceWork::Changed);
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
    let mut registration = DeviceEnumerator::new()
        .and_then(|devices| devices.register_notification_callback(callbacks))
        .inspect_err(|error| {
            warning!(
                "device notifications unavailable: {error}; falling back to periodic device poll"
            )
        })
        .ok();
    loop {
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
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        match received {
            DeviceWork::Closed => {
                // Drop the notification registration before the Com guard deinitializes.
                drop(registration.take());
                break;
            }
            DeviceWork::Inventory { reply, _permit } => {
                let _ = reply.send(capture::outputs().map_err(|error| error.to_string()));
            }
            DeviceWork::OpenCapture { generation, route } => {
                let (capture, capture_id) = match Capture::open(&route) {
                    Ok(opened) => {
                        let id = Some(opened.id.clone());
                        (Some(Opened(Box::new(opened))), id)
                    }
                    Err(error) => {
                        warning!("capture route unavailable: {error}");
                        (None, None)
                    }
                };
                if !ready.send(Ready::CaptureOpened {
                    generation,
                    capture,
                    capture_id,
                }) {
                    break;
                }
            }
            DeviceWork::OpenMicSink => {
                let opened = match MicSink::open() {
                    Ok(mic) => Ready::Render(Some(Opened(mic))),
                    Err(error) => {
                        warning!("virtual microphone unavailable: {error}");
                        Ready::Render(None)
                    }
                };
                if !ready.send(opened) {
                    break;
                }
            }
            DeviceWork::Changed | DeviceWork::PowerResume => {
                let current = capture::outputs().unwrap_or_default();
                if current != last_outputs {
                    outputs.send_replace(());
                    last_outputs = current;
                }
                let default_render_id = capture::select(&Route::Mirror { name: None })
                    .ok()
                    .and_then(|device| device.get_id().ok());
                if !ready.send(Ready::DevicesChanged { default_render_id }) {
                    break;
                }
            }
            #[cfg(test)]
            DeviceWork::Command(_) => {}
        }
    }
}

pub struct WasapiBackend {
    claim: crate::server::Claim,
    route: Option<Route>,
    trusted: Option<bool>,
    stop_signal: Arc<Signal>,
}

impl WasapiBackend {
    pub fn new(
        claim: crate::server::Claim,
        tone: bool,
        route: Option<Route>,
        trusted: Option<bool>,
    ) -> Result<Self> {
        if tone {
            return Err("The PipeWire tone fixture is Linux-only".into());
        }
        // SAFETY: static handler only stores an atomic flag; no UI or allocation.
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(shutdown), 1);
        }
        let stop_signal = Arc::new(Signal::new()?);
        *lock_stop_signal() = stop_signal.0 as isize;
        Ok(Self {
            claim,
            route,
            trusted,
            stop_signal,
        })
    }
}

impl Drop for WasapiBackend {
    fn drop(&mut self) {
        let mut signal = lock_stop_signal();
        if *signal == self.stop_signal.0 as isize {
            *signal = 0;
        }
    }
}

impl AudioBackend for WasapiBackend {
    fn name(&self) -> &'static str {
        "WASAPI"
    }

    fn serve_once(&mut self) -> ServeOutcome {
        if STOP.load(Ordering::Acquire) {
            return ServeOutcome::CleanStop;
        }
        serve(
            &self.claim,
            self.route.clone(),
            self.trusted,
            &self.stop_signal,
        )
    }

    fn wait_for_retry(&mut self, delay: Duration) -> bool {
        let deadline = Instant::now() + delay;
        loop {
            {
                let _guard = lock_stop_signal();
                if STOP.load(Ordering::Acquire) {
                    return true;
                }
                self.stop_signal.reset();
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return STOP.load(Ordering::Acquire);
            }
            let timeout_ms = u32::try_from(remaining.as_millis().min(u128::from(u32::MAX - 1)))
                .unwrap_or(u32::MAX - 1);
            // SAFETY: the stop event stays open for the backend's lifetime.
            let rc = unsafe { WaitForSingleObject(self.stop_signal.0, timeout_ms) };
            if STOP.load(Ordering::Acquire) {
                return true;
            }
            if rc == WAIT_FAILED {
                warning!(
                    "WASAPI retry wait failed: {}",
                    std::io::Error::last_os_error()
                );
                while !STOP.load(Ordering::Acquire) {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    std::thread::sleep(remaining.min(Duration::from_millis(50)));
                }
                return STOP.load(Ordering::Acquire);
            }
        }
    }
}

fn fatal_pending(fatal_error: &Mutex<Option<String>>) -> bool {
    fatal_error
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .is_some()
}

fn serve(
    claim: &crate::server::Claim,
    route: Option<Route>,
    trusted: Option<bool>,
    stop_signal: &Arc<Signal>,
) -> ServeOutcome {
    if let Err(error) = wasapi::initialize_mta().ok() {
        return classify_serve_outcome(
            None,
            Ok(()),
            STOP.load(Ordering::Acquire),
            Some(error.into()),
        );
    }
    let _com = Com;
    crate::platform::pro_audio_thread();
    let saved = crate::server::load_startup_settings(claim);
    let trusted_override = trusted;
    let route = route.unwrap_or_else(|| crate::server::core_route(&saved.settings.route));
    let hardware_route = crate::server::state_route(&route);
    let label = crate::server::saved_label(&saved.settings, &hardware_route);
    let paired_empty = saved.paired_empty;
    let check_updates = saved.settings.check_updates;
    let backend_closed = Arc::new(AtomicBool::new(false));
    let wake = match Wake::try_new() {
        Ok(wake) => wake,
        Err(error) => {
            return classify_serve_outcome(
                None,
                Ok(()),
                STOP.load(Ordering::Acquire),
                Some(error.into()),
            );
        }
    };
    let mut render = MicSink::open()
        .inspect_err(|error| warning!("virtual microphone unavailable: {error}"))
        .ok();
    let mut capture = match Capture::open(&route) {
        Ok(capture) => Some(capture),
        Err(error) => {
            warning!(
                "desktop output capture unavailable at startup ({error}); playback will reject with RouteConflict until a valid route is opened"
            );
            None
        }
    };
    let initial_capture_id = capture.as_ref().map(|c| c.id.clone());
    let reset = Arc::new(AtomicBool::new(true));
    let mic_available = Arc::new(AtomicBool::new(render.is_some()));
    let mut fault = Arc::new(AtomicBool::new(false));
    let mut listening = false;
    let (mic, mut consumer) = pcm::channel();
    let (capture_producer, samples) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
    let mut capture_producer = capture.as_ref().map(|_| capture_producer);
    let (mut demand, requests) = rtrb::RingBuffer::new(8);
    let (commands_tx, commands_rx) = mpsc::channel::<CaptureCommand>();
    let (device_tx, device_rx) = mpsc::channel::<DeviceWork>();
    let guard_notify = device_tx.clone();
    let serve_notify = device_tx.clone();
    let device_notify = device_tx;
    let (outputs_changed, outputs) = tokio::sync::watch::channel(());
    let (mut resolved, output) =
        tokio::sync::watch::channel(capture.as_ref().map(|c| c.id.clone()));
    let opened = capture.as_ref().map(|_| CaptureRoute {
        samples,
        fault: fault.clone(),
        resolved: output,
    });
    let ui = crate::ui_state::UiState::new(render.is_some());
    let fatal_error = Arc::new(Mutex::new(None));
    let fatal = fatal_error.clone();
    let fatal_signal = stop_signal.clone();
    let commands = CommandSender::new(commands_tx, device_notify.clone(), stop_signal.clone());
    let network = match crate::server::start(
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
            route: hardware_route,
            label,
            outputs,
            commands,
            command_slots: Arc::new(tokio::sync::Semaphore::new(8)),
            backend_closed: backend_closed.clone(),
            loaded: saved,
            trusted_override,
            ui: ui.clone(),
        },
        move |message| {
            *fatal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(message);
            fatal_signal.set();
        },
    ) {
        Ok(network) => network,
        Err(error) => {
            return classify_serve_outcome(None, Ok(()), STOP.load(Ordering::Acquire), Some(error));
        }
    };
    let (prepared, ready) = mpsc::sync_channel(4);
    let prepared = Handoff {
        ready: Some(prepared),
        signal: stop_signal.clone(),
    };
    let devices_handle = match thread::Builder::new()
        .name("omamic-devices".into())
        .spawn(move || serve_devices(device_rx, serve_notify, prepared, outputs_changed))
    {
        Ok(handle) => handle,
        Err(error) => {
            return classify_serve_outcome(
                None,
                Ok(()),
                STOP.load(Ordering::Acquire),
                Some(error.into()),
            );
        }
    };
    let mut devices =
        WorkerThreadGuard::new(guard_notify, ready, devices_handle, DeviceWork::Closed);
    let _tray = crate::windows::tray::start(ui.clone(), paired_empty, check_updates, stop);
    let mut mono = [0u8; pcm::CAPACITY * 4];
    let mut stereo = [0u8; pcm::CAPACITY * 8];
    let mut active_seq = ActiveSequencer::new();
    let mut route_state = SingleOwnerRouteState::new(route.output().is_none(), initial_capture_id);
    let mut current_route = route;
    let mut pending_route: Option<PendingRoute> = None;
    let mut mic_open_in_flight = false;
    let mut worker_disconnected = false;
    let mut audio_error: Option<Box<dyn std::error::Error>> = None;
    while !STOP.load(Ordering::Acquire) && !worker_disconnected && !fatal_pending(&fatal_error) {
        loop {
            let Ok((ticket, operation, permit)) = commands_rx.try_recv() else {
                break;
            };
            if ticket.is_cancelled() {
                continue;
            }
            match operation {
                CaptureOperation::Inventory(reply) => {
                    let _ = device_notify.send(DeviceWork::Inventory {
                        reply,
                        _permit: permit,
                    });
                }
                CaptureOperation::Active(active, reply) => match active_seq.admit(&ticket) {
                    ActiveAdmit::Cancelled => {}
                    ActiveAdmit::Stale => {
                        let _ = reply.send(false);
                    }
                    ActiveAdmit::Apply => {
                        let activated = match capture.as_mut() {
                            Some(cap) => match cap.set_active(active) {
                                Ok(()) => Some(true),
                                Err(error) => {
                                    if active {
                                        warning!("could not activate WASAPI capture: {error}");
                                    } else {
                                        warning!("could not deactivate WASAPI capture: {error}");
                                    }
                                    Some(false)
                                }
                            },
                            None => None,
                        };
                        let ok = match activated {
                            Some(ok) => ok,
                            None => active_without_capture_result(active),
                        };
                        if active && activated == Some(false) {
                            capture = None;
                            route_state.clear_active_capture();
                            resolved.send_replace(None);
                        }
                        listening = active && ok;
                        let _ = reply.send(ok);
                    }
                },
                CaptureOperation::Route(new_route, reply) => {
                    if !route_reply_open(&ticket, &reply) {
                        continue;
                    }
                    let generation = route_state.begin_route();
                    let previous = pending_route.replace(PendingRoute {
                        generation,
                        route: new_route.clone(),
                        ticket,
                        reply,
                        _permit: permit,
                    });
                    if let Some(previous) = previous {
                        let _ = previous.reply.send(None);
                    }
                    let _ = device_notify.send(DeviceWork::OpenCapture {
                        generation,
                        route: new_route,
                    });
                }
            }
        }
        loop {
            match devices.try_recv() {
                Ok(next) => match next {
                    Ready::Render(maybe_sink) => {
                        mic_open_in_flight = false;
                        if let Some(Opened(next)) = maybe_sink {
                            if render.is_none() {
                                render = Some(next);
                                mic_available.store(true, Ordering::Release);
                                ui.set_mic_available(true);
                            } else {
                                drop(next);
                            }
                        }
                    }
                    Ready::DevicesChanged { default_render_id } => {
                        if render.is_none() && !mic_open_in_flight {
                            let _ = device_notify.send(DeviceWork::OpenMicSink);
                            mic_open_in_flight = true;
                        }
                        if let Some(generation) = route_state.on_devices_changed(default_render_id)
                        {
                            let _ = device_notify.send(DeviceWork::OpenCapture {
                                generation,
                                route: current_route.clone(),
                            });
                        }
                    }
                    Ready::CaptureOpened {
                        generation,
                        capture: opened,
                        capture_id,
                    } => match route_state.classify_opened(generation) {
                        OpenDisposition::Stale => drop(opened),
                        OpenDisposition::RouteCommand => {
                            let matches_pending = pending_route
                                .as_ref()
                                .is_some_and(|pending| pending.generation == generation);
                            if !matches_pending {
                                drop(opened);
                                route_state.abort_route();
                                continue;
                            }
                            let Some(PendingRoute {
                                route: new_route,
                                ticket,
                                reply,
                                _permit,
                                ..
                            }) = pending_route.take()
                            else {
                                drop(opened);
                                route_state.abort_route();
                                continue;
                            };
                            if !route_reply_open(&ticket, &reply) {
                                let _ = reply.send(None);
                                route_state.abort_route();
                                drop(opened);
                                if let Some(follow_generation) =
                                    route_state.maybe_begin_follow(false)
                                {
                                    let _ = device_notify.send(DeviceWork::OpenCapture {
                                        generation: follow_generation,
                                        route: current_route.clone(),
                                    });
                                }
                                continue;
                            }
                            let Some(Opened(new_capture)) = opened else {
                                let _ = reply.send(None);
                                route_state.abort_route();
                                if let Some(follow_generation) =
                                    route_state.maybe_begin_follow(false)
                                {
                                    let _ = device_notify.send(DeviceWork::OpenCapture {
                                        generation: follow_generation,
                                        route: current_route.clone(),
                                    });
                                }
                                continue;
                            };
                            let new_capture = *new_capture;
                            let (producer, samples) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
                            let new_fault = Arc::new(AtomicBool::new(false));
                            let (resolved_tx, output) =
                                tokio::sync::watch::channel(Some(new_capture.id.clone()));
                            let capture_route = CaptureRoute {
                                samples,
                                fault: new_fault.clone(),
                                resolved: output,
                            };
                            if reply.send(Some(capture_route)).is_err() {
                                route_state.abort_route();
                                drop(new_capture);
                                if let Some(follow_generation) =
                                    route_state.maybe_begin_follow(false)
                                {
                                    let _ = device_notify.send(DeviceWork::OpenCapture {
                                        generation: follow_generation,
                                        route: current_route.clone(),
                                    });
                                }
                                continue;
                            }
                            capture_producer = Some(producer);
                            fault = new_fault;
                            listening = false;
                            resolved = resolved_tx;
                            capture = Some(new_capture);
                            current_route = new_route;
                            route_state.commit_route(current_route.output().is_none(), capture_id);
                            if let Some(follow_generation) = route_state.maybe_begin_follow(false) {
                                let _ = device_notify.send(DeviceWork::OpenCapture {
                                    generation: follow_generation,
                                    route: current_route.clone(),
                                });
                            }
                        }
                        OpenDisposition::FollowReopen => {
                            if capture_producer.is_none() {
                                drop(opened);
                                route_state.finish_follow(None);
                                continue;
                            }
                            match opened {
                                Some(Opened(new_capture)) => {
                                    let mut new_capture = *new_capture;
                                    let mut active_ok = true;
                                    if listening && let Err(error) = new_capture.set_active(true) {
                                        warning!(
                                            "could not activate reopened WASAPI capture: {error}"
                                        );
                                        active_ok = false;
                                    }
                                    if active_ok {
                                        resolved.send_replace(Some(new_capture.id.clone()));
                                        capture = Some(new_capture);
                                        route_state.finish_follow(capture_id);
                                    } else {
                                        capture = None;
                                        resolved.send_replace(None);
                                        route_state.finish_follow(None);
                                    }
                                }
                                None => {
                                    capture = None;
                                    resolved.send_replace(None);
                                    route_state.finish_follow(None);
                                }
                            }
                        }
                    },
                },
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    worker_disconnected = true;
                    break;
                }
            }
        }
        if worker_disconnected {
            break;
        }
        let drain_error = capture
            .as_mut()
            .zip(capture_producer.as_mut())
            .and_then(|(capture, producer)| capture.drain(producer).err());
        if let Some(error) = drain_error {
            warning!("{error}");
            if current_route.output().is_none() {
                capture = None;
                resolved.send_replace(None);
                route_state.clear_active_capture();
                if let Some(generation) = route_state.maybe_begin_follow(true) {
                    let _ = device_notify.send(DeviceWork::OpenCapture {
                        generation,
                        route: current_route.clone(),
                    });
                }
            } else {
                if let Some(capture) = capture.as_mut() {
                    let _ = capture.set_active(false);
                }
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
        let mut events = [stop_signal.0; 3];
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
        let waited = unsafe { WaitForMultipleObjects(count as u32, events.as_ptr(), 0, INFINITE) };
        if waited == WAIT_FAILED {
            audio_error = Some(
                format!(
                    "WaitForMultipleObjects failed: {}",
                    std::io::Error::last_os_error()
                )
                .into(),
            );
            break;
        }
    }
    let mut backend_err = audio_error;
    if backend_err.is_none() && worker_disconnected {
        backend_err = Some("the device thread stopped".into());
    }
    backend_closed.store(true, Ordering::Release);
    let engine_finish = network.finish();
    devices.shutdown_and_join();
    drop(pending_route);
    drop(render);
    drop(capture);
    drop(capture_producer);
    let fatal = fatal_error
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .take();
    classify_serve_outcome(
        fatal,
        engine_finish,
        STOP.load(Ordering::Acquire),
        backend_err,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stateless_device_worker_answers_inventory_and_failed_capture() {
        let (work_tx, work_rx) = mpsc::channel::<DeviceWork>();
        let notify = work_tx.clone();
        let signal = Arc::new(Signal::new().unwrap());
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Ready>(4);
        let ready = Handoff {
            ready: Some(ready_tx),
            signal,
        };
        let (outputs, _outputs_rx) = tokio::sync::watch::channel(());
        let handle = thread::Builder::new()
            .name("test-devices".into())
            .spawn(move || serve_devices(work_rx, notify, ready, outputs))
            .unwrap();

        let (inventory_tx, inventory_rx) = tokio::sync::oneshot::channel();
        let slots = Arc::new(tokio::sync::Semaphore::new(1));
        let permit = slots.try_acquire_owned().unwrap();
        work_tx
            .send(DeviceWork::Inventory {
                reply: inventory_tx,
                _permit: permit,
            })
            .unwrap();
        assert!(inventory_rx.blocking_recv().is_ok());

        let missing = Route::Mirror {
            name: Some("no such output".into()),
        };
        work_tx
            .send(DeviceWork::OpenCapture {
                generation: 7,
                route: missing,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "capture-open reply timed out");
            match ready_rx.recv_timeout(remaining).unwrap() {
                Ready::CaptureOpened {
                    generation: 7,
                    capture: None,
                    capture_id: None,
                } => break,
                Ready::CaptureOpened { .. } => panic!("unexpected capture open"),
                _ => {}
            }
        }
        work_tx.send(DeviceWork::Closed).unwrap();
        drop(work_tx);
        handle.join().unwrap();
    }
}
