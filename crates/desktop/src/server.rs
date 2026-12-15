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
    dir: PathBuf,
}

impl Claim {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn store(&self) -> DesktopStore {
        DesktopStore::open(self.dir.clone())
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
        dir: directory,
    })
}

/// Saved startup settings through DesktopStore (v3 with v2 migration and
/// corrupt-file quarantine), so backends never import the legacy
/// settings module.
pub fn load_startup_settings(claim: &Claim) -> LoadedSettings {
    let store = DesktopStore::open(claim.dir().to_path_buf());
    let settings = store.load_settings();
    let paired_empty = store.load_trust().map(|t| t.is_empty()).unwrap_or(false);
    LoadedSettings {
        settings,
        paired_empty,
    }
}

/// The saved label names only the saved route.
pub fn saved_label(
    saved: &omamic_state::types::PersistedSettings,
    route: &StateRoute,
) -> Option<String> {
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
    playback_active: Arc<AtomicBool>,
    resolved_watch: Arc<Mutex<Option<Resolved>>>,
    fatal_tx: watch::Sender<u64>,
    approvals: Arc<Mutex<HashMap<OpId, oneshot::Sender<()>>>>,
    commands: Arc<crate::audio::CommandSender>,
    command_slots: Arc<tokio::sync::Semaphore>,
    ui: Arc<UiState>,
    resume_tx: watch::Sender<u64>,
    discovery_tx: watch::Sender<u64>,
    active_release: Arc<Mutex<Option<ActiveRelease>>>,
}

struct ActiveRelease {
    session_op: OpId,
    force_tx: watch::Sender<bool>,
}

fn retire_worker_blocking(worker: crate::audio::voice::Worker) {
    tokio::task::spawn_blocking(move || drop(worker));
}

fn install_worker_on(
    pump: &Mutex<Option<MediaPumpHandle>>,
    pending: &Mutex<HashMap<OpId, crate::audio::voice::Worker>>,
    installed: &Mutex<Option<OpId>>,
    op: OpId,
    worker: crate::audio::voice::Worker,
) {
    if lock(pump).is_some() {
        let pumped = {
            let slot = lock(pump);
            match &*slot {
                Some(handle) => {
                    let pumped = handle.install_voice_worker(op, Some(Box::new(worker)));
                    if pumped {
                        *lock(installed) = Some(op);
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
    if let Some(old) = lock(pending).insert(op, worker) {
        retire_worker_blocking(old);
    }
}

async fn capture_command<T>(
    commands: &crate::audio::CommandSender,
    slots: &Arc<tokio::sync::Semaphore>,
    build: impl FnOnce(oneshot::Sender<T>) -> CaptureOperation,
) -> Option<T> {
    // Bounded end-to-end (permit + reply): a wedged backend must never
    // hang route opens, inventory, or session release indefinitely.
    let work = async {
        let permit = slots.clone().acquire_owned().await.ok()?;
        let (reply_tx, reply_rx) = oneshot::channel();
        commands.send((build(reply_tx), permit)).ok()?;
        reply_rx.await.ok()
    };
    tokio::time::timeout(Duration::from_secs(3), work)
        .await
        .ok()
        .flatten()
}

struct ReleaseParts {
    pump: Arc<Mutex<Option<MediaPumpHandle>>>,
    rig: Arc<Mutex<Option<SessionAudioRig>>>,
    rig_return_rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<SessionAudioRig>>>>,
    commands: Arc<crate::audio::CommandSender>,
    command_slots: Arc<tokio::sync::Semaphore>,
    installed_worker: Arc<Mutex<Option<OpId>>>,
    playback_active: Arc<AtomicBool>,
    fatal_tx: watch::Sender<u64>,
    active_release: Arc<Mutex<Option<ActiveRelease>>>,
}

impl ReleaseParts {
    fn trip_fatal(&self) {
        let next = self.fatal_tx.borrow().saturating_add(1);
        let _ = self.fatal_tx.send(next);
    }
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
            playback_active: runtime.playback_active.clone(),
            fatal_tx: runtime.fatal_tx.clone(),
            active_release: runtime.active_release.clone(),
        }
    }
}

async fn release_inner(
    parts: ReleaseParts,
    tx: mpsc::UnboundedSender<CoordinatorInput>,
    session_op: OpId,
    mut force_rx: watch::Receiver<bool>,
) {
    let _ = lock(&parts.installed_worker).take();
    parts.playback_active.store(false, Ordering::Release);
    let _ = capture_command::<bool>(&parts.commands, &parts.command_slots, |reply| {
        CaptureOperation::Active(false, reply)
    })
    .await;
    let mut rig = None;
    let taken_pump = lock(&parts.pump).take();
    let had_pump = taken_pump.is_some();
    if let Some(mut pump) = taken_pump {
        if *force_rx.borrow() {
            pump.abort();
            let returned = lock(&parts.rig_return_rx).take();
            if let Some(mut rx) = returned {
                rig = tokio::time::timeout(Duration::from_secs(2), rx.recv())
                    .await
                    .ok()
                    .flatten();
            }
        } else {
            let abort = pump.abort_handle();
            let forced_now = {
                let shutdown = tokio::time::timeout(Duration::from_secs(2), pump.shutdown());
                tokio::pin!(shutdown);
                let forced = async {
                    loop {
                        if *force_rx.borrow() {
                            return true;
                        }
                        if force_rx.changed().await.is_err() {
                            std::future::pending::<()>().await;
                        }
                    }
                };
                tokio::pin!(forced);
                tokio::select! {
                    biased;
                    result = &mut shutdown => {
                        rig = result.ok().flatten();
                        false
                    }
                    is_forced = &mut forced => {
                        if is_forced && let Some(abort) = &abort {
                            abort.abort();
                        }
                        is_forced
                    }
                }
            };
            // A force reset mid-shutdown aborts the pump task immediately; the
            // aborted task's Drop guard returns the rig through the return slot.
            if forced_now || rig.is_none() {
                // Shutdown timed out, was forced, or the pump task died before
                // its ack: its Drop guard (or the ack-failure forward)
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
        // The rig is back in its idle slot BEFORE the release event:
        // DesktopCore may grant the next session only after this, and
        // that grant must find the rig waiting.
        let mut slot = lock(&parts.rig);
        if slot.is_some() {
            warning!("session rig returned while another rig is idle; dropping the extra rig");
        } else {
            *slot = Some(rig);
        }
        drop(slot);
    } else if had_pump {
        let mut active = lock(&parts.active_release);
        if active
            .as_ref()
            .is_some_and(|release| release.session_op == session_op)
        {
            *active = None;
        }
        // Rig lost: never tell the core the hardware is released (the
        // next grant would run pump-less). Trip the fatal path so the
        // backend restarts the engine cleanly instead.
        warning!("media pump release for {session_op:?} lost the session rig; restarting engine");
        parts.trip_fatal();
        return;
    }
    {
        let mut active = lock(&parts.active_release);
        if active
            .as_ref()
            .is_some_and(|release| release.session_op == session_op)
        {
            *active = None;
        }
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

    async fn inventory(&self) -> Option<Vec<StateEndpoint>> {
        let listed = match self
            .capture_command::<std::result::Result<Vec<Endpoint>, String>>(
                CaptureOperation::Inventory,
            )
            .await
        {
            Some(Ok(listed)) => listed,
            other => {
                warning!("output inventory failed ({other:?}); keeping previous endpoints");
                return None;
            }
        };
        Some(
            listed
                .into_iter()
                .filter_map(|endpoint| {
                    Some(StateEndpoint {
                        name: EndpointText::new(endpoint.name)?,
                        label: EndpointText::new(endpoint.label)?,
                    })
                })
                .collect(),
        )
    }

    fn resolved_watch(&self) -> Option<Resolved> {
        lock(&self.resolved_watch).clone()
    }

    fn spawn_worker_build(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        voice: omamic_state::types::VoiceSettings,
        install: bool,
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
                    if install {
                        install_worker_on(&pump, &pending, &installed, op, worker);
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
        _epoch: Epoch,
    ) {
        // Install only: DesktopCore starts the mic stream itself via
        // StartMicStream once this worker reports MicWorkerReady.
        self.spawn_worker_build(tx, op, voice, true);
    }

    fn start_mic_stream(&self, epoch: Epoch) {
        if let Some(handle) = &*lock(&self.pump) {
            handle.start_mic(epoch);
        }
    }

    fn stop_mic_stream(&self) {
        if let Some(handle) = &*lock(&self.pump) {
            handle.stop_mic();
        }
    }

    fn start_playback_stream(&self, epoch: Epoch) {
        self.playback_active.store(true, Ordering::Release);
        if let Some(handle) = &*lock(&self.pump) {
            handle.start_playback(epoch);
        }
        let commands = self.commands.clone();
        let command_slots = self.command_slots.clone();
        tokio::spawn(async move {
            let _ = capture_command::<bool>(&commands, &command_slots, |reply| {
                CaptureOperation::Active(true, reply)
            })
            .await;
        });
    }

    fn stop_playback_stream(&self) {
        self.playback_active.store(false, Ordering::Release);
        if let Some(handle) = &*lock(&self.pump) {
            handle.stop_playback();
        }
        let commands = self.commands.clone();
        let command_slots = self.command_slots.clone();
        tokio::spawn(async move {
            let _ = capture_command::<bool>(&commands, &command_slots, |reply| {
                CaptureOperation::Active(false, reply)
            })
            .await;
        });
    }

    fn prepare_voice_worker(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        voice: omamic_state::types::VoiceSettings,
    ) {
        self.spawn_worker_build(tx, op, voice, false);
    }

    fn retire_voice_worker(&self, op: OpId) {
        // Never stop the mic stream here: DesktopCore owns stream
        // start/stop (StopMicStream arrives separately). Retiring is
        // op-aware so a stale retire cannot touch a newer worker.
        let is_installed = lock(&self.installed_worker).as_ref() == Some(&op);
        if is_installed {
            let _ = lock(&self.installed_worker).take();
            if let Some(handle) = &*lock(&self.pump) {
                handle.retire_voice_worker(op);
            }
            return;
        }
        if let Some(worker) = lock(&self.pending_workers).remove(&op) {
            retire_worker_blocking(worker);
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
        let resolved_slot = self.resolved_watch.clone();
        let playback_active = self.playback_active.clone();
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
            let result = match opened.flatten() {
                Some(capture) => {
                    // Publish the new route's resolved watch first so
                    // the outputs watcher tracks it immediately.
                    *lock(&resolved_slot) = Some(capture.resolved.clone());
                    // One pump-lock acquisition decides the install
                    // target (rig checked while holding it): no
                    // check-then-lock race against release/attach.
                    let installed = {
                        let slot = lock(&pump);
                        match &*slot {
                            Some(handle) => handle.set_capture_route(Some(capture)),
                            None => {
                                let mut rig = lock(&rig_slot);
                                match &mut *rig {
                                    Some(rig) => {
                                        rig.capture = Some(capture);
                                        true
                                    }
                                    None => false,
                                }
                            }
                        }
                    };
                    if installed && playback_active.load(Ordering::Acquire) {
                        // Mid-playback route change: activate the new
                        // capture so audio keeps flowing immediately.
                        let _ = capture_command::<bool>(&commands, &command_slots, |reply| {
                            CaptureOperation::Active(true, reply)
                        })
                        .await;
                    }
                    if installed {
                        Ok(())
                    } else {
                        Err(Code::Invalid)
                    }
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
            crate::log::error!(
                "attach for {session_op:?} without an idle session rig; restarting engine"
            );
            let next = self.fatal_tx.borrow().saturating_add(1);
            let _ = self.fatal_tx.send(next);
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
        let force_rx = {
            let mut active = lock(&self.active_release);
            if let Some(current) = active.as_ref()
                && current.session_op == session_op
            {
                if force {
                    let _ = current.force_tx.send(true);
                }
                return;
            }
            let (force_tx, force_rx) = watch::channel(force);
            *active = Some(ActiveRelease {
                session_op,
                force_tx,
            });
            force_rx
        };
        let parts = ReleaseParts::from_runtime(self);
        let tx = tx.clone();
        tokio::spawn(async move {
            release_inner(parts, tx, session_op, force_rx).await;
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
        self.request_human_approval_from(
            tx,
            op,
            code,
            name,
            replaces,
            std::net::SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 0),
        );
    }

    fn request_human_approval_from(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        code: String,
        name: DisplayName,
        replaces: Option<(String, u64)>,
        remote_addr: std::net::SocketAddr,
    ) {
        let (abandon_tx, abandon_rx) = oneshot::channel::<()>();
        lock(&self.approvals).insert(op, abandon_tx);
        let approvals = self.approvals.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            let name_text = name.to_string();
            let request = ApprovalRequest {
                name: &name_text,
                address: remote_addr.ip(),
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
        self.release_session_hardware(tx, session_op, true);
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
    let store = claim.store();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (stop, stopped) = oneshot::channel();
    let thread = std::thread::Builder::new()
        .name("omamic-engine".into())
        .spawn(move || {
            let mut failure = FailureCallback::new(failed);
            let result = runtime.block_on(listen(store, hardware, stopped));
            runtime.shutdown_timeout(Duration::from_secs(5));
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
    let endpoint = format!("{ip}:{port}");
    match token {
        Some(token) => {
            let uri = omamic_state::pairing_uri::PairingUri::new(
                ip,
                port,
                fingerprint,
                name.clone(),
                Some(token),
            )
            .map(|uri| uri.format());
            ui.set_pairing_info(uri, Some(endpoint));
        }
        // Never project a tokenless URI: a displayed QR without the
        // bound token would be dead on arrival.
        None => ui.set_pairing_info(None, Some(endpoint)),
    }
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

async fn inventory_list(runtime: &LiveCoordinatorRuntime) -> Option<EndpointList> {
    let mut endpoints = runtime.inventory().await?;
    endpoints.truncate(omamic_state::types::MAX_ENDPOINTS);
    EndpointList::new(endpoints)
}

fn current_resolved(watch: &Option<Resolved>) -> Option<EndpointText> {
    watch
        .as_ref()
        .and_then(|watch| (*watch.borrow()).clone())
        .and_then(EndpointText::new)
}

async fn resolved_changed(
    watch: &mut Option<Resolved>,
) -> std::result::Result<(), tokio::sync::watch::error::RecvError> {
    match watch {
        Some(watch) => watch.changed().await,
        None => std::future::pending().await,
    }
}

async fn listen(
    store: DesktopStore,
    hardware: AudioHardware,
    mut stop: oneshot::Receiver<()>,
) -> transport::Result<()> {
    crate::platform::raise_thread_priority().await;
    let identity: Identity = store
        .load_or_create_identity()
        .map_err(|error| error.to_string())?;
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
    let (fatal_tx, mut fatal_rx) = watch::channel(0u64);
    let initial_resolved = hardware
        .rig
        .capture
        .as_ref()
        .map(|capture| capture.resolved.clone());
    let runtime = Arc::new(LiveCoordinatorRuntime {
        rig: Arc::new(Mutex::new(Some(hardware.rig))),
        pump: Arc::new(Mutex::new(None)),
        rig_return_rx: Arc::new(Mutex::new(None)),
        pending_workers: Arc::new(Mutex::new(HashMap::new())),
        installed_worker: Arc::new(Mutex::new(None)),
        playback_active: Arc::new(AtomicBool::new(false)),
        resolved_watch: Arc::new(Mutex::new(initial_resolved)),
        fatal_tx,
        approvals: Arc::new(Mutex::new(HashMap::new())),
        commands: Arc::new(hardware.commands),
        command_slots: hardware.command_slots.clone(),
        ui: ui.clone(),
        resume_tx,
        discovery_tx,
        active_release: Arc::new(Mutex::new(None)),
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
        // The resolved-output watch lives on the rig capture route;
        // cloning its receiver here lets this task publish the output
        // a Mirror route currently follows, not only the inventory.
        let mut resolved_watch = watcher_runtime.resolved_watch();
        let handle = coordinator_handle.clone();
        async move {
            // Outputs may have been enumerated before this receiver was
            // created (the graph watch only fires on later changes), so
            // publish one inventory up front, then follow changes. The
            // resolved output rides along on every publish.
            let mut endpoints =
                EndpointList::new(Vec::new()).expect("empty endpoint list is valid");
            let mut first = true;
            loop {
                if first {
                    first = false;
                    if let Some(listed) = inventory_list(&watcher_runtime).await {
                        endpoints = listed;
                        handle.on_outputs_changed(
                            endpoints.clone(),
                            current_resolved(&resolved_watch),
                        );
                    }
                    continue;
                }
                tokio::select! {
                    changed = outputs.changed() => {
                        if changed.is_err() {
                            break;
                        }
                        resolved_watch = watcher_runtime.resolved_watch();
                        if let Some(listed) = inventory_list(&watcher_runtime).await {
                            endpoints = listed;
                            handle.on_outputs_changed(
                                endpoints.clone(),
                                current_resolved(&resolved_watch),
                            );
                        }
                    }
                    changed = resolved_changed(&mut resolved_watch) => {
                        if changed.is_err() {
                            // The watched route was replaced: follow the
                            // runtime's current resolved watch.
                            resolved_watch = watcher_runtime.resolved_watch();
                            continue;
                        }
                        handle.on_outputs_changed(
                            endpoints.clone(),
                            current_resolved(&resolved_watch),
                        );
                    }
                }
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
                // Always refresh the pairing URI, even if the rebind
                // below turns out unnecessary or fails.
                let preserved = ui.pairing_uri();
                let current_port = endpoint
                    .local_addr()
                    .map_err(|e| e.to_string())
                    .unwrap_or(identity.bind)
                    .port();
                project_pairing_uri(
                    &ui,
                    fingerprint,
                    &desktop_name,
                    current_port,
                    preserved.as_deref(),
                );
                // Prefer a fresh bind beside the live endpoint; if the
                // old socket still holds the port (the common case: no
                // SO_REUSEADDR), retire it first, then bind. Existing
                // connections are already presumed dead after suspend.
                match transport::server_endpoint_v3(server_config.clone(), identity.bind) {
                    Ok(fresh) => {
                        let old = std::mem::replace(&mut endpoint, fresh);
                        old.close(close::ENDED, b"rebind");
                        let _ =
                            tokio::time::timeout(Duration::from_secs(2), old.wait_idle()).await;
                    }
                    Err(first_error) => {
                        warning!(
                            "power-resume bind failed ({first_error}); retiring old endpoint and retrying"
                        );
                        endpoint.close(close::ENDED, b"rebind");
                        let _ = tokio::time::timeout(
                            Duration::from_secs(2),
                            endpoint.wait_idle(),
                        )
                        .await;
                        match transport::server_endpoint_v3(server_config.clone(), identity.bind)
                        {
                            Ok(fresh) => endpoint = fresh,
                            Err(error) => {
                                break Err(format!("power-resume rebind failed: {error}").into());
                            }
                        }
                    }
                }
                let port = endpoint
                    .local_addr()
                    .map_err(|e| e.to_string())
                    .unwrap_or(identity.bind)
                    .port();
                project_pairing_uri(
                    &ui,
                    fingerprint,
                    &desktop_name,
                    port,
                    preserved.as_deref(),
                );
                if let Some(fresh_publisher) =
                    start_publisher(&service_name, &device_id, port).await
                {
                    publisher = Some(fresh_publisher);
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
                if let Some(fresh_publisher) =
                    start_publisher(&service_name, &device_id, port).await
                {
                    publisher = Some(fresh_publisher);
                }
            }
            changed = fatal_rx.changed() => {
                if changed.is_err() {
                    break Err("fatal watcher closed".into());
                }
                break Err("session rig recovery failed".into());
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
    let _ = logind_task.await;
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
            dir: dir.clone(),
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
    fn fake_capture_route() -> CaptureRoute {
        let (_producer, consumer) = rtrb::RingBuffer::new(64);
        let (_sender, resolved) = watch::channel(Some("out".to_string()));
        CaptureRoute {
            samples: consumer,
            fault: Arc::new(AtomicBool::new(false)),
            resolved,
        }
    }

    fn recording_answer(log: Arc<Mutex<Vec<bool>>>, give_route: bool) -> impl Fn(CaptureCommand) {
        move |(operation, _permit)| match operation {
            CaptureOperation::Active(active, reply) => {
                lock(&log).push(active);
                let _ = reply.send(true);
            }
            CaptureOperation::Inventory(reply) => {
                let _ = reply.send(Ok(vec![Endpoint {
                    name: "out".into(),
                    label: "Out".into(),
                }]));
            }
            CaptureOperation::Route(_, reply) => {
                let _ = reply.send(give_route.then(fake_capture_route));
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn recording_commands(
        give_route: bool,
    ) -> (crate::audio::CommandSender, Arc<Mutex<Vec<bool>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        ::pipewire::init();
        let (sender, receiver) = ::pipewire::channel::channel::<CaptureCommand>();
        let answer = recording_answer(log.clone(), give_route);
        std::thread::Builder::new()
            .name("test-recording-capture".into())
            .spawn(move || {
                let mainloop =
                    ::pipewire::main_loop::MainLoopRc::new(None).expect("fake backend mainloop");
                let _attached = receiver.attach(mainloop.loop_(), answer);
                mainloop.run();
            })
            .expect("fake backend thread");
        (crate::audio::CommandSender::PipeWire(sender), log)
    }

    #[cfg(windows)]
    fn recording_commands(
        give_route: bool,
    ) -> (crate::audio::CommandSender, Arc<Mutex<Vec<bool>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let answer = recording_answer(log.clone(), give_route);
        let (sender, receiver) = crate::audio::wasapi::CommandSender::channel();
        std::thread::Builder::new()
            .name("test-recording-capture".into())
            .spawn(move || {
                while let Ok(work) = receiver.recv() {
                    if let crate::audio::wasapi::DeviceWork::Command(command) = work {
                        answer(command);
                    }
                }
            })
            .expect("fake backend thread");
        (sender, log)
    }

    fn test_rig(reset: Arc<TestAtomicBool>) -> SessionAudioRig {
        let (mic_producer, _mic_consumer) = pcm::channel();
        let (_demand_tx, demand_rx) = rtrb::RingBuffer::new(64);
        SessionAudioRig {
            mic: mic_producer,
            demand: demand_rx,
            wake: Wake::try_new().expect("wake"),
            reset,
            capture: None,
        }
    }

    fn test_runtime(
        commands: crate::audio::CommandSender,
        rig: Option<SessionAudioRig>,
    ) -> Arc<LiveCoordinatorRuntime> {
        let (resume_tx, _resume_rx) = watch::channel(0u64);
        let (discovery_tx, _discovery_rx) = watch::channel(0u64);
        let (fatal_tx, _fatal_rx) = watch::channel(0u64);
        Arc::new(LiveCoordinatorRuntime {
            rig: Arc::new(Mutex::new(rig)),
            pump: Arc::new(Mutex::new(None)),
            rig_return_rx: Arc::new(Mutex::new(None)),
            pending_workers: Arc::new(Mutex::new(HashMap::new())),
            installed_worker: Arc::new(Mutex::new(None)),
            playback_active: Arc::new(AtomicBool::new(false)),
            resolved_watch: Arc::new(Mutex::new(None)),
            fatal_tx,
            approvals: Arc::new(Mutex::new(HashMap::new())),
            commands: Arc::new(commands),
            command_slots: Arc::new(tokio::sync::Semaphore::new(1)),
            ui: UiState::new(true),
            resume_tx,
            discovery_tx,
            active_release: Arc::new(Mutex::new(None)),
        })
    }

    async fn wait_active_log(log: &Arc<Mutex<Vec<bool>>>, expected: &[bool]) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if lock(log).as_slice() == expected {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "active log {:?} never became {expected:?}",
                lock(log)
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn start_and_stop_playback_stream_sends_active_true_and_false() {
        let (commands, log) = recording_commands(true);
        let reset = Arc::new(TestAtomicBool::new(false));
        let runtime = test_runtime(commands, Some(test_rig(reset)));

        runtime.start_playback_stream(Epoch::new(1).expect("epoch"));
        wait_active_log(&log, &[true]).await;
        assert!(runtime.playback_active.load(Ordering::Acquire));

        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        runtime.open_route(&tx, OpId(41), StateRoute::Mirror { name: None });
        let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("route opened in time")
            .expect("coordinator event");
        match event {
            CoordinatorInput::Desktop(DesktopEvent::RouteOpened { op, result: Ok(()) }) => {
                assert_eq!(op, OpId(41))
            }
            _other => panic!("expected RouteOpened Ok"),
        }
        // Installing the route re-sends Active(true) for live playback.
        wait_active_log(&log, &[true, true]).await;
        assert!(
            lock(&runtime.rig)
                .as_ref()
                .is_some_and(|rig| rig.capture.is_some()),
            "new capture route must be installed into the idle rig"
        );

        runtime.stop_playback_stream();
        wait_active_log(&log, &[true, true, false]).await;
        assert!(!runtime.playback_active.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn stale_retire_voice_worker_does_not_stop_newer_mic_session() {
        // Real pump over a loopback QUIC pair so stop_mic is observable
        // through the rig reset flag (StopMic sets it; retire must not).
        let (desktop_cert, desktop_key) = generated_identity();
        let (phone_cert, phone_key) = generated_identity();
        let server_config =
            transport::server_v3(desktop_cert.clone(), desktop_key).expect("server config");
        let server_ep =
            transport::server_endpoint_v3(server_config, "127.0.0.1:0".parse().expect("addr"))
                .expect("server endpoint");
        let addr = server_ep.local_addr().expect("server addr");
        let server_task = tokio::spawn(async move {
            let incoming = server_ep.accept().await.expect("incoming");
            tokio::time::timeout(Duration::from_secs(5), incoming)
                .await
                .expect("server connect in time")
                .expect("server connection")
        });
        let mut client_ep =
            client_endpoint_v3("127.0.0.1:0".parse().expect("addr")).expect("client endpoint");
        client_ep.set_default_client_config(
            client_v3(desktop_cert.clone(), phone_cert, phone_key).expect("client config"),
        );
        let client = client_ep
            .connect(addr, "omamic.local")
            .expect("connecting")
            .await
            .expect("client connection");
        let server_conn = server_task.await.expect("server task");

        let reset = Arc::new(TestAtomicBool::new(false));
        let rig = test_rig(reset.clone());
        let (rig_return_tx, rig_return_rx) = mpsc::unbounded_channel();
        let (events_tx, _events_rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let handle = MediaPumpHandle::spawn(MediaPumpArgs {
            conn: server_conn,
            rig,
            rig_return: rig_return_tx,
            ui: UiState::new(true),
            events: events_tx,
        });
        let worker =
            crate::audio::voice::Worker::try_new(omamic_core::protocol::VoiceSettings::default())
                .expect("worker");
        assert!(handle.install_voice_worker(OpId(5), Some(Box::new(worker))));
        assert!(handle.start_mic(Epoch::new(1).expect("epoch")));
        // StopMic (the bug) would set reset; wait for StartMic's own set,
        // then clear it so the stale-retire effect is observable.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !reset.load(Ordering::Acquire) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "start_mic never set reset"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        reset.store(false, Ordering::Release);
        let _client = client;

        let (commands, _log) = recording_commands(false);
        let runtime = test_runtime(commands, None);
        *lock(&runtime.rig_return_rx) = Some(rig_return_rx);
        *lock(&runtime.installed_worker) = Some(OpId(5));
        *lock(&runtime.pump) = Some(handle);

        // Stale retire for an older op: must not stop the mic or clear
        // the newer installed worker.
        runtime.retire_voice_worker(OpId(3));
        assert_eq!(
            *lock(&runtime.installed_worker),
            Some(OpId(5)),
            "stale retire must not clear the newer installed worker"
        );
        let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        while tokio::time::Instant::now() < deadline {
            assert!(
                !reset.load(Ordering::Acquire),
                "stale retire must not stop the mic stream"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        runtime.retire_voice_worker(OpId(5));
        assert_eq!(
            *lock(&runtime.installed_worker),
            None,
            "exact retire clears the installed worker"
        );
        let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        while tokio::time::Instant::now() < deadline {
            assert!(
                !reset.load(Ordering::Acquire),
                "retire without stop must not set reset"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}
