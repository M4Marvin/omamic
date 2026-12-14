//! Desktop binary startup and the live coordinator runtime: binds the
//! QUIC v3 endpoint, loads identity/settings/trust through DesktopStore,
//! spawns the coordinator with a LiveCoordinatorRuntime that owns the
//! session audio rig by value, the media pump, voice workers, capture
//! routing, human approvals, discovery, and power-resume recovery.
use crate::approval::{Answer, Request as ApprovalRequest};
use crate::coordinator::{CoordinatorInput, CoordinatorRuntime};
use crate::identity::Identity;
use crate::log::{info, warning};
use crate::media_pump::{MediaPumpArgs, MediaPumpHandle, SessionAudioRig};
use crate::persistence::{DesktopStore, LoadedSettings, PersistenceHandle};
use crate::ui_state::UiState;
use omamic_core::protocol::{Endpoint, Route, close};
use omamic_core::transport;
use omamic_state::desktop::{DesktopConfig, DesktopEvent, PeerSourceId};
use omamic_state::types::{
    CertDer, Code, ConnId, DisplayName, Endpoint as StateEndpoint, EndpointList, EndpointText,
    Epoch, OpId, PlatformText, Route as StateRoute, Suppression as StateSuppression,
    SuppressionList, VoiceRuntime as StateVoiceRuntime,
};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, watch};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn computer_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| fs::read_to_string("/proc/sys/kernel/hostname").ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty() && name.len() <= 63 && !name.chars().any(char::is_control))
        .unwrap_or_else(|| "omamic computer".into())
}

fn detect_lan_ipv4() -> std::net::Ipv4Addr {
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0")
        && sock.connect("1.1.1.1:80").is_ok()
        && let Ok(std::net::SocketAddr::V4(addr)) = sock.local_addr()
        && !addr.ip().is_unspecified()
    {
        return *addr.ip();
    }
    std::net::Ipv4Addr::LOCALHOST
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone, Copy)]
pub struct Demand {
    pub frames: usize,
    pub at: Instant,
    pub reset: bool,
}

pub enum CaptureOperation {
    Active(bool, oneshot::Sender<bool>),
    Inventory(oneshot::Sender<std::result::Result<Vec<Endpoint>, String>>),
    Route(Route, oneshot::Sender<Option<CaptureRoute>>),
}

pub type Resolved = tokio::sync::watch::Receiver<Option<String>>;

pub struct CaptureRoute {
    pub samples: rtrb::Consumer<crate::audio::Captured>,
    pub fault: Arc<AtomicBool>,
    pub resolved: Resolved,
}

pub type CaptureCommand = (CaptureOperation, tokio::sync::OwnedSemaphorePermit);

/// Lock-free startup input from an audio backend: the session rig moves
/// by value through MediaPump sessions, and the remaining fields are
/// immutable configuration or shared atomic/watch state.
pub struct AudioHardware {
    pub rig: SessionAudioRig,
    pub mic_available: Arc<AtomicBool>,
    pub route: StateRoute,
    pub label: Option<String>,
    pub outputs: tokio::sync::watch::Receiver<()>,
    pub commands: crate::audio::CommandSender,
    pub command_slots: Arc<tokio::sync::Semaphore>,
    pub trusted_override: Option<bool>,
    pub ui: Arc<UiState>,
}

/// The right to serve phones, which one omamic holds for its whole life.
pub struct Claim {
    _lock: fs::File,
    path: PathBuf,
}

impl Claim {
    pub fn dir(&self) -> &Path {
        self.path.parent().unwrap_or_else(|| Path::new("."))
    }
}

/// Taken before touching the sound server, whose leftovers from an earlier
/// omamic are removed on start.
pub fn claim() -> Result<Claim> {
    let directory = crate::identity::directory()?;
    fs::create_dir_all(&directory)?;
    let lock = crate::identity::agent_lock(&directory)?.ok_or("omamic is already running")?;
    Ok(Claim {
        _lock: lock,
        path: directory.join("identity.json"),
    })
}

/// Saved startup settings through DesktopStore (v3 with v2 migration and
/// corrupt-file quarantine), so backends never import the legacy
/// settings module.
pub fn load_startup_settings(claim: &Claim) -> LoadedSettings {
    DesktopStore::open(claim.dir().to_path_buf()).load_settings()
}

/// The saved label names only the saved route.
pub fn saved_label(saved: &LoadedSettings, route: &StateRoute) -> Option<String> {
    (saved.route == *route)
        .then(|| saved.label.clone())
        .flatten()
        .map(|label| label.as_str().to_owned())
}

pub fn core_route(route: &StateRoute) -> Route {
    let StateRoute::Mirror { name } = route;
    Route::Mirror {
        name: name.as_ref().map(|name| name.as_str().to_owned()),
    }
}

pub fn state_route(route: &Route) -> StateRoute {
    let Route::Mirror { name } = route;
    StateRoute::Mirror {
        name: name.as_deref().and_then(EndpointText::new),
    }
}

fn state_suppression(suppression: omamic_core::protocol::Suppression) -> Option<StateSuppression> {
    match suppression {
        omamic_core::protocol::Suppression::None => Some(StateSuppression::None),
        omamic_core::protocol::Suppression::Rnnoise => Some(StateSuppression::Rnnoise),
        omamic_core::protocol::Suppression::DeepFilterNet => Some(StateSuppression::DeepFilterNet),
        omamic_core::protocol::Suppression::DpdfNet => None,
    }
}

fn core_voice(voice: omamic_state::types::VoiceSettings) -> omamic_core::protocol::VoiceSettings {
    use omamic_state::types::SuppressionLevel as StateLevel;
    omamic_core::protocol::VoiceSettings {
        suppression: match voice.suppression {
            StateSuppression::None => omamic_core::protocol::Suppression::None,
            StateSuppression::Rnnoise => omamic_core::protocol::Suppression::Rnnoise,
            StateSuppression::DeepFilterNet => omamic_core::protocol::Suppression::DeepFilterNet,
        },
        level: match voice.level {
            StateLevel::Light => omamic_core::protocol::SuppressionLevel::Light,
            StateLevel::Balanced => omamic_core::protocol::SuppressionLevel::Balanced,
            StateLevel::Max => omamic_core::protocol::SuppressionLevel::Max,
            StateLevel::CustomDb(db) => omamic_core::protocol::SuppressionLevel::CustomDb(db.get()),
        },
        voice_chain: omamic_core::protocol::VoiceChainConfig {
            high_pass: voice.voice_chain.high_pass,
            voice_gate_expander: voice.voice_chain.voice_gate_expander,
            auto_leveling: voice.voice_chain.auto_leveling,
        },
        eq_db: [
            voice.eq_db[0].get(),
            voice.eq_db[1].get(),
            voice.eq_db[2].get(),
        ],
    }
}

fn state_voice_runtime(runtime: omamic_core::protocol::VoiceRuntime) -> StateVoiceRuntime {
    match runtime {
        omamic_core::protocol::VoiceRuntime::Off => StateVoiceRuntime::Off,
        omamic_core::protocol::VoiceRuntime::Active => StateVoiceRuntime::Active,
        omamic_core::protocol::VoiceRuntime::Bypassed => StateVoiceRuntime::Bypassed,
        omamic_core::protocol::VoiceRuntime::Recovering => StateVoiceRuntime::Recovering,
    }
}

pub struct Network {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<transport::Result<()>>>,
}

impl Network {
    /// Stops the engine and returns why it ended, if it failed first.
    pub fn finish(mut self) -> Result<()> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        match self.thread.take().map(std::thread::JoinHandle::join) {
            None | Some(Ok(Ok(()))) => Ok(()),
            Some(Ok(Err(error))) => Err(error),
            Some(Err(_)) => Err("the secure engine panicked".into()),
        }
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Calls failed unless the engine exits successfully. The drop guard also
/// runs while a panic unwinds out of Runtime::block_on.
struct FailureCallback<F: FnOnce()> {
    callback: Option<F>,
}

impl<F: FnOnce()> FailureCallback<F> {
    fn new(callback: F) -> Self {
        Self {
            callback: Some(callback),
        }
    }

    fn disarm(&mut self) {
        self.callback = None;
    }
}

impl<F: FnOnce()> Drop for FailureCallback<F> {
    fn drop(&mut self) {
        if let Some(callback) = self.callback.take() {
            callback();
        }
    }
}

/// The live CoordinatorRuntime: owns the idle rig, the active pump,
/// prepared workers, approval prompts, and the backend command channel.
/// Every Mutex guard is dropped before any await.
struct LiveCoordinatorRuntime {
    rig: Arc<Mutex<Option<SessionAudioRig>>>,
    pump: Arc<Mutex<Option<MediaPumpHandle>>>,
    rig_return_rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<SessionAudioRig>>>>,
    pending_workers: Arc<Mutex<HashMap<OpId, crate::audio::voice::Worker>>>,
    installed_worker: Arc<Mutex<Option<OpId>>>,
    approvals: Arc<Mutex<HashMap<OpId, oneshot::Sender<()>>>>,
    commands: Arc<crate::audio::CommandSender>,
    command_slots: Arc<tokio::sync::Semaphore>,
    ui: Arc<UiState>,
    resume_tx: watch::Sender<u64>,
    discovery_tx: watch::Sender<u64>,
}

fn install_worker_on(
    pump: &Mutex<Option<MediaPumpHandle>>,
    pending: &Mutex<HashMap<OpId, crate::audio::voice::Worker>>,
    installed: &Mutex<Option<OpId>>,
    op: OpId,
    worker: crate::audio::voice::Worker,
    start_mic: Option<Epoch>,
) {
    if lock(pump).is_some() {
        let pumped = {
            let slot = lock(pump);
            match &*slot {
                Some(handle) => {
                    let pumped = handle.install_voice_worker(op, Some(Box::new(worker)));
                    if pumped {
                        *lock(installed) = Some(op);
                        if let Some(epoch) = start_mic {
                            handle.start_mic(epoch);
                        }
                    }
                    pumped
                }
                None => false,
            }
        };
        if !pumped {
            warning!("voice worker install for {op:?} failed; worker dropped with the command");
        }
        return;
    }
    // No pump yet: the worker stays pending and is dropped by retire
    // instead of leaking a thread.
    lock(pending).insert(op, worker);
}

async fn capture_command<T>(
    commands: &crate::audio::CommandSender,
    slots: &Arc<tokio::sync::Semaphore>,
    build: impl FnOnce(oneshot::Sender<T>) -> CaptureOperation,
) -> Option<T> {
    let permit = match slots.clone().acquire_owned().await {
        Ok(permit) => permit,
        Err(_) => return None,
    };
    let (reply_tx, reply_rx) = oneshot::channel();
    if commands.send((build(reply_tx), permit)).is_err() {
        return None;
    }
    reply_rx.await.ok()
}

struct ReleaseParts {
    pump: Arc<Mutex<Option<MediaPumpHandle>>>,
    rig: Arc<Mutex<Option<SessionAudioRig>>>,
    rig_return_rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<SessionAudioRig>>>>,
    commands: Arc<crate::audio::CommandSender>,
    command_slots: Arc<tokio::sync::Semaphore>,
    installed_worker: Arc<Mutex<Option<OpId>>>,
}

impl ReleaseParts {
    fn from_runtime(runtime: &LiveCoordinatorRuntime) -> Self {
        Self {
            pump: runtime.pump.clone(),
            rig: runtime.rig.clone(),
            rig_return_rx: runtime.rig_return_rx.clone(),
            commands: runtime.commands.clone(),
            command_slots: runtime.command_slots.clone(),
            installed_worker: runtime.installed_worker.clone(),
        }
    }
}

async fn release_inner(
    parts: ReleaseParts,
    tx: mpsc::UnboundedSender<CoordinatorInput>,
    session_op: OpId,
    force: bool,
) {
    let _ = lock(&parts.installed_worker).take();
    let mut rig = None;
    let taken_pump = lock(&parts.pump).take();
    if let Some(mut pump) = taken_pump {
        if force {
            pump.abort();
            let returned = lock(&parts.rig_return_rx).take();
            if let Some(mut rx) = returned {
                rig = tokio::time::timeout(Duration::from_secs(2), rx.recv())
                    .await
                    .ok()
                    .flatten();
            }
        } else {
            rig = pump.shutdown().await;
            if rig.is_none() {
                // The pump task died before its ack: its Drop guard
                // returns the rig through the return channel instead.
                let returned = lock(&parts.rig_return_rx).take();
                if let Some(mut rx) = returned {
                    rig = tokio::time::timeout(Duration::from_secs(2), rx.recv())
                        .await
                        .ok()
                        .flatten();
                }
            }
        }
    }
    if let Some(rig) = rig {
        if rig.capture.is_some() {
            let _ = capture_command::<bool>(&parts.commands, &parts.command_slots, |reply| {
                CaptureOperation::Active(false, reply)
            })
            .await;
        }
        let mut slot = lock(&parts.rig);
        if slot.is_some() {
            warning!("session rig returned while another rig is idle; dropping the extra rig");
        } else {
            *slot = Some(rig);
        }
    } else {
        warning!("media pump release for {session_op:?} returned no rig");
    }
    let _ = tx.send(CoordinatorInput::Desktop(
        DesktopEvent::AudioHardwareReleased { session_op },
    ));
}

impl LiveCoordinatorRuntime {
    async fn capture_command<T>(
        &self,
        build: impl FnOnce(oneshot::Sender<T>) -> CaptureOperation,
    ) -> Option<T> {
        capture_command(&self.commands, &self.command_slots, build).await
    }

    async fn inventory(&self) -> Vec<StateEndpoint> {
        let listed = match self
            .capture_command::<std::result::Result<Vec<Endpoint>, String>>(
                CaptureOperation::Inventory,
            )
            .await
        {
            Some(Ok(listed)) => listed,
            _ => {
                warning!("output inventory failed or timed out; keeping previous endpoints");
                Vec::new()
            }
        };
        listed
            .into_iter()
            .filter_map(|endpoint| {
                Some(StateEndpoint {
                    name: EndpointText::new(endpoint.name)?,
                    label: EndpointText::new(endpoint.label)?,
                })
            })
            .collect()
    }

    fn spawn_worker_build(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        voice: omamic_state::types::VoiceSettings,
        start_mic: Option<Epoch>,
    ) {
        let pump = self.pump.clone();
        let pending = self.pending_workers.clone();
        let installed = self.installed_worker.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            let core = core_voice(voice);
            let built = tokio::task::spawn_blocking(move || {
                match crate::audio::voice::Worker::try_new(core) {
                    Ok(worker) => Ok(worker),
                    Err(error) => {
                        warning!(
                            "voice worker build failed ({error}); falling back to no suppression"
                        );
                        let mut fallback = core;
                        fallback.suppression = omamic_core::protocol::Suppression::None;
                        crate::audio::voice::Worker::try_new(fallback)
                    }
                }
            })
            .await;
            match built {
                Ok(Ok(worker)) => {
                    let runtime_state = state_voice_runtime(worker.runtime());
                    if start_mic.is_some() {
                        install_worker_on(&pump, &pending, &installed, op, worker, start_mic);
                    } else {
                        lock(&pending).insert(op, worker);
                    }
                    let _ = tx.send(CoordinatorInput::Desktop(
                        DesktopEvent::VoiceRuntimeChanged(runtime_state),
                    ));
                    let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicWorkerReady {
                        op,
                    }));
                }
                _ => {
                    let _ = tx.send(CoordinatorInput::Desktop(
                        DesktopEvent::VoiceRuntimeChanged(StateVoiceRuntime::Bypassed),
                    ));
                    let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicWorkerFailed {
                        op,
                    }));
                }
            }
        });
    }
}

impl CoordinatorRuntime for LiveCoordinatorRuntime {
    fn spawn_voice_worker(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        voice: omamic_state::types::VoiceSettings,
        epoch: Epoch,
    ) {
        self.spawn_worker_build(tx, op, voice, Some(epoch));
    }

    fn playback_started(&self, _conn: ConnId, epoch: Epoch) {
        if let Some(handle) = &*lock(&self.pump) {
            handle.start_playback(epoch);
        }
    }

    fn playback_stopped(&self, _conn: ConnId) {
        if let Some(handle) = &*lock(&self.pump) {
            handle.stop_playback();
        }
    }

    fn prepare_voice_worker(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        voice: omamic_state::types::VoiceSettings,
    ) {
        self.spawn_worker_build(tx, op, voice, None);
    }

    fn retire_voice_worker(&self, op: OpId) {
        let is_installed = lock(&self.installed_worker).as_ref() == Some(&op);
        if is_installed {
            let _ = lock(&self.installed_worker).take();
            if let Some(handle) = &*lock(&self.pump) {
                handle.stop_mic();
                handle.retire_voice_worker();
            }
            return;
        }
        let pending = lock(&self.pending_workers).remove(&op);
        if let Some(worker) = pending {
            tokio::task::spawn_blocking(move || drop(worker));
        }
    }

    fn swap_voice_worker(&self, op: OpId) {
        if lock(&self.pump).is_none() {
            warning!("voice worker swap for {op:?} had no active media pump");
            return;
        }
        if let Some(worker) = lock(&self.pending_workers).remove(&op) {
            let pumped = {
                let slot = lock(&self.pump);
                match &*slot {
                    Some(handle) => handle.install_voice_worker(op, Some(Box::new(worker))),
                    None => false,
                }
            };
            if pumped {
                *lock(&self.installed_worker) = Some(op);
            } else {
                warning!("voice worker swap install for {op:?} failed");
            }
        }
    }

    fn open_route(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        route: StateRoute,
    ) {
        let pump = self.pump.clone();
        let rig_slot = self.rig.clone();
        let commands = self.commands.clone();
        let command_slots = self.command_slots.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            let core = core_route(&route);
            let opened =
                capture_command::<Option<CaptureRoute>>(&commands, &command_slots, |reply| {
                    CaptureOperation::Route(core, reply)
                })
                .await;
            let result = match opened {
                Some(capture) => {
                    if lock(&pump).is_some() {
                        if let Some(handle) = &*lock(&pump) {
                            handle.set_capture_route(capture);
                        }
                    } else {
                        let mut slot = lock(&rig_slot);
                        if let Some(rig) = &mut *slot {
                            rig.capture = capture;
                        }
                    }
                    Ok(())
                }
                None => Err(Code::Invalid),
            };
            let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::RouteOpened {
                op,
                result,
            }));
        });
    }

    fn attach_session_hardware(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        _conn: ConnId,
        session_op: OpId,
        quinn_conn: quinn::Connection,
    ) {
        let rig = lock(&self.rig).take();
        let Some(rig) = rig else {
            warning!("attach for {session_op:?} without an idle session rig");
            return;
        };
        let (rig_return_tx, rig_return_rx) = mpsc::unbounded_channel();
        *lock(&self.rig_return_rx) = Some(rig_return_rx);
        let handle = MediaPumpHandle::spawn(MediaPumpArgs {
            conn: quinn_conn,
            rig,
            rig_return: rig_return_tx,
            ui: self.ui.clone(),
            events: tx.clone(),
        });
        *lock(&self.pump) = Some(handle);
    }

    fn release_session_hardware(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        session_op: OpId,
        force: bool,
    ) {
        let parts = ReleaseParts::from_runtime(self);
        let tx = tx.clone();
        tokio::spawn(async move {
            release_inner(parts, tx, session_op, force).await;
        });
    }

    fn request_human_approval(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        code: String,
        name: DisplayName,
        replaces: Option<(String, u64)>,
    ) {
        let (abandon_tx, abandon_rx) = oneshot::channel::<()>();
        lock(&self.approvals).insert(op, abandon_tx);
        let approvals = self.approvals.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            let name_text = name.to_string();
            let request = ApprovalRequest {
                name: &name_text,
                address: std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
                code: &code,
                replaces: replaces
                    .as_ref()
                    .map(|(replaced, last_seen)| (replaced.as_str(), *last_seen)),
            };
            let abandoned = async move {
                let _ = abandon_rx.await;
            };
            let answer = crate::approval::approve(&request, abandoned).await;
            lock(&approvals).remove(&op);
            let event = if matches!(answer, Some(Answer::Allowed)) {
                DesktopEvent::HumanApproved { op }
            } else {
                DesktopEvent::HumanDeclined { op }
            };
            let _ = tx.send(CoordinatorInput::Desktop(event));
        });
    }

    fn cancel_human_approval(&self, op: OpId) {
        // Dropping the sender completes the abandoned future, which
        // withdraws the prompt; the task then reports Declined, which the
        // core ignores for the already-cancelled op.
        let _ = lock(&self.approvals).remove(&op);
    }

    fn force_reset_audio_hardware(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        session_op: OpId,
    ) {
        let parts = ReleaseParts::from_runtime(self);
        let tx = tx.clone();
        tokio::spawn(async move {
            release_inner(parts, tx, session_op, true).await;
        });
    }

    fn refresh_discovery(&self, _pairing_uri: Option<String>) {
        let next = self.discovery_tx.borrow().saturating_add(1);
        let _ = self.discovery_tx.send(next);
    }

    fn on_power_resume(&self) {
        let next = self.resume_tx.borrow().saturating_add(1);
        let _ = self.resume_tx.send(next);
        #[cfg(windows)]
        self.commands.notify_power_resume();
    }
}

/// Starts the engine that serves phones; failed asks the audio loop to
/// stop if the engine ends with an error.
pub fn start(
    claim: &Claim,
    hardware: AudioHardware,
    failed: impl FnOnce() + Send + 'static,
) -> Result<Network> {
    let path = claim.path.clone();
    let dir = claim.dir().to_path_buf();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (stop, stopped) = oneshot::channel();
    let thread = std::thread::Builder::new()
        .name("omamic-engine".into())
        .spawn(move || {
            let mut failure = FailureCallback::new(failed);
            let result = runtime.block_on(listen(dir, path, hardware, stopped));
            if result.is_ok() {
                failure.disarm();
            }
            result
        })?;
    Ok(Network {
        stop: Some(stop),
        thread: Some(thread),
    })
}

fn project_pairing_uri(
    ui: &UiState,
    fingerprint: omamic_state::types::Fingerprint,
    name: &DisplayName,
    port: u16,
    preserve_token_from: Option<&str>,
) {
    let ip = detect_lan_ipv4();
    let token = preserve_token_from
        .and_then(|uri| omamic_state::pairing_uri::parse(uri).ok())
        .and_then(|uri| uri.token());
    let uri =
        omamic_state::pairing_uri::PairingUri::new(ip, port, fingerprint, name.clone(), token)
            .map(|uri| uri.format());
    ui.set_pairing_info(uri, Some(format!("{ip}:{port}")));
}

fn peer_source(conn: &quinn::Connection) -> PeerSourceId {
    match conn.remote_address().ip() {
        std::net::IpAddr::V4(ip) => PeerSourceId(u64::from(u32::from(ip))),
        std::net::IpAddr::V6(ip) => {
            let segments = ip.segments();
            PeerSourceId(segments.iter().fold(0u64, |acc, seg| {
                acc.wrapping_mul(1_000_003) ^ u64::from(*seg)
            }))
        }
    }
}

async fn start_publisher(name: &str, id: &str, port: u16) -> Option<crate::discovery::Publisher> {
    match crate::discovery::Publisher::start(name, id, port).await {
        Ok(publisher) => Some(publisher),
        Err(error) => {
            warning!("mDNS discovery unavailable: {error}");
            None
        }
    }
}

async fn listen(
    dir: PathBuf,
    identity_path: PathBuf,
    hardware: AudioHardware,
    mut stop: oneshot::Receiver<()>,
) -> transport::Result<()> {
    crate::platform::raise_thread_priority().await;
    let identity: Identity =
        crate::identity::load_or_create(&identity_path).map_err(|error| error.to_string())?;
    let store = DesktopStore::open(dir);
    let settings = store.load_settings();
    let trust = store.load_trust()?;
    let trusted_mode = hardware.trusted_override.unwrap_or(settings.saved_trusted);
    let desktop_cert = CertDer::new(identity.certificate.clone())
        .ok_or_else(|| "invalid desktop certificate".to_string())?;
    let fingerprint = desktop_cert.fingerprint();
    let service_name = computer_name();
    let desktop_name = DisplayName::new(service_name.clone())
        .unwrap_or_else(|| DisplayName::new("omamic computer").expect("static valid display name"));
    let device_id = omamic_core::session::fingerprint(&identity.certificate).to_string();
    let server_config =
        transport::server_v3(identity.certificate.clone(), identity.private_key.clone())?;
    let mut endpoint = transport::server_endpoint_v3(server_config.clone(), identity.bind)
        .map_err(|error| format!("cannot listen on {}: {error}", identity.bind))?;
    info!(
        "version {} listening on {} (UDP)",
        env!("CARGO_PKG_VERSION"),
        identity.bind
    );
    let ui = hardware.ui.clone();
    ui.set_paired_empty(trust.is_empty());
    let initial_port = endpoint.local_addr().map_err(|e| e.to_string())?.port();
    project_pairing_uri(&ui, fingerprint, &desktop_name, initial_port, None);
    let mut publisher = start_publisher(&service_name, &device_id, initial_port).await;

    let (resume_tx, mut resume_rx) = watch::channel(0u64);
    let (discovery_tx, mut discovery_rx) = watch::channel(0u64);
    let runtime = Arc::new(LiveCoordinatorRuntime {
        rig: Arc::new(Mutex::new(Some(hardware.rig))),
        pump: Arc::new(Mutex::new(None)),
        rig_return_rx: Arc::new(Mutex::new(None)),
        pending_workers: Arc::new(Mutex::new(HashMap::new())),
        installed_worker: Arc::new(Mutex::new(None)),
        approvals: Arc::new(Mutex::new(HashMap::new())),
        commands: Arc::new(hardware.commands),
        command_slots: hardware.command_slots.clone(),
        ui: ui.clone(),
        resume_tx,
        discovery_tx,
    });
    let mut persisted = settings;
    persisted.route = hardware.route.clone();
    persisted.label = hardware.label.as_deref().and_then(EndpointText::new);
    let config = DesktopConfig {
        desktop_cert,
        trusted_mode,
        mic_available: hardware.mic_available.load(Ordering::Acquire),
        voice_runtime: StateVoiceRuntime::Off,
        platform: PlatformText::new(crate::audio::PLATFORM).unwrap_or_else(|| {
            PlatformText::new(if cfg!(windows) { "Windows" } else { "Linux" })
                .expect("static valid platform text")
        }),
        name: EndpointText::new(service_name.clone()).unwrap_or_else(|| {
            EndpointText::new("omamic computer").expect("static valid endpoint text")
        }),
        endpoints: EndpointList::new(Vec::new()).expect("empty endpoint list is valid"),
        suppression_algorithms: SuppressionList::new(
            crate::audio::voice::available_suppression()
                .into_iter()
                .filter_map(state_suppression)
                .collect(),
        )
        .expect("bounded algorithm list is valid"),
        persisted,
    };
    let store_for_persistence = store.clone();
    let (coordinator_handle, coordinator_task) = crate::coordinator::spawn(
        config,
        trust,
        ui.clone(),
        move |tx| PersistenceHandle::spawn(store_for_persistence.clone(), tx),
        runtime.clone(),
    );
    let devices_task = tokio::spawn({
        let handle = coordinator_handle.clone();
        async move {
            if let Err(error) = crate::devices::serve(handle).await {
                crate::log::error!("omamic devices/forget unavailable: {error}");
            }
        }
    });
    #[cfg(target_os = "linux")]
    let logind_task = crate::power::spawn_logind_watcher(ui.clone());
    #[cfg(target_os = "linux")]
    tokio::spawn(crate::notification::welcome());
    let outputs_task = tokio::spawn({
        let mut outputs = hardware.outputs;
        let watcher_runtime = runtime.clone();
        let handle = coordinator_handle.clone();
        async move {
            loop {
                if outputs.changed().await.is_err() {
                    break;
                }
                let endpoints = watcher_runtime.inventory().await;
                let mut endpoints = endpoints;
                endpoints.truncate(omamic_state::types::MAX_ENDPOINTS);
                let list = EndpointList::new(endpoints).expect("bounded inventory is valid");
                handle.on_outputs_changed(list, None);
            }
        }
    });
    let mic_task = tokio::spawn({
        let mic_available = hardware.mic_available.clone();
        let handle = coordinator_handle.clone();
        async move {
            let mut last = mic_available.load(Ordering::Acquire);
            let mut ticker = tokio::time::interval(Duration::from_millis(250));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                let now = mic_available.load(Ordering::Acquire);
                if now != last {
                    last = now;
                    handle.on_mic_availability_changed(now);
                }
            }
        }
    });

    let result: transport::Result<()> = loop {
        tokio::select! {
            biased;
            _ = &mut stop => break Ok(()),
            changed = resume_rx.changed() => {
                if changed.is_err() {
                    break Err("power-resume watcher closed".into());
                }
                // Rebind on a fresh endpoint, then retire the old one.
                match transport::server_endpoint_v3(server_config.clone(), identity.bind) {
                    Ok(fresh) => {
                        let old = std::mem::replace(&mut endpoint, fresh);
                        old.close(close::ENDED, b"rebind");
                        let _ =
                            tokio::time::timeout(Duration::from_secs(2), old.wait_idle()).await;
                        let port = endpoint
                            .local_addr()
                            .map_err(|e| e.to_string())
                            .unwrap_or(identity.bind)
                            .port();
                        let preserved = ui.pairing_uri();
                        project_pairing_uri(
                            &ui,
                            fingerprint,
                            &desktop_name,
                            port,
                            preserved.as_deref(),
                        );
                        publisher = start_publisher(&service_name, &device_id, port).await;
                    }
                    Err(error) => {
                        warning!("power-resume rebind failed: {error}");
                    }
                }
            }
            changed = discovery_rx.changed() => {
                if changed.is_err() {
                    break Err("discovery watcher closed".into());
                }
                let port = endpoint
                    .local_addr()
                    .map_err(|e| e.to_string())
                    .unwrap_or(identity.bind)
                    .port();
                publisher = start_publisher(&service_name, &device_id, port).await;
            }
            incoming = endpoint.accept() => {
                let Some(connecting) = incoming else {
                    break Err("QUIC endpoint closed".into());
                };
                let handle = coordinator_handle.clone();
                tokio::spawn(async move {
                    if let Ok(conn) = connecting.await {
                        let source = peer_source(&conn);
                        handle.accept_connection(conn, source);
                    }
                });
            }
        }
    };

    coordinator_handle.shutdown();
    let mut coordinator_task = coordinator_task;
    if tokio::time::timeout(Duration::from_secs(5), &mut coordinator_task)
        .await
        .is_err()
    {
        coordinator_task.abort();
    }
    devices_task.abort();
    #[cfg(target_os = "linux")]
    logind_task.abort();
    outputs_task.abort();
    mic_task.abort();
    endpoint.close(close::ENDED, b"shutdown");
    let _ = tokio::time::timeout(Duration::from_secs(5), endpoint.wait_idle()).await;
    drop(publisher);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use omamic_core::media::codec::Encoder;
    use omamic_core::pcm::{self, PcmConsumer};
    use omamic_core::protocol::{Config as CoreConfig, Stream as CoreStream};
    use omamic_core::transport::{MediaSender, client_endpoint_v3, client_v3};
    use omamic_core::wake::Wake;
    use omamic_state::sas;
    use omamic_state::types::{DeviceId, DisplayName, Epoch, Stream};
    use omamic_state::wire::{
        ClientMessage, ClientRecord, PairFinalOutcome, ServerRecord, ServerReply,
    };
    use std::net::SocketAddr;
    use std::sync::atomic::AtomicBool as TestAtomicBool;

    fn answer_command((operation, _permit): CaptureCommand) {
        match operation {
            CaptureOperation::Active(_, reply) => {
                let _ = reply.send(true);
            }
            CaptureOperation::Inventory(reply) => {
                let _ = reply.send(Ok(vec![Endpoint {
                    name: "out".into(),
                    label: "Out".into(),
                }]));
            }
            CaptureOperation::Route(_, reply) => {
                let _ = reply.send(None);
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn fake_commands() -> crate::audio::CommandSender {
        ::pipewire::init();
        let (sender, receiver) = ::pipewire::channel::channel::<CaptureCommand>();
        std::thread::Builder::new()
            .name("test-fake-capture".into())
            .spawn(move || {
                let mainloop =
                    ::pipewire::main_loop::MainLoopRc::new(None).expect("fake backend mainloop");
                let _attached = receiver.attach(mainloop.loop_(), answer_command);
                mainloop.run();
            })
            .expect("fake backend thread");
        crate::audio::CommandSender::PipeWire(sender)
    }

    #[cfg(windows)]
    fn fake_commands() -> crate::audio::CommandSender {
        let (sender, receiver) = crate::audio::wasapi::CommandSender::channel();
        std::thread::Builder::new()
            .name("test-fake-capture".into())
            .spawn(move || {
                while let Ok(work) = receiver.recv() {
                    if let crate::audio::wasapi::DeviceWork::Command(command) = work {
                        answer_command(command);
                    }
                }
            })
            .expect("fake backend thread");
        sender
    }

    fn scratch(name: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "omamic-server-{name}-{}-{stamp}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn generated_identity() -> (Vec<u8>, Vec<u8>) {
        let generated =
            rcgen::generate_simple_self_signed(vec!["omamic.local".into()]).expect("identity");
        (
            generated.cert.der().to_vec(),
            generated.signing_key.serialize_der(),
        )
    }

    struct StartedServer {
        network: Network,
        dir: PathBuf,
        ui: Arc<UiState>,
        desktop_cert: Vec<u8>,
        reset: Arc<TestAtomicBool>,
        demand_tx: rtrb::Producer<Demand>,
        wake: Wake,
        mic_consumer: PcmConsumer,
        _lock: fs::File,
        _outputs_tx: watch::Sender<()>,
    }

    fn start_test_server(name: &str) -> StartedServer {
        let dir = scratch(name);
        let (desktop_cert, desktop_key) = generated_identity();
        let identity = Identity {
            registry_version: 1,
            certificate: desktop_cert.clone(),
            private_key: desktop_key,
            bind: "127.0.0.1:0".parse().expect("bind"),
            trust: omamic_core::session::Trust::default(),
        };
        crate::identity::save(&dir.join("identity.json"), &identity).expect("seed identity");
        let claim = Claim {
            _lock: crate::identity::agent_lock(&dir)
                .expect("claim lock")
                .expect("claim lock free"),
            path: dir.join("identity.json"),
        };
        let (mic_producer, mic_consumer) = pcm::channel();
        let (demand_tx, demand_rx) = rtrb::RingBuffer::new(64);
        let reset = Arc::new(TestAtomicBool::new(false));
        let wake = Wake::try_new().expect("wake");
        let rig_wake = wake.clone();
        let (outputs_tx, outputs_rx) = watch::channel(());
        let ui = UiState::new(true);
        let hardware = AudioHardware {
            rig: SessionAudioRig {
                mic: mic_producer,
                demand: demand_rx,
                wake: rig_wake,
                reset: reset.clone(),
                capture: None,
            },
            mic_available: Arc::new(AtomicBool::new(true)),
            route: StateRoute::Mirror { name: None },
            label: None,
            outputs: outputs_rx,
            commands: fake_commands(),
            command_slots: Arc::new(tokio::sync::Semaphore::new(1)),
            trusted_override: Some(true),
            ui: ui.clone(),
        };
        let network = crate::server::start(&claim, hardware, || {}).expect("server start");
        StartedServer {
            network,
            dir,
            ui,
            desktop_cert,
            reset,
            demand_tx,
            wake,
            mic_consumer,
            _lock: claim._lock,
            _outputs_tx: outputs_tx,
        }
    }

    async fn server_addr(server: &StartedServer) -> SocketAddr {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(endpoint) = server.ui.pairing_endpoint()
                && let Ok(addr) = endpoint.parse::<SocketAddr>()
            {
                return SocketAddr::new(
                    std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                    addr.port(),
                );
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "server endpoint was never projected to UiState"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    struct TestPhone {
        conn: quinn::Connection,
        control: omamic_core::transport::Control,
        next_id: u32,
        _endpoint: quinn::Endpoint,
    }

    impl TestPhone {
        async fn connect(
            addr: SocketAddr,
            desktop_cert: &[u8],
            cert: Vec<u8>,
            key: Vec<u8>,
        ) -> Self {
            let mut endpoint =
                client_endpoint_v3("127.0.0.1:0".parse().expect("addr")).expect("client endpoint");
            endpoint.set_default_client_config(
                client_v3(desktop_cert.to_vec(), cert, key).expect("client config"),
            );
            let conn = tokio::time::timeout(
                Duration::from_secs(5),
                endpoint.connect(addr, "omamic.local").expect("connecting"),
            )
            .await
            .expect("connect in time")
            .expect("connect");
            let streams = tokio::time::timeout(Duration::from_secs(5), conn.open_bi())
                .await
                .expect("open bi in time")
                .expect("open_bi");
            Self {
                conn,
                control: omamic_core::transport::Control::new(streams),
                next_id: 1,
                _endpoint: endpoint,
            }
        }

        async fn send_msg(&mut self, message: ClientMessage) -> u32 {
            let id = self.next_id;
            self.next_id += 1;
            let record = ClientRecord::new(
                omamic_state::types::ReqId::new(id).expect("req id"),
                message,
            );
            let framed = omamic_state::wire::encode_client(&record).expect("encode client");
            self.control
                .write_frame(&framed[4..])
                .await
                .expect("write frame");
            id
        }

        async fn recv(&mut self, within: Duration) -> Option<ServerRecord> {
            let payload = tokio::time::timeout(within, self.control.read_frame())
                .await
                .ok()?
                .ok()?;
            let mut framed = Vec::with_capacity(payload.len() + 4);
            framed.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            framed.extend_from_slice(&payload);
            omamic_state::wire::decode_server(&framed).ok()
        }

        async fn await_reply(&mut self, id: u32) -> ServerRecord {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                assert!(!remaining.is_zero(), "reply {id} in time");
                let record = self.recv(remaining).await.expect("server record");
                match record {
                    ServerRecord::Reply { id: rid, .. } if rid.get().get() == id => return record,
                    _ => continue,
                }
            }
        }

        async fn call(&mut self, message: ClientMessage) -> ServerRecord {
            let id = self.send_msg(message).await;
            self.await_reply(id).await
        }

        fn close_code(&self) -> Option<u32> {
            match self.conn.close_reason() {
                Some(quinn::ConnectionError::ApplicationClosed(closed)) => {
                    u32::try_from(closed.error_code.into_inner()).ok()
                }
                _ => None,
            }
        }

        async fn pair(&mut self, device: [u8; 16], name: &str) {
            let id = DeviceId(device);
            let nonce = [9u8; 32];
            let record = self
                .call(ClientMessage::PairRequest {
                    id,
                    name: DisplayName::new(name).expect("phone name"),
                    commitment: sas::commitment(&nonce),
                    token: None,
                })
                .await;
            match &record {
                ServerRecord::Reply {
                    message: ServerReply::PairNonce { .. },
                    ..
                } => {}
                other => panic!("expected PairNonce, got {other:?}"),
            }
            let reveal_id = self.send_msg(ClientMessage::PairReveal { nonce }).await;
            let awaiting = self.await_reply(reveal_id).await;
            match &awaiting {
                ServerRecord::Reply {
                    message: ServerReply::PairAwaitingConfirm { .. },
                    ..
                } => {}
                other => panic!("expected PairAwaitingConfirm, got {other:?}"),
            }
            let committed = self
                .call(ClientMessage::PairConfirm { id, accepted: true })
                .await;
            match &committed {
                ServerRecord::Reply {
                    message:
                        ServerReply::PairFinal {
                            outcome: PairFinalOutcome::Committed,
                            ..
                        },
                    ..
                } => {}
                other => panic!("expected PairFinal Committed, got {other:?}"),
            }
        }

        async fn acquire(&mut self) -> omamic_state::wire::Ownership {
            let record = self
                .call(ClientMessage::Acquire {
                    expected_generation: None,
                })
                .await;
            match record {
                ServerRecord::Reply {
                    message: ServerReply::Ownership(ownership),
                    ..
                } => ownership,
                other => panic!("expected Ownership, got {other:?}"),
            }
        }

        async fn start_mic(&mut self) {
            let record = self
                .call(ClientMessage::Start {
                    stream: Stream::Mic,
                    epoch: Epoch::new(1).expect("epoch"),
                })
                .await;
            match &record {
                ServerRecord::Reply {
                    message: ServerReply::Status { running, .. },
                    ..
                } => assert!(running.mic.is_some(), "mic running: {record:?}"),
                other => panic!("expected Status for mic start, got {other:?}"),
            }
        }
    }

    async fn drive_mic_until_nonzero(
        server: &mut StartedServer,
        phone: &mut TestPhone,
        encoder: &mut Encoder,
        target_total: usize,
        nonzero_total: &mut usize,
    ) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut packet = vec![0u8; 2048];
        let mut render_buf = vec![0u8; 960 * 4];
        let mut sender = MediaSender::default();
        while *nonzero_total < target_total {
            assert!(
                tokio::time::Instant::now() < deadline,
                "mic PCM never arrived (nonzero={nonzero_total})"
            );
            let frame = [0.5f32; omamic_core::protocol::FRAME];
            let limit = phone.conn.max_datagram_size().unwrap_or(2048);
            let size = encoder
                .encode(&frame, &mut packet, limit)
                .expect("encode mic frame");
            sender
                .send(&phone.conn, &packet[..size])
                .await
                .expect("send mic datagram");
            let _ = server.demand_tx.push(Demand {
                frames: 960,
                at: Instant::now(),
                reset: false,
            });
            server.wake.signal();
            let rendered = server.mic_consumer.render(&mut render_buf);
            for chunk in render_buf[..rendered * 4].as_chunks::<4>().0 {
                if chunk.iter().any(|byte| *byte != 0) {
                    *nonzero_total += 1;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn server_start_v3_pair_acquire_stream_and_graceful_shutdown() {
        let mut server = start_test_server("pair-stream");
        let addr = server_addr(&server).await;
        let (phone_cert, phone_key) = generated_identity();
        let mut phone = TestPhone::connect(
            addr,
            &server.desktop_cert.clone(),
            phone_cert.clone(),
            phone_key,
        )
        .await;
        phone.pair([7u8; 16], "Test Phone").await;
        // Trust reached disk through DesktopStore (public surface).
        let stored = DesktopStore::open(server.dir.clone())
            .load_trust()
            .expect("trust loads after pairing");
        assert!(
            stored.contains(&CertDer::new(phone_cert.clone()).expect("phone cert")),
            "paired phone cert must persist in trust.json"
        );
        let ownership = phone.acquire().await;
        assert!(
            ownership.owned_by_self(),
            "phone owns the lease: {ownership:?}"
        );
        phone.start_mic().await;
        let mut encoder = Encoder::try_new(CoreConfig {
            stream: CoreStream::Mic,
            epoch: std::num::NonZeroU32::new(1).expect("epoch one"),
        })
        .expect("mic encoder");
        let mut nonzero_total = 0usize;
        drive_mic_until_nonzero(
            &mut server,
            &mut phone,
            &mut encoder,
            200,
            &mut nonzero_total,
        )
        .await;

        let network = server.network;
        tokio::time::timeout(
            Duration::from_secs(10),
            tokio::task::spawn_blocking(move || network.finish().map_err(|e| e.to_string())),
        )
        .await
        .expect("graceful shutdown within 10s")
        .expect("finish task")
        .expect("network finish");
        assert!(
            server.reset.load(Ordering::Acquire),
            "shutdown must set the rig reset flag"
        );
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if phone.close_code().is_some() {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "phone connection must close on shutdown"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let _ = std::fs::remove_dir_all(&server.dir);
    }

    #[tokio::test]
    async fn server_start_v3_two_phones_concurrent_control_and_takeover() {
        let mut server = start_test_server("takeover");
        let addr = server_addr(&server).await;
        let (cert_a, key_a) = generated_identity();
        let mut phone_a =
            TestPhone::connect(addr, &server.desktop_cert.clone(), cert_a, key_a).await;
        phone_a.pair([1u8; 16], "Phone A").await;
        let ownership_a = phone_a.acquire().await;
        assert!(ownership_a.owned_by_self());
        phone_a.start_mic().await;
        let mut encoder_a = Encoder::try_new(CoreConfig {
            stream: CoreStream::Mic,
            epoch: std::num::NonZeroU32::new(1).expect("epoch one"),
        })
        .expect("mic encoder A");
        let mut nonzero_total = 0usize;
        drive_mic_until_nonzero(
            &mut server,
            &mut phone_a,
            &mut encoder_a,
            200,
            &mut nonzero_total,
        )
        .await;

        let (cert_b, key_b) = generated_identity();
        let mut phone_b =
            TestPhone::connect(addr, &server.desktop_cert.clone(), cert_b, key_b).await;
        phone_b.pair([2u8; 16], "Phone B").await;
        // Concurrent control plane answers while A streams.
        let record = phone_b.call(ClientMessage::GetState {}).await;
        match &record {
            ServerRecord::Reply {
                message: ServerReply::Status { .. },
                ..
            } => {}
            other => panic!("expected Status, got {other:?}"),
        }
        let record = phone_b.call(ClientMessage::Capabilities {}).await;
        match &record {
            ServerRecord::Reply {
                message: ServerReply::Capabilities { desktop: Some(_) },
                ..
            } => {}
            other => panic!("expected Capabilities with routes, got {other:?}"),
        }
        let record = phone_b.call(ClientMessage::GetOwnership {}).await;
        let generation = match &record {
            ServerRecord::Reply {
                message: ServerReply::Ownership(ownership),
                ..
            } => ownership.generation,
            other => panic!("expected Ownership, got {other:?}"),
        };
        let record = phone_b
            .call(ClientMessage::Acquire {
                expected_generation: Some(generation),
            })
            .await;
        match &record {
            ServerRecord::Reply {
                message: ServerReply::Ownership(ownership),
                ..
            } => assert!(ownership.owned_by_self(), "B took over: {record:?}"),
            other => panic!("expected Ownership for B, got {other:?}"),
        }
        // A is deposed with Moved.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if phone_a.close_code() == Some(0x20) {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "A must close with Moved, actual {:?}",
                phone_a.close_code()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        phone_b.start_mic().await;
        let mut encoder_b = Encoder::try_new(CoreConfig {
            stream: CoreStream::Mic,
            epoch: std::num::NonZeroU32::new(1).expect("epoch one"),
        })
        .expect("mic encoder B");
        let before = nonzero_total;
        drive_mic_until_nonzero(
            &mut server,
            &mut phone_b,
            &mut encoder_b,
            before + 200,
            &mut nonzero_total,
        )
        .await;

        let network = server.network;
        tokio::time::timeout(
            Duration::from_secs(10),
            tokio::task::spawn_blocking(move || network.finish().map_err(|e| e.to_string())),
        )
        .await
        .expect("graceful shutdown within 10s")
        .expect("finish task")
        .expect("network finish");
        let _ = std::fs::remove_dir_all(&server.dir);
    }
}
