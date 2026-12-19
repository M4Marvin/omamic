mod capture;

use crate::audio::active_without_capture_result;
use crate::audio::supervisor::{
    AudioBackend, AudioSupervisor, OpenDisposition, ServeOutcome, SingleOwnerRouteState,
    SupervisorAction, SupervisorEvent, SupervisorState, WorkerThreadGuard, classify_serve_outcome,
};
use crate::audio::wasapi_policy::{self, WasapiErrorKind};
use crate::log::{debug, error, info, warning};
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
use wasapi::{DeviceEnumerator, DeviceEventCallbacks, Direction, Role, SampleType, WaveFormat};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_RATEADJUST,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient, IAudioClockAdjustment,
    IAudioRenderClient,
};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Parent, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW,
    CR_BUFFER_SMALL, CR_SUCCESS,
};
use windows_sys::Win32::Devices::Properties::{DEVPKEY_Device_Service, DEVPROPTYPE};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_FAILED, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};

const EXPLICIT_RECOVER_GEN_BASE: u64 = 1 << 63;

#[derive(Debug)]
struct ClassifiedWasapiError {
    kind: WasapiErrorKind,
    message: String,
}

impl std::fmt::Display for ClassifiedWasapiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ClassifiedWasapiError {}

fn classify_error(error: &(dyn std::error::Error + 'static)) -> WasapiErrorKind {
    if let Some(classified) = error.downcast_ref::<ClassifiedWasapiError>() {
        return classified.kind;
    }
    if let Some(wasapi_err) = error.downcast_ref::<wasapi::WasapiError>()
        && let wasapi::WasapiError::Windows(win_err) = wasapi_err
    {
        return wasapi_policy::classify_wasapi_hresult(win_err.code().0);
    }
    if let Some(win_err) = error.downcast_ref::<windows_core::Error>() {
        return wasapi_policy::classify_wasapi_hresult(win_err.code().0);
    }
    WasapiErrorKind::Other
}

fn wrap_wasapi_error(context: &str, error: wasapi::WasapiError) -> Box<dyn std::error::Error> {
    let kind = match &error {
        wasapi::WasapiError::Windows(win_err) => {
            wasapi_policy::classify_wasapi_hresult(win_err.code().0)
        }
        _ => WasapiErrorKind::Other,
    };
    let message = match wasapi_policy::error_remediation(kind) {
        Some(remediation) => format!("{context}: {error} ({remediation})"),
        None => format!("{context}: {error}"),
    };
    Box::new(ClassifiedWasapiError { kind, message })
}

fn dispatch_supervisor(
    supervisor: &mut AudioSupervisor,
    ui: Option<&crate::ui_state::UiState>,
    event: SupervisorEvent,
) {
    let action = supervisor.transition(event);
    let label = supervisor.state_label();
    if let Some(ui) = ui {
        ui.set_audio_state(label);
    }
    match action {
        SupervisorAction::None => {}
        SupervisorAction::StartBackend => debug!("audio supervisor: starting WASAPI backend"),
        SupervisorAction::RebindAfter { delay, attempt } => {
            info!(
                "audio supervisor: rebinding WASAPI (attempt {attempt} in {} ms, gen={})",
                delay.as_millis(),
                supervisor.generation()
            );
        }
        SupervisorAction::PauseForSuspend => debug!("audio supervisor: paused for suspend"),
        SupervisorAction::ResumeAfterSettle { settle } => {
            info!(
                "audio supervisor: resuming after {} ms settle",
                settle.as_millis()
            );
        }
        SupervisorAction::EmitFault { code, remediation } => {
            error!("audio supervisor fault [{code}]: {remediation}");
        }
        SupervisorAction::Shutdown => info!("audio supervisor: stopped"),
    }
}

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

struct Handoff {
    ready: Option<mpsc::Sender<Ready>>,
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

pub(crate) fn adapter_service_for_id(id: &str) -> Option<String> {
    let mut node_id: Vec<u16> = format!("SWD\\MMDEVAPI\\{id}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut node = 0;
    // SAFETY: the node id buffer stays alive for the duration of the call.
    let located =
        unsafe { CM_Locate_DevNodeW(&mut node, node_id.as_mut_ptr(), CM_LOCATE_DEVNODE_NORMAL) };
    if located != CR_SUCCESS {
        return None;
    }
    let mut parent = 0;
    // SAFETY: parent is written by the call and is plain u32.
    if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS {
        return None;
    }
    adapter_service(parent)
}

fn is_cable(device: &wasapi::Device) -> bool {
    let friendly = device.get_friendlyname().unwrap_or_default();
    let description = device.get_description().ok();
    let service = device
        .get_id()
        .ok()
        .and_then(|id| adapter_service_for_id(&id));
    wasapi_policy::is_vbcable_render_device(&friendly, service.as_deref(), description.as_deref())
}

pub fn is_cable_id(id: &str) -> bool {
    wasapi_policy::is_vbcable_service(adapter_service_for_id(id).as_deref())
}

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
        self.0.event.0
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
        let frames = render.available_frames()? as usize;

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
        render.write_bytes(&stereo[..frames * 8])?;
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
    // Keep COM interfaces before `event` so they stop and drop before CloseHandle.
    client: IAudioClient,
    render: IAudioRenderClient,
    clock_adjust: Option<IAudioClockAdjustment>,
    event: Signal,
    buffer_frames: u32,
    bytes_per_frame: usize,
}
impl Render {
    fn try_init(
        device: &wasapi::Device,
        format: &WaveFormat,
        with_rate_adjust: bool,
    ) -> std::result::Result<(IAudioClient, Option<IAudioClockAdjustment>), wasapi::WasapiError>
    {
        let wrapper = device.get_iaudioclient()?;
        let client = wrapper.as_iaudioclient().clone();
        let mut stream_flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
            | AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
        if with_rate_adjust {
            stream_flags |= AUDCLNT_STREAMFLAGS_RATEADJUST;
        }
        // SAFETY: `client` is a fresh uninitialized shared-mode IAudioClient and
        // `format` stays alive for the duration of the call.
        unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                stream_flags,
                200_000,
                0,
                format.as_waveformatex_ref(),
                None,
            )?;
        }
        let clock_adjust = if with_rate_adjust {
            // SAFETY: `client` was initialized with AUDCLNT_STREAMFLAGS_RATEADJUST.
            unsafe { client.GetService::<IAudioClockAdjustment>() }.ok()
        } else {
            None
        };
        Ok((client, clock_adjust))
    }

    fn open() -> Result<Self> {
        let devices = DeviceEnumerator::new()?.get_device_collection(Direction::Render)?;
        let device = (0..devices.get_nbr_devices()?)
            .filter_map(|i| devices.get_device_at_index(i).ok())
            .filter(is_cable)
            .min_by_key(|device| {
                !device
                    .get_description()
                    .is_ok_and(|pin| pin.eq_ignore_ascii_case("CABLE Input"))
            })
            .ok_or("VB-CABLE is not installed; install VB-CABLE and select CABLE Output in calling apps (listen-back remains available)")?;
        let format = WaveFormat::new(32, 32, SampleType::Float, pcm::RATE as usize, 2, None);
        let bytes_per_frame = format.get_blockalign() as usize;
        let (client, clock_adjust) = match Self::try_init(&device, &format, true) {
            Ok((client, clock_adjust)) => {
                if clock_adjust.is_none() {
                    warning!(
                        "VB-CABLE IAudioClockAdjustment unavailable; using software clock skew controller"
                    );
                }
                (client, clock_adjust)
            }
            Err(rate_err) => {
                let kind = match &rate_err {
                    wasapi::WasapiError::Windows(win_err) => {
                        wasapi_policy::classify_wasapi_hresult(win_err.code().0)
                    }
                    _ => WasapiErrorKind::Other,
                };
                if matches!(
                    kind,
                    WasapiErrorKind::DeviceInUse
                        | WasapiErrorKind::DeviceInvalidated
                        | WasapiErrorKind::ServiceNotRunning
                ) {
                    return Err(wrap_wasapi_error(
                        "VB-CABLE render initialization failed",
                        rate_err,
                    ));
                }
                warning!(
                    "VB-CABLE RATEADJUST unavailable ({rate_err}); falling back to shared autoconvert render"
                );
                Self::try_init(&device, &format, false).map_err(|err| {
                    wrap_wasapi_error("VB-CABLE render initialization failed", err)
                })?
            }
        };
        let event = Signal::new()?;
        let raw_event = windows::Win32::Foundation::HANDLE(event.0);
        // SAFETY: `event` is stored after `client` and stays valid until after `client` drops.
        unsafe { client.SetEventHandle(raw_event)? };
        // SAFETY: `client` was initialized above.
        let buffer_frames = unsafe { client.GetBufferSize()? };
        // SAFETY: `client` was initialized for shared render above.
        let render = unsafe { client.GetService::<IAudioRenderClient>()? };
        // SAFETY: `client` is initialized with its event handle set.
        unsafe { client.Start()? };
        Ok(Self {
            client,
            render,
            clock_adjust,
            event,
            buffer_frames,
            bytes_per_frame,
        })
    }

    fn available_frames(&self) -> Result<u32> {
        // SAFETY: `client` is initialized and started on this audio thread.
        let padding = unsafe { self.client.GetCurrentPadding()? };
        Ok(self.buffer_frames.saturating_sub(padding))
    }

    fn write_bytes(&self, bytes: &[u8]) -> Result<()> {
        let frames = bytes.len() / self.bytes_per_frame;
        if frames == 0 {
            return Ok(());
        }
        let frames_u32 = u32::try_from(frames)?;
        // SAFETY: `render` belongs to this initialized stream; `frames_u32`
        // does not exceed available buffer space.
        let ptr = unsafe { self.render.GetBuffer(frames_u32)? };
        // SAFETY: `GetBuffer` returned space for `bytes.len()` writable bytes,
        // not yet released.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        }
        // SAFETY: releases the exact frame count acquired above.
        unsafe { self.render.ReleaseBuffer(frames_u32, 0)? };
        Ok(())
    }

    #[allow(dead_code)]
    pub fn set_sample_rate(&self, rate: f32) -> Result<bool> {
        let Some(clock_adjust) = self.clock_adjust.as_ref() else {
            return Ok(false);
        };
        if !rate.is_finite() || rate <= 0.0 {
            return Err("invalid sample rate for IAudioClockAdjustment".into());
        }
        // SAFETY: `clock_adjust` comes from this RATEADJUST stream and `rate` is finite and positive.
        unsafe { clock_adjust.SetSampleRate(rate)? };
        Ok(true)
    }
}
impl Drop for Render {
    fn drop(&mut self) {
        // SAFETY: stopping our own initialized audio client; ignore errors on drop.
        let _ = unsafe { self.client.Stop() };
    }
}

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
}

#[derive(Clone)]
pub struct CommandSender {
    commands: mpsc::Sender<CaptureCommand>,
    device: mpsc::Sender<DeviceWork>,
    signal: Option<Arc<Signal>>,
    power_resume: Arc<AtomicBool>,
}

impl CommandSender {
    fn new(
        commands: mpsc::Sender<CaptureCommand>,
        device: mpsc::Sender<DeviceWork>,
        signal: Arc<Signal>,
        power_resume: Arc<AtomicBool>,
    ) -> Self {
        Self {
            commands,
            device,
            signal: Some(signal),
            power_resume,
        }
    }

    #[cfg(test)]
    pub(crate) fn channel() -> (Self, mpsc::Receiver<CaptureCommand>) {
        let (commands, commands_rx) = mpsc::channel();
        let (device, _device_rx) = mpsc::channel();
        (
            Self {
                commands,
                device,
                signal: None,
                power_resume: Arc::new(AtomicBool::new(false)),
            },
            commands_rx,
        )
    }

    pub fn send(&self, command: CaptureCommand) -> std::result::Result<(), CaptureCommand> {
        let result = self.commands.send(command).map_err(|error| error.0);
        if result.is_ok()
            && let Some(signal) = &self.signal
        {
            signal.set();
        }
        result
    }

    pub fn notify_power_resume(&self) {
        self.power_resume.store(true, Ordering::Release);
        let _ = self.device.send(DeviceWork::PowerResume);
        if let Some(signal) = &self.signal {
            signal.set();
        }
    }
}

enum Ready {
    CaptureOpened {
        generation: u64,
        capture: Option<Opened<Box<Capture>>>,
        capture_id: Option<String>,
        default_is_vbcable: bool,
    },
    Render(Option<Opened<MicSink>>),
    DevicesChanged {
        default_render_id: Option<String>,
        available_output_ids: Vec<String>,
    },
}

struct PendingRoute {
    generation: u64,
    route: Route,
    ticket: CommandTicket,
    reply: tokio::sync::oneshot::Sender<Option<CaptureRoute>>,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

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
    let _mmcss = crate::platform::pro_audio_thread();
    let mut last_outputs: Vec<Endpoint> = capture::outputs().unwrap_or_default();
    let mut callbacks = DeviceEventCallbacks::new();
    let default = notify.clone();
    callbacks.set_default_device_callback(move |direction, role, _| {
        if direction == Direction::Render && matches!(role, Role::Console | Role::Multimedia) {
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
    let mut registration = DeviceEnumerator::new()
        .and_then(|devices| devices.register_notification_callback(callbacks))
        .inspect_err(|error| warning!("device notifications unavailable: {error}"))
        .ok();
    loop {
        let received = match work.recv_timeout(Duration::from_secs(3)) {
            Ok(received) => received,
            Err(mpsc::RecvTimeoutError::Timeout) => DeviceWork::Changed,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        match received {
            DeviceWork::Closed => {
                drop(registration.take());
                break;
            }
            DeviceWork::Inventory { reply, _permit } => {
                let _ = reply.send(capture::outputs().map_err(|error| error.to_string()));
            }
            DeviceWork::OpenCapture { generation, route } => {
                let (capture, capture_id, default_is_vbcable) = match Capture::open(&route) {
                    Ok(opened) => {
                        let id = Some(opened.id.clone());
                        (Some(Opened(Box::new(opened))), id, false)
                    }
                    Err(error) => {
                        let default_is_vbcable = error
                            .to_string()
                            .contains(wasapi_policy::DEFAULT_PLAYBACK_IS_VBCABLE_MSG);
                        warning!("capture route unavailable: {error}");
                        (None, None, default_is_vbcable)
                    }
                };
                if !ready.send(Ready::CaptureOpened {
                    generation,
                    capture,
                    capture_id,
                    default_is_vbcable,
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
                let available_output_ids: Vec<String> = current
                    .iter()
                    .map(|endpoint| endpoint.name.clone())
                    .collect();
                if current != last_outputs {
                    outputs.send_replace(());
                    last_outputs = current;
                }
                let default_render_id = capture::select(&Route::Mirror { name: None })
                    .ok()
                    .and_then(|device| device.get_id().ok());
                if !ready.send(Ready::DevicesChanged {
                    default_render_id,
                    available_output_ids,
                }) {
                    break;
                }
            }
        }
    }
}

pub struct WasapiBackend {
    claim: crate::server::Claim,
    route: Option<Route>,
    trusted: Option<bool>,
    stop_signal: Arc<Signal>,
    supervisor: AudioSupervisor,
}

impl WasapiBackend {
    pub fn new(
        claim: crate::server::Claim,
        route: Option<Route>,
        trusted: Option<bool>,
    ) -> Result<Self> {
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
            supervisor: AudioSupervisor::new(),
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
            dispatch_supervisor(&mut self.supervisor, None, SupervisorEvent::Stop);
            return ServeOutcome::CleanStop;
        }
        dispatch_supervisor(&mut self.supervisor, None, SupervisorEvent::Start);
        serve(
            &self.claim,
            self.route.clone(),
            self.trusted,
            &self.stop_signal,
            &mut self.supervisor,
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
    supervisor: &mut AudioSupervisor,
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
    let _mmcss = crate::platform::pro_audio_thread();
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
    let mut startup_default_is_vbcable = false;
    let mut capture = match Capture::open(&route) {
        Ok(capture) => Some(capture),
        Err(error) => {
            startup_default_is_vbcable = error
                .to_string()
                .contains(wasapi_policy::DEFAULT_PLAYBACK_IS_VBCABLE_MSG);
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
    ui.set_audio_state(supervisor.state_label());
    if startup_default_is_vbcable {
        dispatch_supervisor(
            supervisor,
            Some(&ui),
            SupervisorEvent::Fault {
                code: "default_playback_is_vbcable".to_string(),
                remediation: wasapi_policy::DEFAULT_PLAYBACK_IS_VBCABLE_MSG.to_string(),
            },
        );
    } else if let Some(cap) = capture.as_ref() {
        dispatch_supervisor(
            supervisor,
            Some(&ui),
            SupervisorEvent::Running {
                endpoint_id: Some(cap.id.clone()),
            },
        );
    } else if render.is_some() {
        dispatch_supervisor(
            supervisor,
            Some(&ui),
            SupervisorEvent::Running { endpoint_id: None },
        );
    }
    let fatal_error = Arc::new(Mutex::new(None));
    let fatal = fatal_error.clone();
    let fatal_signal = stop_signal.clone();
    let power_resume = Arc::new(AtomicBool::new(false));
    let commands = CommandSender::new(
        commands_tx,
        device_notify.clone(),
        stop_signal.clone(),
        power_resume.clone(),
    );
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
    let (prepared, ready) = mpsc::channel();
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
    let mut explicit_recover_gen: Option<u64> = None;
    let mut next_explicit_recover_gen: u64 = EXPLICIT_RECOVER_GEN_BASE;
    let mut mic_open_in_flight = false;
    let mut worker_disconnected = false;
    let mut audio_error: Option<Box<dyn std::error::Error>> = None;
    let mut was_suspended = ui.status_telemetry().suspended;
    if was_suspended {
        dispatch_supervisor(supervisor, Some(&ui), SupervisorEvent::PowerSuspend);
    }
    while !STOP.load(Ordering::Acquire) && !worker_disconnected && !fatal_pending(&fatal_error) {
        let suspended = ui.status_telemetry().suspended;
        if suspended && !was_suspended {
            was_suspended = true;
            dispatch_supervisor(supervisor, Some(&ui), SupervisorEvent::PowerSuspend);
        } else if !suspended && was_suspended {
            was_suspended = false;
            dispatch_supervisor(supervisor, Some(&ui), SupervisorEvent::PowerResume);
        }
        if power_resume.swap(false, Ordering::AcqRel)
            && matches!(
                supervisor.state(),
                SupervisorState::Rebinding { reason, .. } if reason == "power_suspend"
            )
        {
            was_suspended = false;
            dispatch_supervisor(supervisor, Some(&ui), SupervisorEvent::PowerResume);
        }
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
                            None => active_without_capture_result(),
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
                    explicit_recover_gen = None;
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
                    Ready::DevicesChanged {
                        default_render_id,
                        available_output_ids,
                    } => {
                        if render.is_none() && !mic_open_in_flight {
                            let _ = device_notify.send(DeviceWork::OpenMicSink);
                            mic_open_in_flight = true;
                        }
                        if let Some(generation) =
                            route_state.on_devices_changed(default_render_id.clone())
                        {
                            dispatch_supervisor(
                                supervisor,
                                Some(&ui),
                                SupervisorEvent::DefaultDeviceChanged {
                                    endpoint_id: default_render_id,
                                },
                            );
                            let _ = device_notify.send(DeviceWork::OpenCapture {
                                generation,
                                route: current_route.clone(),
                            });
                        } else if matches!(
                            supervisor.state(),
                            SupervisorState::Rebinding { reason, .. } if reason == "power_resume"
                        ) {
                            if let Some(cap) = capture.as_ref() {
                                dispatch_supervisor(
                                    supervisor,
                                    Some(&ui),
                                    SupervisorEvent::Running {
                                        endpoint_id: Some(cap.id.clone()),
                                    },
                                );
                            } else if render.is_some() {
                                dispatch_supervisor(
                                    supervisor,
                                    Some(&ui),
                                    SupervisorEvent::Running { endpoint_id: None },
                                );
                            }
                        } else if capture.is_none()
                            && capture_producer.is_some()
                            && pending_route.is_none()
                            && explicit_recover_gen.is_none()
                            && let Route::Mirror {
                                name: Some(target_id),
                            } = &current_route
                            && available_output_ids.iter().any(|id| id == target_id)
                        {
                            let generation = next_explicit_recover_gen;
                            next_explicit_recover_gen = next_explicit_recover_gen.wrapping_add(1);
                            explicit_recover_gen = Some(generation);
                            dispatch_supervisor(
                                supervisor,
                                Some(&ui),
                                SupervisorEvent::DefaultDeviceChanged {
                                    endpoint_id: Some(target_id.clone()),
                                },
                            );
                            let _ = device_notify.send(DeviceWork::OpenCapture {
                                generation,
                                route: current_route.clone(),
                            });
                        } else if matches!(
                            supervisor.state(),
                            SupervisorState::Rebinding { reason, .. } if reason == "power_resume"
                        ) {
                            if let Some(cap) = capture.as_ref() {
                                dispatch_supervisor(
                                    supervisor,
                                    Some(&ui),
                                    SupervisorEvent::Running {
                                        endpoint_id: Some(cap.id.clone()),
                                    },
                                );
                            } else if render.is_some() {
                                dispatch_supervisor(
                                    supervisor,
                                    Some(&ui),
                                    SupervisorEvent::Running { endpoint_id: None },
                                );
                            }
                        }
                    }
                    Ready::CaptureOpened {
                        generation,
                        capture: opened,
                        capture_id,
                        default_is_vbcable,
                    } if explicit_recover_gen == Some(generation) => {
                        explicit_recover_gen = None;
                        if capture_producer.is_none() || pending_route.is_some() {
                            drop(opened);
                            continue;
                        }
                        if let Some(Opened(new_capture)) = opened {
                            let mut new_capture = *new_capture;
                            let mut active_ok = true;
                            if listening && let Err(error) = new_capture.set_active(true) {
                                warning!("could not reactivate recovered WASAPI capture: {error}");
                                active_ok = false;
                            }
                            if active_ok {
                                let endpoint_id = new_capture.id.clone();
                                fault.store(false, Ordering::Release);
                                resolved.send_replace(Some(endpoint_id.clone()));
                                capture = Some(new_capture);
                                route_state.commit_route(false, capture_id);
                                if matches!(supervisor.state(), SupervisorState::Faulted { .. }) {
                                    dispatch_supervisor(
                                        supervisor,
                                        Some(&ui),
                                        SupervisorEvent::Start,
                                    );
                                }
                                dispatch_supervisor(
                                    supervisor,
                                    Some(&ui),
                                    SupervisorEvent::Running {
                                        endpoint_id: Some(endpoint_id),
                                    },
                                );
                                wake.signal();
                            }
                        } else if default_is_vbcable {
                            dispatch_supervisor(
                                supervisor,
                                Some(&ui),
                                SupervisorEvent::Fault {
                                    code: "default_playback_is_vbcable".to_string(),
                                    remediation: wasapi_policy::DEFAULT_PLAYBACK_IS_VBCABLE_MSG
                                        .to_string(),
                                },
                            );
                        }
                    }
                    Ready::CaptureOpened {
                        generation,
                        capture: opened,
                        capture_id,
                        default_is_vbcable,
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
                                if default_is_vbcable {
                                    dispatch_supervisor(
                                        supervisor,
                                        Some(&ui),
                                        SupervisorEvent::Fault {
                                            code: "default_playback_is_vbcable".to_string(),
                                            remediation:
                                                wasapi_policy::DEFAULT_PLAYBACK_IS_VBCABLE_MSG
                                                    .to_string(),
                                        },
                                    );
                                }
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
                            let mut new_capture = *new_capture;
                            if listening && let Err(error) = new_capture.set_active(true) {
                                warning!("could not activate WASAPI capture route: {error}");
                                drop(new_capture);
                                route_state.abort_route();
                                let _ = reply.send(None);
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
                            let endpoint_id = new_capture.id.clone();
                            let (producer, samples) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
                            let new_fault = Arc::new(AtomicBool::new(false));
                            let (resolved_tx, output) =
                                tokio::sync::watch::channel(Some(endpoint_id.clone()));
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
                            resolved = resolved_tx;
                            capture = Some(new_capture);
                            current_route = new_route;
                            route_state.commit_route(current_route.output().is_none(), capture_id);
                            if matches!(supervisor.state(), SupervisorState::Faulted { .. }) {
                                dispatch_supervisor(supervisor, Some(&ui), SupervisorEvent::Start);
                            }
                            dispatch_supervisor(
                                supervisor,
                                Some(&ui),
                                SupervisorEvent::Running {
                                    endpoint_id: Some(endpoint_id),
                                },
                            );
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
                                        let endpoint_id = new_capture.id.clone();
                                        resolved.send_replace(Some(endpoint_id.clone()));
                                        capture = Some(new_capture);
                                        route_state.finish_follow(capture_id);
                                        if matches!(
                                            supervisor.state(),
                                            SupervisorState::Faulted { .. }
                                        ) {
                                            dispatch_supervisor(
                                                supervisor,
                                                Some(&ui),
                                                SupervisorEvent::Start,
                                            );
                                        }
                                        dispatch_supervisor(
                                            supervisor,
                                            Some(&ui),
                                            SupervisorEvent::Running {
                                                endpoint_id: Some(endpoint_id),
                                            },
                                        );
                                    } else {
                                        capture = None;
                                        resolved.send_replace(None);
                                        route_state.finish_follow(None);
                                    }
                                }
                                None => {
                                    if default_is_vbcable {
                                        dispatch_supervisor(
                                            supervisor,
                                            Some(&ui),
                                            SupervisorEvent::Fault {
                                                code: "default_playback_is_vbcable".to_string(),
                                                remediation:
                                                    wasapi_policy::DEFAULT_PLAYBACK_IS_VBCABLE_MSG
                                                        .to_string(),
                                            },
                                        );
                                    }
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
            let kind = classify_error(error.as_ref());
            match wasapi_policy::error_remediation(kind) {
                Some(remediation) => {
                    warning!("WASAPI capture error ({kind:?}): {error} ({remediation})")
                }
                None => warning!("{error}"),
            }
            let lost_id = capture
                .as_ref()
                .map(|c| c.id.clone())
                .unwrap_or_else(|| "default".to_string());
            let is_follow = current_route.output().is_none();
            match kind {
                WasapiErrorKind::ServiceNotRunning => dispatch_supervisor(
                    supervisor,
                    Some(&ui),
                    SupervisorEvent::AudioServerRestart {
                        reason: format!("service_not_running: {error}"),
                    },
                ),
                WasapiErrorKind::DeviceInvalidated => dispatch_supervisor(
                    supervisor,
                    Some(&ui),
                    SupervisorEvent::DeviceUnplugged {
                        endpoint_id: lost_id,
                        fallback_available: is_follow,
                    },
                ),
                WasapiErrorKind::DeviceInUse => dispatch_supervisor(
                    supervisor,
                    Some(&ui),
                    SupervisorEvent::Fault {
                        code: "device_in_use".to_string(),
                        remediation: wasapi_policy::error_remediation(kind)
                            .unwrap_or("Audio device is in use")
                            .to_string(),
                    },
                ),
                WasapiErrorKind::Other => {
                    if is_follow {
                        dispatch_supervisor(
                            supervisor,
                            Some(&ui),
                            SupervisorEvent::AudioServerRestart {
                                reason: error.to_string(),
                            },
                        );
                    }
                }
            }
            if is_follow {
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
                capture = None;
                resolved.send_replace(None);
                route_state.clear_active_capture();
                explicit_recover_gen = None;
                fault.store(true, Ordering::Release);
                wake.signal();
            }
        }
        if let Some(r) = &render {
            let result = r.write_period(&mut consumer, &mut demand, &reset, &mut mono, &mut stereo);
            if let Err(error) = result {
                let kind = classify_error(error.as_ref());
                match wasapi_policy::error_remediation(kind) {
                    Some(remediation) => warning!(
                        "virtual microphone write failed ({kind:?}): {error} ({remediation})"
                    ),
                    None => warning!("virtual microphone write failed: {error}"),
                }
                match kind {
                    WasapiErrorKind::DeviceInUse => dispatch_supervisor(
                        supervisor,
                        Some(&ui),
                        SupervisorEvent::Fault {
                            code: "device_in_use".to_string(),
                            remediation: wasapi_policy::error_remediation(kind)
                                .unwrap_or("VB-CABLE is in use")
                                .to_string(),
                        },
                    ),
                    WasapiErrorKind::ServiceNotRunning => dispatch_supervisor(
                        supervisor,
                        Some(&ui),
                        SupervisorEvent::AudioServerRestart {
                            reason: format!("service_not_running: {error}"),
                        },
                    ),
                    WasapiErrorKind::DeviceInvalidated => dispatch_supervisor(
                        supervisor,
                        Some(&ui),
                        SupervisorEvent::DeviceUnplugged {
                            endpoint_id: "vb-cable".to_string(),
                            fallback_available: true,
                        },
                    ),
                    WasapiErrorKind::Other => {}
                }
                render = None;
                mic_available.store(false, Ordering::Release);
                ui.set_mic_available(false);
                consumer.clear();
                if !mic_open_in_flight {
                    let _ = device_notify.send(DeviceWork::OpenMicSink);
                    mic_open_in_flight = true;
                }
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
        let waited = unsafe {
            WaitForMultipleObjects(
                count as u32,
                events.as_ptr(),
                0,
                wasapi_policy::LOOPBACK_WAIT_TIMEOUT_MS,
            )
        };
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
        if waited == WAIT_TIMEOUT {
            continue;
        }
    }
    let mut backend_err = audio_error;
    if backend_err.is_none() && worker_disconnected {
        backend_err = Some("the device thread stopped".into());
    }
    if STOP.load(Ordering::Acquire) {
        dispatch_supervisor(supervisor, Some(&ui), SupervisorEvent::Stop);
    } else if let Some(err) = backend_err.as_ref() {
        dispatch_supervisor(
            supervisor,
            Some(&ui),
            SupervisorEvent::AudioServerRestart {
                reason: err.to_string(),
            },
        );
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
        let (ready_tx, ready_rx) = mpsc::channel::<Ready>();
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
                    ..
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
