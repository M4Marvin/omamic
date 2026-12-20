use crate::approval::{Answer, Request as ApprovalRequest};
use crate::coordinator::{CoordinatorInput, CoordinatorRuntime};
use crate::identity::Identity;
use crate::log::{info, warning};
use crate::media_pump::{MediaPumpArgs, MediaPumpCmd, MediaPumpHandle, SessionAudioRig};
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
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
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

#[derive(Clone, Debug)]
pub struct CommandTicket {
    pub seq: u64,
    pub cancelled: Arc<AtomicBool>,
}

impl CommandTicket {
    pub fn new(seq: u64) -> Self {
        Self {
            seq,
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveAdmit {
    Cancelled,
    Stale,
    Apply,
}

#[derive(Debug, Default)]
pub struct ActiveSequencer {
    last_seq: u64,
}

impl ActiveSequencer {
    pub fn new() -> Self {
        Self { last_seq: 0 }
    }

    pub fn admit(&mut self, ticket: &CommandTicket) -> ActiveAdmit {
        if ticket.is_cancelled() {
            return ActiveAdmit::Cancelled;
        }
        if ticket.seq <= self.last_seq {
            return ActiveAdmit::Stale;
        }
        self.last_seq = ticket.seq;
        ActiveAdmit::Apply
    }
}

pub fn route_reply_open(
    ticket: &CommandTicket,
    reply: &oneshot::Sender<Option<CaptureRoute>>,
) -> bool {
    !ticket.is_cancelled() && !reply.is_closed()
}

pub type CaptureCommand = (
    CommandTicket,
    CaptureOperation,
    tokio::sync::OwnedSemaphorePermit,
);

pub struct AudioHardware {
    pub rig: SessionAudioRig,
    pub mic_available: Arc<AtomicBool>,
    pub route: StateRoute,
    pub label: Option<String>,
    pub outputs: tokio::sync::watch::Receiver<()>,
    pub commands: crate::audio::CommandSender,
    pub command_slots: Arc<tokio::sync::Semaphore>,
    pub backend_closed: Arc<AtomicBool>,
    pub loaded: LoadedSettings,
    pub trusted_override: Option<bool>,
    pub ui: Arc<UiState>,
}

pub struct Claim {
    _lock: crate::identity::AgentLock,
    dir: PathBuf,
    bind_override: Option<std::net::IpAddr>,
    default_priority: Option<i32>,
}

impl Claim {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn store(&self) -> DesktopStore {
        DesktopStore::open(self.dir.clone())
    }

    pub fn with_bind_override(mut self, bind: Option<std::net::IpAddr>) -> Self {
        self.bind_override = bind;
        self
    }

    pub fn with_default_priority(mut self, priority: Option<i32>) -> Self {
        self.default_priority = priority;
        self
    }

    pub fn bind_override(&self) -> Option<std::net::IpAddr> {
        self.bind_override
    }

    #[allow(dead_code)]
    pub fn default_priority(&self) -> Option<i32> {
        self.default_priority
    }
}

pub fn claim() -> Result<Claim> {
    let directory = crate::identity::directory()?;
    fs::create_dir_all(&directory)?;
    let lock = match crate::identity::agent_lock(&directory)? {
        Some(lock) => lock,
        None => {
            let message = match crate::identity::read_lock_holder(&directory) {
                Some(holder) => format!("omamic is already running ({holder})"),
                None => "omamic is already running".to_owned(),
            };
            return Err(message.into());
        }
    };
    Ok(Claim {
        _lock: lock,
        dir: directory,
        bind_override: None,
        default_priority: None,
    })
}

pub fn load_startup_settings(claim: &Claim) -> LoadedSettings {
    let store = DesktopStore::open(claim.dir().to_path_buf());
    let settings = store.load_settings();
    let trust = store.load_trust();
    let paired_empty = trust.as_ref().is_ok_and(|t| t.is_empty());
    LoadedSettings {
        settings,
        paired_empty,
        trust,
    }
}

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

const CAPTURE_COMMAND_TIMEOUT: Duration = Duration::from_secs(3);

pub struct Network {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<transport::Result<()>>>,
    backend_closed: Arc<AtomicBool>,
    shutting_down: Arc<AtomicBool>,
}

impl Network {
    pub fn finish(mut self) -> Result<()> {
        self.backend_closed.store(true, Ordering::Release);
        self.shutting_down.store(true, Ordering::Release);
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
        self.backend_closed.store(true, Ordering::Release);
        self.shutting_down.store(true, Ordering::Release);
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct FailureCallback<F: FnOnce(String)> {
    callback: Option<F>,
}

impl<F: FnOnce(String)> FailureCallback<F> {
    fn new(callback: F) -> Self {
        Self {
            callback: Some(callback),
        }
    }

    fn fire(&mut self, message: String) {
        if let Some(callback) = self.callback.take() {
            callback(message);
        }
    }

    fn disarm(&mut self) {
        self.callback = None;
    }
}

impl<F: FnOnce(String)> Drop for FailureCallback<F> {
    fn drop(&mut self) {
        self.fire("the secure engine panicked".into());
    }
}

#[derive(Debug, Default)]
struct ActiveGate {
    session_op: Option<OpId>,
    mic_gen: u64,
    playback_gen: u64,
    route_gen: u64,
    unconfirmed_routes: BTreeSet<u64>,
    active_route_ticket: Option<CommandTicket>,
    next_seq: u64,
}

#[derive(Clone)]
struct ActiveControl {
    gate: Arc<Mutex<ActiveGate>>,
    commands: Arc<crate::audio::CommandSender>,
    command_slots: Arc<tokio::sync::Semaphore>,
    backend_closed: Arc<AtomicBool>,
}

enum ActiveEnqueue {
    Sent {
        ticket: CommandTicket,
        reply: oneshot::Receiver<bool>,
    },
    Superseded,
    Closed,
    PermitTimedOut,
}

enum RouteCommandOutcome {
    Replied {
        seq: u64,
        capture: Option<CaptureRoute>,
    },
    TimedOut,
    Superseded,
    Closed,
}

impl ActiveControl {
    fn bump_mic_gen(&self) -> u64 {
        let mut gate = lock(&self.gate);
        gate.mic_gen += 1;
        gate.mic_gen
    }

    fn bump_playback_gen(&self) -> u64 {
        let mut gate = lock(&self.gate);
        gate.playback_gen += 1;
        gate.playback_gen
    }

    fn bump_route_gen(&self) -> u64 {
        let mut gate = lock(&self.gate);
        gate.route_gen += 1;
        if let Some(ticket) = gate.active_route_ticket.take() {
            ticket.cancel();
        }
        gate.route_gen
    }

    fn compare_and_bump_playback_gen(&self, expected: u64) -> Option<u64> {
        let mut gate = lock(&self.gate);
        if gate.playback_gen == expected {
            gate.playback_gen += 1;
            Some(gate.playback_gen)
        } else {
            None
        }
    }

    fn compare_and_bump_mic_gen(&self, expected: u64) -> Option<u64> {
        let mut gate = lock(&self.gate);
        if gate.mic_gen == expected {
            gate.mic_gen += 1;
            Some(gate.mic_gen)
        } else {
            None
        }
    }

    fn bump_generations(&self) {
        let mut gate = lock(&self.gate);
        gate.mic_gen += 1;
        gate.playback_gen += 1;
    }

    fn set_session_op(&self, session_op: Option<OpId>) {
        lock(&self.gate).session_op = session_op;
    }

    fn current_mic_gen(&self) -> u64 {
        lock(&self.gate).mic_gen
    }

    fn current_playback_gen(&self) -> u64 {
        lock(&self.gate).playback_gen
    }

    fn current_route_gen(&self) -> u64 {
        lock(&self.gate).route_gen
    }

    fn is_route_dirty(&self) -> bool {
        !lock(&self.gate).unconfirmed_routes.is_empty()
    }

    fn confirm_route_rejected(&self, seq: u64) {
        lock(&self.gate).unconfirmed_routes.remove(&seq);
    }

    fn confirm_route_installed(&self, seq: u64) {
        lock(&self.gate).unconfirmed_routes.retain(|&s| s > seq);
    }

    fn clear_active_route_ticket(&self, seq: u64) {
        let mut gate = lock(&self.gate);
        if gate
            .active_route_ticket
            .as_ref()
            .is_some_and(|ticket| ticket.seq == seq)
        {
            gate.active_route_ticket = None;
        }
    }

    fn is_backend_closed(&self) -> bool {
        self.backend_closed.load(Ordering::Acquire)
    }

    async fn acquire_permit(&self, timeout: Duration) -> Option<tokio::sync::OwnedSemaphorePermit> {
        if self.is_backend_closed() {
            return None;
        }
        match tokio::time::timeout(timeout, self.command_slots.clone().acquire_owned()).await {
            Ok(Ok(permit)) => Some(permit),
            _ => None,
        }
    }

    async fn inventory_command(
        &self,
    ) -> CommandOutcome<std::result::Result<Vec<Endpoint>, String>> {
        if self.is_backend_closed() {
            return CommandOutcome::Closed;
        }
        let deadline = tokio::time::Instant::now() + CAPTURE_COMMAND_TIMEOUT;
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Some(permit) = self.acquire_permit(remaining).await else {
            return if self.is_backend_closed() {
                CommandOutcome::Closed
            } else {
                CommandOutcome::TimedOut
            };
        };
        let ticket = {
            let mut gate = lock(&self.gate);
            if self.is_backend_closed() {
                drop(permit);
                return CommandOutcome::Closed;
            }
            gate.next_seq += 1;
            let ticket = CommandTicket::new(gate.next_seq);
            let (reply_tx, reply_rx) = oneshot::channel();
            if self
                .commands
                .send((
                    ticket.clone(),
                    CaptureOperation::Inventory(reply_tx),
                    permit,
                ))
                .is_err()
            {
                ticket.cancel();
                return CommandOutcome::Closed;
            }
            (ticket, reply_rx)
        };
        let (ticket, reply_rx) = ticket;
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, reply_rx).await {
            Ok(Ok(value)) => CommandOutcome::Replied(value),
            Ok(Err(_)) => CommandOutcome::Closed,
            Err(_) => {
                ticket.cancel();
                CommandOutcome::TimedOut
            }
        }
    }

    async fn route_command_if_gen(
        &self,
        expected_route_gen: u64,
        route: Route,
    ) -> RouteCommandOutcome {
        {
            let gate = lock(&self.gate);
            if self.is_backend_closed() {
                return RouteCommandOutcome::Closed;
            }
            if gate.route_gen != expected_route_gen {
                return RouteCommandOutcome::Superseded;
            }
        }
        let deadline = tokio::time::Instant::now() + CAPTURE_COMMAND_TIMEOUT;
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Some(permit) = self.acquire_permit(remaining).await else {
            return if self.is_backend_closed() {
                RouteCommandOutcome::Closed
            } else {
                RouteCommandOutcome::TimedOut
            };
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        let ticket = {
            let mut gate = lock(&self.gate);
            if self.is_backend_closed() {
                drop(permit);
                return RouteCommandOutcome::Closed;
            }
            if gate.route_gen != expected_route_gen {
                drop(permit);
                return RouteCommandOutcome::Superseded;
            }
            gate.next_seq += 1;
            let ticket = CommandTicket::new(gate.next_seq);
            if let Some(previous) = gate.active_route_ticket.take() {
                previous.cancel();
            }
            gate.active_route_ticket = Some(ticket.clone());
            if self
                .commands
                .send((
                    ticket.clone(),
                    CaptureOperation::Route(route, reply_tx),
                    permit,
                ))
                .is_err()
            {
                ticket.cancel();
                gate.active_route_ticket = None;
                return RouteCommandOutcome::Closed;
            }
            gate.unconfirmed_routes.insert(ticket.seq);
            ticket
        };
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, reply_rx).await {
            Ok(Ok(value)) => {
                self.clear_active_route_ticket(ticket.seq);
                if value.is_none() {
                    self.confirm_route_rejected(ticket.seq);
                }
                RouteCommandOutcome::Replied {
                    seq: ticket.seq,
                    capture: value,
                }
            }
            Ok(Err(_)) => {
                self.clear_active_route_ticket(ticket.seq);
                RouteCommandOutcome::Closed
            }
            Err(_) => {
                ticket.cancel();
                self.clear_active_route_ticket(ticket.seq);
                RouteCommandOutcome::TimedOut
            }
        }
    }

    async fn enqueue_active_if_gen(
        &self,
        expected_gen: u64,
        active: bool,
        deadline: tokio::time::Instant,
    ) -> ActiveEnqueue {
        {
            let gate = lock(&self.gate);
            if self.is_backend_closed() {
                return ActiveEnqueue::Closed;
            }
            if gate.playback_gen != expected_gen {
                return ActiveEnqueue::Superseded;
            }
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Some(permit) = self.acquire_permit(remaining).await else {
            return if self.is_backend_closed() {
                ActiveEnqueue::Closed
            } else {
                ActiveEnqueue::PermitTimedOut
            };
        };
        let mut gate = lock(&self.gate);
        if self.is_backend_closed() {
            drop(permit);
            return ActiveEnqueue::Closed;
        }
        if gate.playback_gen != expected_gen {
            drop(permit);
            return ActiveEnqueue::Superseded;
        }
        gate.next_seq += 1;
        let ticket = CommandTicket::new(gate.next_seq);
        let (reply_tx, reply_rx) = oneshot::channel();
        if self
            .commands
            .send((
                ticket.clone(),
                CaptureOperation::Active(active, reply_tx),
                permit,
            ))
            .is_err()
        {
            ticket.cancel();
            return ActiveEnqueue::Closed;
        }
        ActiveEnqueue::Sent {
            ticket,
            reply: reply_rx,
        }
    }
}

async fn deactivate_if_gen(control: &ActiveControl, generation: u64) {
    let deadline = tokio::time::Instant::now() + CAPTURE_COMMAND_TIMEOUT;
    if let ActiveEnqueue::Sent { ticket, reply } = control
        .enqueue_active_if_gen(generation, false, deadline)
        .await
    {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if tokio::time::timeout(remaining, reply).await.is_err() {
            ticket.cancel();
        }
    }
}

#[derive(Clone)]
struct RouteInstall {
    pump: Arc<Mutex<Option<MediaPumpHandle>>>,
    rig: Arc<Mutex<Option<SessionAudioRig>>>,
    resolved_watch: Arc<Mutex<Option<Resolved>>>,
    resolved_tx: watch::Sender<u64>,
}

impl RouteInstall {
    fn install(&self, capture: CaptureRoute) -> bool {
        let resolved = capture.resolved.clone();
        let installed = {
            let slot = lock(&self.pump);
            match &*slot {
                Some(handle) => handle.set_capture_route(Some(capture)),
                None => {
                    let mut rig = lock(&self.rig);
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
        if installed {
            *lock(&self.resolved_watch) = Some(resolved);
            let next = self.resolved_tx.borrow().saturating_add(1);
            let _ = self.resolved_tx.send(next);
        }
        installed
    }

    async fn restore_route_if_gen(&self, control: &ActiveControl, expected_gen: u64, route: Route) {
        let opened = control.route_command_if_gen(expected_gen, route).await;
        if let RouteCommandOutcome::Replied {
            seq,
            capture: Some(capture),
        } = opened
            && control.current_route_gen() == expected_gen
            && self.install(capture)
        {
            control.confirm_route_installed(seq);
        }
    }
}

#[derive(Default)]
struct WorkerRegistry {
    session_epoch: u64,
    in_flight: BTreeSet<OpId>,
    pending: HashMap<OpId, crate::audio::voice::Worker>,
}

struct LiveCoordinatorRuntime {
    rig: Arc<Mutex<Option<SessionAudioRig>>>,
    pump: Arc<Mutex<Option<MediaPumpHandle>>>,
    rig_return_rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<SessionAudioRig>>>>,
    workers: Arc<Mutex<WorkerRegistry>>,
    gate: Arc<Mutex<ActiveGate>>,
    backend_closed: Arc<AtomicBool>,
    resolved_watch: Arc<Mutex<Option<Resolved>>>,
    resolved_tx: watch::Sender<u64>,
    last_committed_route: Arc<Mutex<Route>>,
    fatal_tx: watch::Sender<u64>,
    approvals: Arc<Mutex<HashMap<OpId, oneshot::Sender<()>>>>,
    commands: Arc<crate::audio::CommandSender>,
    command_slots: Arc<tokio::sync::Semaphore>,
    ui: Arc<UiState>,
    resume_tx: watch::Sender<u64>,
    discovery_tx: watch::Sender<u64>,
    active_release: Arc<Mutex<Option<ActiveRelease>>>,
    release_done: Arc<Mutex<Option<watch::Receiver<bool>>>>,
    shutting_down: watch::Sender<bool>,
}

struct ActiveRelease {
    session_op: OpId,
    force_tx: watch::Sender<bool>,
}

fn retire_worker(worker: crate::audio::voice::Worker) {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(move || drop(worker));
    } else {
        drop(worker);
    }
}

fn pump_cmd_tx(
    pump: &Mutex<Option<MediaPumpHandle>>,
) -> Option<mpsc::UnboundedSender<MediaPumpCmd>> {
    lock(pump).as_ref().map(MediaPumpHandle::command_sender)
}

fn reset_worker_registry(workers: &Mutex<WorkerRegistry>) {
    let drained: Vec<crate::audio::voice::Worker> = {
        let mut registry = lock(workers);
        registry.session_epoch = registry.session_epoch.wrapping_add(1);
        registry.in_flight.clear();
        registry.pending.drain().map(|(_, worker)| worker).collect()
    };
    for worker in drained {
        retire_worker(worker);
    }
}

fn complete_worker_build(
    workers: &Mutex<WorkerRegistry>,
    tx: &mpsc::UnboundedSender<CoordinatorInput>,
    build_epoch: u64,
    op: OpId,
    result: std::result::Result<crate::audio::voice::Worker, String>,
) {
    match result {
        Ok(worker) => {
            let retired = {
                let mut registry = lock(workers);
                if registry.session_epoch == build_epoch && registry.in_flight.remove(&op) {
                    registry.pending.insert(op, worker);
                    None
                } else {
                    Some(worker)
                }
            };
            if let Some(worker) = retired {
                retire_worker(worker);
                return;
            }
            let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicWorkerReady {
                op,
            }));
        }
        Err(error) => {
            let live = {
                let mut registry = lock(workers);
                registry.session_epoch == build_epoch && registry.in_flight.remove(&op)
            };
            if !live {
                return;
            }
            warning!("voice worker build failed ({error})");
            let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicWorkerFailed {
                op,
            }));
        }
    }
}

enum CommandOutcome<T> {
    Replied(T),
    TimedOut,
    Closed,
}

struct ReleaseParts {
    pump: Arc<Mutex<Option<MediaPumpHandle>>>,
    rig: Arc<Mutex<Option<SessionAudioRig>>>,
    rig_return_rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<SessionAudioRig>>>>,
    control: ActiveControl,
    route_install: RouteInstall,
    last_committed_route: Arc<Mutex<Route>>,
    workers: Arc<Mutex<WorkerRegistry>>,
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
            control: runtime.active_control(),
            route_install: runtime.route_install(),
            last_committed_route: runtime.last_committed_route.clone(),
            workers: runtime.workers.clone(),
            fatal_tx: runtime.fatal_tx.clone(),
            active_release: runtime.active_release.clone(),
        }
    }
}

async fn wait_until_true(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

async fn release_inner(
    parts: ReleaseParts,
    tx: mpsc::UnboundedSender<CoordinatorInput>,
    session_op: OpId,
    mut force_rx: watch::Receiver<bool>,
    mut shutting_down_rx: watch::Receiver<bool>,
    release_playback_gen: u64,
    release_route_gen: u64,
) {
    reset_worker_registry(&parts.workers);
    deactivate_if_gen(&parts.control, release_playback_gen).await;
    let taken_pump = lock(&parts.pump).take();
    let had_pump = taken_pump.is_some();
    if let Some(mut pump) = taken_pump {
        if *force_rx.borrow() || *shutting_down_rx.borrow() {
            pump.abort();
        } else {
            let abort = pump.abort_handle();
            let shutdown = tokio::time::timeout(Duration::from_secs(2), pump.shutdown());
            tokio::pin!(shutdown);
            let forced = async {
                loop {
                    if *force_rx.borrow() || *shutting_down_rx.borrow() {
                        return;
                    }
                    tokio::select! {
                        changed = force_rx.changed() => {
                            if changed.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                        changed = shutting_down_rx.changed() => {
                            if changed.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                    }
                }
            };
            tokio::pin!(forced);
            tokio::select! {
                biased;
                _ = &mut shutdown => {}
                _ = &mut forced => {
                    if let Some(abort) = &abort {
                        abort.abort();
                    }
                }
            }
        }
    }
    let mut rig = None;
    if had_pump {
        let returned = lock(&parts.rig_return_rx).take();
        if let Some(mut rx) = returned {
            rig = tokio::time::timeout(Duration::from_secs(2), rx.recv())
                .await
                .ok()
                .flatten();
        }
    }
    if let Some(rig) = rig {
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
        warning!("media pump release for {session_op:?} lost the session rig; restarting engine");
        parts.trip_fatal();
        return;
    }
    if !*shutting_down_rx.borrow()
        && !parts.control.is_backend_closed()
        && parts.control.is_route_dirty()
    {
        let prev = lock(&parts.last_committed_route).clone();
        tokio::select! {
            biased;
            _ = wait_until_true(&mut shutting_down_rx) => {
                let _ = parts.control.bump_route_gen();
            }
            _ = parts
                .route_install
                .restore_route_if_gen(&parts.control, release_route_gen, prev) => {}
        }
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
    fn pump_cmd_tx(&self) -> Option<mpsc::UnboundedSender<MediaPumpCmd>> {
        pump_cmd_tx(&self.pump)
    }

    fn on_reload(&self) {
        refresh_for_reload(&self.discovery_tx, &self.resume_tx);
        #[cfg(windows)]
        self.commands.notify_power_resume();
    }

    fn active_control(&self) -> ActiveControl {
        ActiveControl {
            gate: self.gate.clone(),
            commands: self.commands.clone(),
            command_slots: self.command_slots.clone(),
            backend_closed: self.backend_closed.clone(),
        }
    }

    fn route_install(&self) -> RouteInstall {
        RouteInstall {
            pump: self.pump.clone(),
            rig: self.rig.clone(),
            resolved_watch: self.resolved_watch.clone(),
            resolved_tx: self.resolved_tx.clone(),
        }
    }

    async fn inventory(&self) -> Option<Vec<StateEndpoint>> {
        let listed = match self.active_control().inventory_command().await {
            CommandOutcome::Replied(Ok(listed)) => listed,
            _ => {
                warning!("output inventory failed; keeping previous endpoints");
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

    fn begin_worker_build(&self, op: OpId) -> u64 {
        let mut registry = lock(&self.workers);
        registry.in_flight.insert(op);
        registry.session_epoch
    }

    fn prepare_voice_worker(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        voice: omamic_state::types::VoiceSettings,
    ) {
        let build_epoch = self.begin_worker_build(op);
        let snap_rx = self.pump_cmd_tx().and_then(|pump_tx| {
            let (reply_tx, reply_rx) = oneshot::channel();
            pump_tx
                .send(MediaPumpCmd::SnapshotVoiceWarmState { reply: reply_tx })
                .ok()
                .map(|()| reply_rx)
        });
        let workers = self.workers.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            let (history, level) = match snap_rx {
                Some(rx) => match tokio::time::timeout(Duration::from_millis(150), rx).await {
                    Ok(Ok(Some(snapshot))) => (snapshot.history, snapshot.level),
                    _ => (std::collections::VecDeque::new(), None),
                },
                None => (std::collections::VecDeque::new(), None),
            };
            let core = core_voice(voice);
            let built = tokio::task::spawn_blocking(move || {
                crate::audio::voice::Worker::warm(core, history, level)
            })
            .await;
            let result = match built {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            };
            complete_worker_build(&workers, &tx, build_epoch, op, result);
        });
    }

    fn spawn_voice_worker(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        voice: omamic_state::types::VoiceSettings,
        _epoch: Epoch,
    ) {
        let build_epoch = self.begin_worker_build(op);
        let workers = self.workers.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            let core = core_voice(voice);
            let built = tokio::task::spawn_blocking(move || {
                match crate::audio::voice::Worker::try_new(core) {
                    Ok(worker) => Ok(worker),
                    Err(error) => {
                        if core.suppression != omamic_core::protocol::Suppression::None {
                            warning!("voice worker build failed ({error}); starting bypassed");
                            crate::audio::voice::Worker::bypassed(core)
                        } else {
                            Err(error)
                        }
                    }
                }
            })
            .await;
            let result = match built {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            };
            complete_worker_build(&workers, &tx, build_epoch, op, result);
        });
    }
}

impl Drop for LiveCoordinatorRuntime {
    fn drop(&mut self) {
        let drained: Vec<crate::audio::voice::Worker> = {
            let mut registry = lock(&self.workers);
            registry.in_flight.clear();
            registry.pending.drain().map(|(_, worker)| worker).collect()
        };
        for worker in drained {
            retire_worker(worker);
        }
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
        LiveCoordinatorRuntime::spawn_voice_worker(self, tx, op, voice, epoch);
    }

    fn start_mic_stream(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        worker_op: OpId,
        epoch: Epoch,
    ) {
        let worker = lock(&self.workers).pending.remove(&worker_op);
        let Some(worker) = worker else {
            let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicStreamStarted {
                op,
                result: Err(Code::Busy),
            }));
            return;
        };
        let Some(my_pump_tx) = self.pump_cmd_tx() else {
            retire_worker(worker);
            let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicStreamStarted {
                op,
                result: Err(Code::Busy),
            }));
            return;
        };
        let control = self.active_control();
        let my_gen = control.bump_mic_gen();
        let (reply_tx, reply_rx) = oneshot::channel();
        let tx = tx.clone();
        if !MediaPumpHandle::start_mic(
            &my_pump_tx,
            my_gen,
            epoch,
            worker_op,
            Box::new(worker),
            reply_tx,
        ) {
            if let Some(cleanup_gen) = control.compare_and_bump_mic_gen(my_gen) {
                let _ = my_pump_tx.send(MediaPumpCmd::StopMic { r#gen: cleanup_gen });
            }
            let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicStreamStarted {
                op,
                result: Err(Code::Busy),
            }));
            return;
        }
        tokio::spawn(async move {
            let result = match tokio::time::timeout(Duration::from_secs(4), reply_rx).await {
                Ok(Ok(Ok(()))) => {
                    if control.current_mic_gen() == my_gen {
                        Ok(())
                    } else {
                        Err(Code::Busy)
                    }
                }
                Ok(Ok(Err(code))) => Err(code),
                _ => {
                    if let Some(cleanup_gen) = control.compare_and_bump_mic_gen(my_gen) {
                        let _ = my_pump_tx.send(MediaPumpCmd::StopMic { r#gen: cleanup_gen });
                    }
                    Err(Code::Busy)
                }
            };
            let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicStreamStarted {
                op,
                result,
            }));
        });
    }

    fn stop_mic_stream(&self) {
        let control = self.active_control();
        let stop_gen = control.bump_mic_gen();
        if let Some(tx) = lock(&self.pump)
            .as_ref()
            .map(MediaPumpHandle::command_sender)
        {
            let _ = tx.send(MediaPumpCmd::StopMic { r#gen: stop_gen });
        }
    }

    fn start_playback_stream(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        epoch: Epoch,
    ) {
        let control = self.active_control();
        let my_gen = control.bump_playback_gen();
        let _ = control.bump_route_gen();
        let my_pump_tx = lock(&self.pump)
            .as_ref()
            .map(MediaPumpHandle::command_sender);
        let tx = tx.clone();
        let Some(my_pump_tx) = my_pump_tx else {
            let _ = tx.send(CoordinatorInput::Desktop(
                DesktopEvent::PlaybackStreamStarted {
                    op,
                    result: Err(Code::Busy),
                },
            ));
            return;
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        if my_pump_tx
            .send(MediaPumpCmd::StartPlayback {
                r#gen: my_gen,
                epoch,
                reply: reply_tx,
            })
            .is_err()
        {
            if let Some(cleanup_gen) = control.compare_and_bump_playback_gen(my_gen) {
                let _ = my_pump_tx.send(MediaPumpCmd::StopPlayback { r#gen: cleanup_gen });
            }
            let _ = tx.send(CoordinatorInput::Desktop(
                DesktopEvent::PlaybackStreamStarted {
                    op,
                    result: Err(Code::Busy),
                },
            ));
            return;
        }
        tokio::spawn(async move {
            match tokio::time::timeout(Duration::from_secs(4), reply_rx).await {
                Ok(Ok(Ok(()))) => {}
                Ok(Ok(Err(code))) => {
                    let _ = tx.send(CoordinatorInput::Desktop(
                        DesktopEvent::PlaybackStreamStarted {
                            op,
                            result: Err(code),
                        },
                    ));
                    return;
                }
                _ => {
                    if let Some(cleanup_gen) = control.compare_and_bump_playback_gen(my_gen) {
                        let _ = my_pump_tx.send(MediaPumpCmd::StopPlayback { r#gen: cleanup_gen });
                    }
                    let _ = tx.send(CoordinatorInput::Desktop(
                        DesktopEvent::PlaybackStreamStarted {
                            op,
                            result: Err(Code::Busy),
                        },
                    ));
                    return;
                }
            }
            let deadline = tokio::time::Instant::now() + CAPTURE_COMMAND_TIMEOUT;
            let (ticket, active_rx) =
                match control.enqueue_active_if_gen(my_gen, true, deadline).await {
                    ActiveEnqueue::Superseded => {
                        let _ = tx.send(CoordinatorInput::Desktop(
                            DesktopEvent::PlaybackStreamStarted {
                                op,
                                result: Err(Code::Busy),
                            },
                        ));
                        return;
                    }
                    ActiveEnqueue::Closed | ActiveEnqueue::PermitTimedOut => {
                        if let Some(cleanup_gen) = control.compare_and_bump_playback_gen(my_gen) {
                            let _ =
                                my_pump_tx.send(MediaPumpCmd::StopPlayback { r#gen: cleanup_gen });
                        }
                        let _ = tx.send(CoordinatorInput::Desktop(
                            DesktopEvent::PlaybackStreamStarted {
                                op,
                                result: Err(Code::RouteConflict),
                            },
                        ));
                        return;
                    }
                    ActiveEnqueue::Sent { ticket, reply } => (ticket, reply),
                };
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(remaining, active_rx).await {
                Ok(Ok(true)) => {
                    let result = if control.current_playback_gen() == my_gen {
                        Ok(())
                    } else {
                        Err(Code::Busy)
                    };
                    let _ = tx.send(CoordinatorInput::Desktop(
                        DesktopEvent::PlaybackStreamStarted { op, result },
                    ));
                }
                Ok(Ok(false)) | Ok(Err(_)) => {
                    let result = if let Some(cleanup_gen) =
                        control.compare_and_bump_playback_gen(my_gen)
                    {
                        let _ = my_pump_tx.send(MediaPumpCmd::StopPlayback { r#gen: cleanup_gen });
                        Err(Code::RouteConflict)
                    } else {
                        Err(Code::Busy)
                    };
                    let _ = tx.send(CoordinatorInput::Desktop(
                        DesktopEvent::PlaybackStreamStarted { op, result },
                    ));
                }
                Err(_elapsed) => {
                    ticket.cancel();
                    let result = if let Some(cleanup_gen) =
                        control.compare_and_bump_playback_gen(my_gen)
                    {
                        let _ = my_pump_tx.send(MediaPumpCmd::StopPlayback { r#gen: cleanup_gen });
                        let cleanup_control = control.clone();
                        tokio::spawn(async move {
                            deactivate_if_gen(&cleanup_control, cleanup_gen).await;
                        });
                        Err(Code::RouteConflict)
                    } else {
                        Err(Code::Busy)
                    };
                    let _ = tx.send(CoordinatorInput::Desktop(
                        DesktopEvent::PlaybackStreamStarted { op, result },
                    ));
                }
            }
        });
    }

    fn stop_playback_stream(&self) {
        let control = self.active_control();
        let stop_gen = control.bump_playback_gen();
        if let Some(tx) = lock(&self.pump)
            .as_ref()
            .map(MediaPumpHandle::command_sender)
        {
            let _ = tx.send(MediaPumpCmd::StopPlayback { r#gen: stop_gen });
        }
        tokio::spawn(async move {
            deactivate_if_gen(&control, stop_gen).await;
        });
    }

    fn prepare_voice_worker(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        voice: omamic_state::types::VoiceSettings,
    ) {
        LiveCoordinatorRuntime::prepare_voice_worker(self, tx, op, voice);
    }

    fn configure_voice_worker(&self, op: OpId, voice: omamic_state::types::VoiceSettings) {
        let pump_tx = self.pump_cmd_tx();
        {
            let mut registry = lock(&self.workers);
            if let Some(worker) = registry.pending.get_mut(&op) {
                let _ = worker.configure(core_voice(voice));
                return;
            }
        }
        if let Some(pump_tx) = pump_tx {
            let _ = pump_tx.send(MediaPumpCmd::ConfigureVoiceWorker {
                op,
                voice: core_voice(voice),
            });
        }
    }

    fn retire_voice_worker(&self, op: OpId) {
        let removed = {
            let mut registry = lock(&self.workers);
            registry.in_flight.remove(&op);
            registry.pending.remove(&op)
        };
        if let Some(worker) = removed {
            retire_worker(worker);
        }
        if let Some(pump_tx) = self.pump_cmd_tx() {
            let _ = pump_tx.send(MediaPumpCmd::RetireVoiceWorker { op });
        }
    }

    fn swap_voice_worker(&self, op: OpId) {
        let worker = lock(&self.workers).pending.remove(&op);
        let Some(worker) = worker else {
            return;
        };
        let Some(pump_tx) = self.pump_cmd_tx() else {
            retire_worker(worker);
            return;
        };
        if let Err(error) = pump_tx.send(MediaPumpCmd::InstallVoiceWorker {
            op,
            worker: Some(Box::new(worker)),
        }) {
            if let MediaPumpCmd::InstallVoiceWorker {
                worker: Some(boxed),
                ..
            } = error.0
            {
                retire_worker(*boxed);
            }
            warning!("voice worker swap install for {op:?} failed; retired");
        }
    }

    fn open_route(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        route: StateRoute,
    ) {
        let install = self.route_install();
        let last_committed = self.last_committed_route.clone();
        let prev = lock(&last_committed).clone();
        let control = self.active_control();
        let my_route_gen = control.bump_route_gen();
        let tx = tx.clone();
        tokio::spawn(async move {
            let core = core_route(&route);
            let opened = control
                .route_command_if_gen(my_route_gen, core.clone())
                .await;
            let result = match opened {
                RouteCommandOutcome::Replied {
                    seq,
                    capture: Some(capture),
                } => {
                    if control.current_route_gen() != my_route_gen {
                        drop(capture);
                        Err(Code::RouteConflict)
                    } else if install.install(capture) {
                        *lock(&last_committed) = core;
                        control.confirm_route_installed(seq);
                        Ok(())
                    } else {
                        install
                            .restore_route_if_gen(&control, my_route_gen, prev)
                            .await;
                        Err(Code::RouteConflict)
                    }
                }
                RouteCommandOutcome::Replied { capture: None, .. } => Err(Code::RouteConflict),
                RouteCommandOutcome::TimedOut => {
                    if control.current_route_gen() == my_route_gen {
                        install
                            .restore_route_if_gen(&control, my_route_gen, prev)
                            .await;
                    }
                    Err(Code::RouteConflict)
                }
                RouteCommandOutcome::Superseded | RouteCommandOutcome::Closed => {
                    Err(Code::RouteConflict)
                }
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
        reset_worker_registry(&self.workers);
        let control = self.active_control();
        control.bump_generations();
        let _ = control.bump_route_gen();
        control.set_session_op(Some(session_op));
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
            session_op,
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
        let control = self.active_control();
        let shutting_down_rx = self.shutting_down.subscribe();
        let (release_playback_gen, release_route_gen, force_rx) = {
            let mut active = lock(&self.active_release);
            if let Some(current) = active.as_ref()
                && current.session_op == session_op
            {
                if force {
                    let _ = current.force_tx.send(true);
                }
                return;
            }
            control.bump_mic_gen();
            let release_playback_gen = control.bump_playback_gen();
            let release_route_gen = control.bump_route_gen();
            control.set_session_op(None);
            let (force_tx, force_rx) = watch::channel(force);
            *active = Some(ActiveRelease {
                session_op,
                force_tx,
            });
            (release_playback_gen, release_route_gen, force_rx)
        };
        let parts = ReleaseParts::from_runtime(self);
        let (done_tx, done_rx) = watch::channel(false);
        *lock(&self.release_done) = Some(done_rx);
        let tx = tx.clone();
        tokio::spawn(async move {
            release_inner(
                parts,
                tx,
                session_op,
                force_rx,
                shutting_down_rx,
                release_playback_gen,
                release_route_gen,
            )
            .await;
            let _ = done_tx.send(true);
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
        let _ = lock(&self.approvals).remove(&op);
    }

    fn force_reset_audio_hardware(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        session_op: OpId,
    ) {
        self.release_session_hardware(tx, session_op, true);
    }

    fn escalate_in_flight_release_for_shutdown(&self) {
        let _ = self.shutting_down.send_replace(true);
        let active = lock(&self.active_release);
        if let Some(active) = active.as_ref() {
            let _ = active.force_tx.send(true);
        }
    }

    fn refresh_discovery(&self, _pairing_uri: Option<String>) {
        let next = self.discovery_tx.borrow().saturating_add(1);
        let _ = self.discovery_tx.send(next);
    }

    fn on_power_resume(&self) {
        let next = self.resume_tx.borrow().saturating_add(1);
        let _ = self.resume_tx.send(next);
        self.commands.notify_power_resume();
    }

    fn await_in_flight_release(&self) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let receiver = lock(&self.release_done).clone();
        Box::pin(async move {
            let Some(mut rx) = receiver else {
                return;
            };
            if *rx.borrow() {
                return;
            }
            while rx.changed().await.is_ok() {
                if *rx.borrow() {
                    return;
                }
            }
        })
    }
}

fn refresh_for_reload(discovery_tx: &watch::Sender<u64>, _resume_tx: &watch::Sender<u64>) {
    let next = discovery_tx.borrow().saturating_add(1);
    let _ = discovery_tx.send(next);
}

pub fn start(
    claim: &Claim,
    hardware: AudioHardware,
    failed: impl FnOnce(String) + Send + 'static,
) -> Result<Network> {
    let store = claim.store();
    let bind_override = claim.bind_override();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (stop, stopped) = oneshot::channel();
    let backend_closed = hardware.backend_closed.clone();
    let shutting_down = Arc::new(AtomicBool::new(false));
    let listen_shutdown = shutting_down.clone();
    let thread = std::thread::Builder::new()
        .name("omamic-engine".into())
        .spawn(move || {
            let mut failure = FailureCallback::new(failed);
            let result = runtime.block_on(listen(
                store,
                hardware,
                bind_override,
                stopped,
                listen_shutdown,
            ));
            runtime.shutdown_timeout(Duration::from_secs(5));
            match &result {
                Ok(()) => failure.disarm(),
                Err(error) => failure.fire(error.to_string()),
            }
            result
        })?;
    Ok(Network {
        stop: Some(stop),
        thread: Some(thread),
        backend_closed,
        shutting_down,
    })
}

fn project_pairing_uri(
    ui: &UiState,
    fingerprint: omamic_state::types::Fingerprint,
    name: &DisplayName,
    port: u16,
    preserve_token_from: Option<&str>,
    bind_override: Option<std::net::IpAddr>,
) {
    let ip = crate::network_ranker::best_lan_ipv4(bind_override);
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

async fn start_publisher(
    name: &str,
    id: &str,
    port: u16,
    bind_override: Option<std::net::IpAddr>,
) -> Option<crate::discovery::Publisher> {
    match crate::discovery::Publisher::start_with_bind(name, id, port, bind_override).await {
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
    let result = match watch {
        Some(watch) => watch.changed().await,
        None => std::future::pending().await,
    };
    if result.is_err() {
        *watch = None;
    }
    result
}

async fn listen(
    store: DesktopStore,
    hardware: AudioHardware,
    bind_override: Option<std::net::IpAddr>,
    mut stop: oneshot::Receiver<()>,
    shutting_down: Arc<AtomicBool>,
) -> transport::Result<()> {
    crate::platform::raise_thread_priority().await;
    if let Some(std::net::IpAddr::V6(ip)) = bind_override {
        return Err(format!(
            "--bind {ip} is not supported: omamic pairing and QUIC transport use IPv4 addresses only"
        )
        .into());
    }
    let identity: Identity = store
        .load_or_create_identity()
        .map_err(|error| error.to_string())?;
    let bind_addr = bind_override.map_or(identity.bind, |ip| {
        std::net::SocketAddr::new(ip, identity.bind.port())
    });
    let LoadedSettings {
        settings,
        trust,
        paired_empty: _,
    } = hardware.loaded.clone();
    let trust = trust?;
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
    let mut endpoint = transport::server_endpoint_v3(server_config.clone(), bind_addr)
        .map_err(|error| format!("cannot listen on {bind_addr}: {error}"))?;
    info!(
        "version {} listening on {} (UDP)",
        env!("CARGO_PKG_VERSION"),
        bind_addr
    );
    let ui = hardware.ui.clone();
    ui.set_paired_empty(trust.is_empty());
    let initial_port = endpoint.local_addr().map_err(|e| e.to_string())?.port();
    project_pairing_uri(
        &ui,
        fingerprint,
        &desktop_name,
        initial_port,
        None,
        bind_override,
    );
    let mut publisher =
        start_publisher(&service_name, &device_id, initial_port, bind_override).await;

    let (resume_tx, mut resume_rx) = watch::channel(0u64);
    let (reload_ipc_tx, mut reload_ipc_rx) = watch::channel(0u64);
    let (stop_ipc_tx, mut stop_ipc_rx) = watch::channel(false);
    // Keep control channels open when the IPC listener exits so `select!` cannot spin on a closed watch.
    let _reload_ipc_keep = reload_ipc_tx.clone();
    let _stop_ipc_keep = stop_ipc_tx.clone();
    let (discovery_tx, mut discovery_rx) = watch::channel(0u64);
    let (fatal_tx, mut fatal_rx) = watch::channel(0u64);
    let (resolved_tx, _resolved_rx) = watch::channel(0u64);
    let initial_resolved = hardware
        .rig
        .capture
        .as_ref()
        .map(|capture| capture.resolved.clone());
    let initial_route = core_route(&hardware.route);
    let runtime = Arc::new(LiveCoordinatorRuntime {
        rig: Arc::new(Mutex::new(Some(hardware.rig))),
        pump: Arc::new(Mutex::new(None)),
        rig_return_rx: Arc::new(Mutex::new(None)),
        workers: Arc::new(Mutex::new(WorkerRegistry::default())),
        gate: Arc::new(Mutex::new(ActiveGate::default())),
        backend_closed: hardware.backend_closed.clone(),
        resolved_watch: Arc::new(Mutex::new(initial_resolved)),
        resolved_tx,
        last_committed_route: Arc::new(Mutex::new(initial_route)),
        fatal_tx,
        approvals: Arc::new(Mutex::new(HashMap::new())),
        commands: Arc::new(hardware.commands),
        command_slots: hardware.command_slots.clone(),
        ui: ui.clone(),
        resume_tx,
        discovery_tx,
        active_release: Arc::new(Mutex::new(None)),
        release_done: Arc::new(Mutex::new(None)),
        shutting_down: watch::channel(false).0,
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
    let (coordinator_handle, coordinator_task) = crate::coordinator::spawn_with_shutdown(
        config,
        trust,
        ui.clone(),
        move |tx| PersistenceHandle::spawn(store_for_persistence.clone(), tx),
        runtime.clone(),
        shutting_down.clone(),
    );
    let devices_task = tokio::spawn({
        let handle = coordinator_handle.clone();
        let signals = crate::devices::ControlSignals {
            ui: ui.clone(),
            stop_tx: stop_ipc_tx,
            reload_tx: reload_ipc_tx,
        };
        async move {
            if let Err(error) = crate::devices::serve(handle, signals).await {
                crate::log::error!("omamic devices/forget unavailable: {error}");
            }
        }
    });
    #[cfg(target_os = "linux")]
    let watchdog_task = {
        tokio::task::yield_now().await;
        let bound_addr = endpoint.local_addr().unwrap_or(bind_addr);
        crate::sd_notify::notify_ready(&format!("listening on {bound_addr}"));
        crate::sd_notify::spawn_watchdog_task()
    };
    #[cfg(target_os = "linux")]
    let logind_task = crate::power::spawn_logind_watcher(ui.clone());
    #[cfg(target_os = "linux")]
    tokio::spawn(crate::notification::welcome());
    let outputs_task = tokio::spawn({
        let mut outputs = hardware.outputs;
        let watcher_runtime = runtime.clone();
        let mut resolved_watch = watcher_runtime.resolved_watch();
        let mut resolved_signal = watcher_runtime.resolved_tx.subscribe();
        let handle = coordinator_handle.clone();
        let shutting_down = shutting_down.clone();
        async move {
            let mut endpoints =
                EndpointList::new(Vec::new()).expect("empty endpoint list is valid");
            let mut first = true;
            loop {
                if shutting_down.load(Ordering::Acquire) {
                    break;
                }
                if first {
                    first = false;
                    if let Some(listed) = inventory_list(&watcher_runtime).await {
                        if shutting_down.load(Ordering::Acquire) {
                            break;
                        }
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
                            if shutting_down.load(Ordering::Acquire) {
                                break;
                            }
                            endpoints = listed;
                            handle.on_outputs_changed(
                                endpoints.clone(),
                                current_resolved(&resolved_watch),
                            );
                        }
                    }
                    changed = resolved_signal.changed() => {
                        if changed.is_err() {
                            break;
                        }
                        resolved_watch = watcher_runtime.resolved_watch();
                        if shutting_down.load(Ordering::Acquire) {
                            break;
                        }
                        handle.on_outputs_changed(
                            endpoints.clone(),
                            current_resolved(&resolved_watch),
                        );
                    }
                    changed = resolved_changed(&mut resolved_watch) => {
                        if changed.is_ok() {
                            if shutting_down.load(Ordering::Acquire) {
                                break;
                            }
                            handle.on_outputs_changed(
                                endpoints.clone(),
                                current_resolved(&resolved_watch),
                            );
                        }
                    }
                }
            }
        }
    });
    let mic_task = tokio::spawn({
        let mic_available = hardware.mic_available.clone();
        let handle = coordinator_handle.clone();
        let shutting_down = shutting_down.clone();
        async move {
            let mut last = mic_available.load(Ordering::Acquire);
            let mut ticker = tokio::time::interval(Duration::from_millis(250));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                if shutting_down.load(Ordering::Acquire) {
                    break;
                }
                ticker.tick().await;
                if shutting_down.load(Ordering::Acquire) {
                    break;
                }
                let now = mic_available.load(Ordering::Acquire);
                if now != last {
                    last = now;
                    if !handle.on_mic_availability_changed(now) {
                        break;
                    }
                }
            }
        }
    });

    let result: transport::Result<()> = loop {
        let should_rebind = tokio::select! {
            biased;
            _ = &mut stop => break Ok(()),
            changed = stop_ipc_rx.changed() => {
                if changed.is_ok() && *stop_ipc_rx.borrow() {
                    info!("graceful stop requested via control IPC");
                    break Ok(());
                }
                false
            }
            changed = reload_ipc_rx.changed() => {
                if changed.is_ok() {
                    info!("reload requested via control IPC");
                    runtime.on_reload();
                    false
                } else {
                    false
                }
            }
            changed = resume_rx.changed() => {
                if changed.is_err() {
                    break Err("power-resume watcher closed".into());
                }
                let settle = crate::audio::supervisor::POWER_RESUME_SETTLE;
                info!(
                    "power resume detected; settling {} ms before rebinding",
                    settle.as_millis()
                );
                tokio::select! {
                    biased;
                    _ = &mut stop => break Ok(()),
                    changed = stop_ipc_rx.changed() => {
                        if changed.is_ok() && *stop_ipc_rx.borrow() {
                            info!("graceful stop requested during power-resume settle");
                            break Ok(());
                        }
                    }
                    () = tokio::time::sleep(settle) => {}
                }
                runtime.commands.notify_power_resume();
                true
            }
            changed = discovery_rx.changed() => {
                if changed.is_err() {
                    break Err("discovery watcher closed".into());
                }
                let port = endpoint
                    .local_addr()
                    .map_err(|e| e.to_string())
                    .unwrap_or(bind_addr)
                    .port();
                if let Some(fresh_publisher) =
                    start_publisher(&service_name, &device_id, port, bind_override).await
                {
                    publisher = Some(fresh_publisher);
                }
                false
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
                let shutting_down = shutting_down.clone();
                tokio::spawn(async move {
                    if let Ok(conn) = connecting.await {
                        if shutting_down.load(Ordering::Acquire) {
                            conn.close(close::ENDED, b"shutdown");
                            return;
                        }
                        let source = peer_source(&conn);
                        handle.accept_connection(conn, source);
                    }
                });
                false
            }
        };
        if should_rebind {
            let preserved = ui.pairing_uri();
            let current_port = endpoint
                .local_addr()
                .map_err(|e| e.to_string())
                .unwrap_or(bind_addr)
                .port();
            project_pairing_uri(
                &ui,
                fingerprint,
                &desktop_name,
                current_port,
                preserved.as_deref(),
                bind_override,
            );
            match transport::server_endpoint_v3(server_config.clone(), bind_addr) {
                Ok(fresh) => {
                    let old = std::mem::replace(&mut endpoint, fresh);
                    old.close(close::ENDED, b"rebind");
                    let _ = tokio::time::timeout(Duration::from_secs(2), old.wait_idle()).await;
                }
                Err(first_error) => {
                    warning!(
                        "power-resume bind failed ({first_error}); retiring old endpoint and retrying"
                    );
                    endpoint.close(close::ENDED, b"rebind");
                    let _ =
                        tokio::time::timeout(Duration::from_secs(2), endpoint.wait_idle()).await;
                    match transport::server_endpoint_v3(server_config.clone(), bind_addr) {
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
                .unwrap_or(bind_addr)
                .port();
            project_pairing_uri(
                &ui,
                fingerprint,
                &desktop_name,
                port,
                preserved.as_deref(),
                bind_override,
            );
            if let Some(fresh_publisher) =
                start_publisher(&service_name, &device_id, port, bind_override).await
            {
                publisher = Some(fresh_publisher);
            }
        }
    };

    shutting_down.store(true, Ordering::Release);
    #[cfg(target_os = "linux")]
    {
        if let Some(watchdog_task) = watchdog_task {
            watchdog_task.abort();
        }
        if result.is_ok() {
            crate::sd_notify::notify_stopping();
        }
    }
    drop(publisher);
    outputs_task.abort();
    mic_task.abort();
    #[cfg(target_os = "linux")]
    {
        logind_task.abort();
        let _ = logind_task.await;
    }
    devices_task.abort();
    coordinator_handle.shutdown();
    let mut coordinator_task = coordinator_task;
    if tokio::time::timeout(Duration::from_secs(7), &mut coordinator_task)
        .await
        .is_err()
    {
        coordinator_task.abort();
    }
    endpoint.close(close::ENDED, b"shutdown");
    let _ = tokio::time::timeout(Duration::from_secs(5), endpoint.wait_idle()).await;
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
        ClientMessage, ClientRecord, PairFinalOutcome, ServerPush, ServerRecord, ServerReply,
    };
    use std::net::SocketAddr;
    use std::sync::atomic::AtomicBool as TestAtomicBool;

    fn answer_command() -> impl Fn(CaptureCommand) {
        let active_seq = std::cell::RefCell::new(ActiveSequencer::new());
        move |(ticket, operation, _permit)| {
            if ticket.is_cancelled() {
                return;
            }
            match operation {
                CaptureOperation::Active(_, reply) => {
                    let applied = match active_seq.borrow_mut().admit(&ticket) {
                        ActiveAdmit::Cancelled => return,
                        ActiveAdmit::Stale => false,
                        ActiveAdmit::Apply => true,
                    };
                    let _ = reply.send(applied);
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
    }

    #[cfg(target_os = "linux")]
    fn fake_commands() -> crate::audio::CommandSender {
        ::pipewire::init();
        let (sender, receiver) = ::pipewire::channel::channel::<CaptureCommand>();
        let answer = answer_command();
        std::thread::Builder::new()
            .name("test-fake-capture".into())
            .spawn(move || {
                let mainloop =
                    ::pipewire::main_loop::MainLoopRc::new(None).expect("fake backend mainloop");
                let _attached = receiver.attach(mainloop.loop_(), answer);
                mainloop.run();
            })
            .expect("fake backend thread");
        crate::audio::CommandSender::PipeWire(crate::audio::pipewire::CommandSender::from_commands(
            sender,
        ))
    }

    #[cfg(windows)]
    fn fake_commands() -> crate::audio::CommandSender {
        let (sender, receiver) = crate::audio::wasapi::CommandSender::channel();
        let answer = answer_command();
        std::thread::Builder::new()
            .name("test-fake-capture".into())
            .spawn(move || {
                while let Ok(command) = receiver.recv() {
                    answer(command);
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
        mic_available: Arc<AtomicBool>,
        backend_closed: Arc<AtomicBool>,
        demand_tx: rtrb::Producer<Demand>,
        wake: Wake,
        mic_consumer: PcmConsumer,
        _lock: crate::identity::AgentLock,
        _outputs_tx: watch::Sender<()>,
    }

    fn start_test_server(name: &str) -> StartedServer {
        let dir = scratch(name);
        let (desktop_cert, desktop_key) = generated_identity();
        let identity = Identity {
            certificate: desktop_cert.clone(),
            private_key: desktop_key,
            bind: "127.0.0.1:0".parse().expect("bind"),
        };
        crate::identity::save(&dir.join("identity.json"), &identity).expect("seed identity");
        let claim = Claim {
            _lock: crate::identity::agent_lock(&dir)
                .expect("claim lock")
                .expect("claim lock free"),
            dir: dir.clone(),
            bind_override: None,
            default_priority: None,
        };
        let (mic_producer, mic_consumer) = pcm::channel();
        let (demand_tx, demand_rx) = rtrb::RingBuffer::new(64);
        let reset = Arc::new(TestAtomicBool::new(false));
        let wake = Wake::try_new().expect("wake");
        let rig_wake = wake.clone();
        let (outputs_tx, outputs_rx) = watch::channel(());
        let ui = UiState::new(true);
        let loaded = load_startup_settings(&claim);
        let backend_closed = Arc::new(AtomicBool::new(false));
        let mic_available = Arc::new(AtomicBool::new(true));
        let hardware = AudioHardware {
            rig: SessionAudioRig {
                mic: mic_producer,
                demand: demand_rx,
                wake: rig_wake,
                reset: reset.clone(),
                capture: None,
            },
            mic_available: mic_available.clone(),
            route: StateRoute::Mirror { name: None },
            label: None,
            outputs: outputs_rx,
            commands: fake_commands(),
            command_slots: Arc::new(tokio::sync::Semaphore::new(8)),
            backend_closed: backend_closed.clone(),
            loaded,
            trusted_override: Some(true),
            ui: ui.clone(),
        };
        let network = crate::server::start(&claim, hardware, |_| {}).expect("server start");
        StartedServer {
            network,
            dir,
            ui,
            desktop_cert,
            reset,
            mic_available,
            backend_closed,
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
                Duration::from_secs(15),
                endpoint.connect(addr, "omamic.local").expect("connecting"),
            )
            .await
            .expect("connect in time")
            .expect("connect");
            let streams = tokio::time::timeout(Duration::from_secs(15), conn.open_bi())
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

    #[test]
    fn reload_refreshes_discovery_without_triggering_endpoint_rebind() {
        let (discovery_tx, discovery_rx) = watch::channel(0u64);
        let (resume_tx, resume_rx) = watch::channel(0u64);
        refresh_for_reload(&discovery_tx, &resume_tx);
        assert_eq!(*discovery_rx.borrow(), 1);
        assert_eq!(
            *resume_rx.borrow(),
            0,
            "reload must not trigger QUIC endpoint rebind that closes active phones"
        );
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
        let mic_available = server.mic_available.clone();
        let shutting_down = network.shutting_down.clone();
        let trigger = std::thread::spawn(move || {
            while !shutting_down.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            mic_available.store(false, Ordering::Release);
        });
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
        trigger.join().expect("mic teardown trigger");
        assert!(
            !server.mic_available.load(Ordering::Acquire),
            "shutdown must have simulated the virtual mic closing"
        );
        tokio::time::timeout(Duration::from_secs(5), phone.conn.closed())
            .await
            .expect("phone connection must close on shutdown");
        assert_eq!(phone.close_code(), Some(0));
        let mut false_mic_pushes = 0usize;
        while let Some(record) = phone.recv(Duration::from_millis(50)).await {
            if let ServerRecord::Push {
                message: ServerPush::DesktopRoutes(routes),
            } = &record
                && routes.mic_available == Some(false)
            {
                false_mic_pushes += 1;
            }
        }
        assert_eq!(
            false_mic_pushes, 0,
            "clean shutdown must not push mic unavailable"
        );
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
    fn fake_capture_route_keep() -> (CaptureRoute, watch::Sender<Option<String>>) {
        fake_capture_route_named("out")
    }

    fn fake_capture_route_named(id: &str) -> (CaptureRoute, watch::Sender<Option<String>>) {
        let (_producer, consumer) = rtrb::RingBuffer::new(64);
        let (sender, resolved) = watch::channel(Some(id.to_string()));
        (
            CaptureRoute {
                samples: consumer,
                fault: Arc::new(AtomicBool::new(false)),
                resolved,
            },
            sender,
        )
    }

    fn recording_answer(
        log: Arc<Mutex<Vec<bool>>>,
        give_route: bool,
        active_answer: bool,
        notify: Option<mpsc::UnboundedSender<bool>>,
    ) -> impl Fn(CaptureCommand) {
        let active_seq = std::cell::RefCell::new(ActiveSequencer::new());
        let kept_routes = std::cell::RefCell::new(Vec::<watch::Sender<Option<String>>>::new());
        move |(ticket, operation, _permit)| {
            if ticket.is_cancelled() {
                return;
            }
            match operation {
                CaptureOperation::Active(active, reply) => {
                    let applied = match active_seq.borrow_mut().admit(&ticket) {
                        ActiveAdmit::Cancelled => return,
                        ActiveAdmit::Stale => false,
                        ActiveAdmit::Apply => {
                            lock(&log).push(active);
                            if let Some(notify) = &notify {
                                let _ = notify.send(active);
                            }
                            active_answer
                        }
                    };
                    let _ = reply.send(applied);
                }
                CaptureOperation::Inventory(reply) => {
                    let _ = reply.send(Ok(vec![Endpoint {
                        name: "out".into(),
                        label: "Out".into(),
                    }]));
                }
                CaptureOperation::Route(_, reply) => {
                    let route = if give_route {
                        let (route, sender) = fake_capture_route_keep();
                        kept_routes.borrow_mut().push(sender);
                        Some(route)
                    } else {
                        None
                    };
                    let _ = reply.send(route);
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn recording_commands(
        give_route: bool,
    ) -> (crate::audio::CommandSender, Arc<Mutex<Vec<bool>>>) {
        recording_commands_answering(give_route, true)
    }

    #[cfg(target_os = "linux")]
    fn recording_commands_notifying(
        give_route: bool,
        active_answer: bool,
    ) -> (
        crate::audio::CommandSender,
        Arc<Mutex<Vec<bool>>>,
        mpsc::UnboundedReceiver<bool>,
    ) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let (notify_tx, notify_rx) = mpsc::unbounded_channel();
        ::pipewire::init();
        let (sender, receiver) = ::pipewire::channel::channel::<CaptureCommand>();
        let answer = recording_answer(log.clone(), give_route, active_answer, Some(notify_tx));
        std::thread::Builder::new()
            .name("test-recording-capture".into())
            .spawn(move || {
                let mainloop =
                    ::pipewire::main_loop::MainLoopRc::new(None).expect("fake backend mainloop");
                let _attached = receiver.attach(mainloop.loop_(), answer);
                mainloop.run();
            })
            .expect("fake backend thread");
        (
            crate::audio::CommandSender::PipeWire(
                crate::audio::pipewire::CommandSender::from_commands(sender),
            ),
            log,
            notify_rx,
        )
    }

    #[cfg(target_os = "linux")]
    fn recording_commands_answering(
        give_route: bool,
        active_answer: bool,
    ) -> (crate::audio::CommandSender, Arc<Mutex<Vec<bool>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        ::pipewire::init();
        let (sender, receiver) = ::pipewire::channel::channel::<CaptureCommand>();
        let answer = recording_answer(log.clone(), give_route, active_answer, None);
        std::thread::Builder::new()
            .name("test-recording-capture".into())
            .spawn(move || {
                let mainloop =
                    ::pipewire::main_loop::MainLoopRc::new(None).expect("fake backend mainloop");
                let _attached = receiver.attach(mainloop.loop_(), answer);
                mainloop.run();
            })
            .expect("fake backend thread");
        (
            crate::audio::CommandSender::PipeWire(
                crate::audio::pipewire::CommandSender::from_commands(sender),
            ),
            log,
        )
    }

    #[cfg(windows)]
    fn recording_commands(
        give_route: bool,
    ) -> (crate::audio::CommandSender, Arc<Mutex<Vec<bool>>>) {
        recording_commands_answering(give_route, true)
    }

    #[cfg(windows)]
    fn recording_commands_answering(
        give_route: bool,
        active_answer: bool,
    ) -> (crate::audio::CommandSender, Arc<Mutex<Vec<bool>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let answer = recording_answer(log.clone(), give_route, active_answer, None);
        let (sender, receiver) = crate::audio::wasapi::CommandSender::channel();
        std::thread::Builder::new()
            .name("test-recording-capture".into())
            .spawn(move || {
                while let Ok(command) = receiver.recv() {
                    answer(command);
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

    async fn loopback_connection() -> quinn::Connection {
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
            client_v3(desktop_cert, phone_cert, phone_key).expect("client config"),
        );
        let _client = client_ep
            .connect(addr, "omamic.local")
            .expect("connecting")
            .await
            .expect("client connection");
        server_task.await.expect("server task")
    }

    fn test_runtime(
        commands: crate::audio::CommandSender,
        rig: Option<SessionAudioRig>,
    ) -> Arc<LiveCoordinatorRuntime> {
        let (resume_tx, _resume_rx) = watch::channel(0u64);
        let (discovery_tx, _discovery_rx) = watch::channel(0u64);
        let (fatal_tx, _fatal_rx) = watch::channel(0u64);
        let (resolved_tx, _resolved_rx) = watch::channel(0u64);
        let (shutting_down, _shutting_down_rx) = watch::channel(false);
        Arc::new(LiveCoordinatorRuntime {
            rig: Arc::new(Mutex::new(rig)),
            pump: Arc::new(Mutex::new(None)),
            rig_return_rx: Arc::new(Mutex::new(None)),
            workers: Arc::new(Mutex::new(WorkerRegistry::default())),
            gate: Arc::new(Mutex::new(ActiveGate::default())),
            backend_closed: Arc::new(AtomicBool::new(false)),
            resolved_watch: Arc::new(Mutex::new(None)),
            resolved_tx,
            last_committed_route: Arc::new(Mutex::new(Route::Mirror { name: None })),
            fatal_tx,
            approvals: Arc::new(Mutex::new(HashMap::new())),
            commands: Arc::new(commands),
            command_slots: Arc::new(tokio::sync::Semaphore::new(8)),
            ui: UiState::new(true),
            resume_tx,
            discovery_tx,
            active_release: Arc::new(Mutex::new(None)),
            release_done: Arc::new(Mutex::new(None)),
            shutting_down,
        })
    }

    fn runtime_with_fake_pump(
        commands: crate::audio::CommandSender,
        rig: Option<SessionAudioRig>,
    ) -> (
        Arc<LiveCoordinatorRuntime>,
        mpsc::UnboundedReceiver<MediaPumpCmd>,
    ) {
        let runtime = test_runtime(commands, rig);
        let (handle, pump_rx) = MediaPumpHandle::test_channel();
        *lock(&runtime.pump) = Some(handle);
        (runtime, pump_rx)
    }

    #[cfg(target_os = "linux")]
    async fn expect_start_playback(
        pump_rx: &mut mpsc::UnboundedReceiver<MediaPumpCmd>,
        expected_gen: u64,
    ) -> oneshot::Sender<std::result::Result<(), Code>> {
        match pump_rx.recv().await {
            Some(MediaPumpCmd::StartPlayback { r#gen, reply, .. }) => {
                assert_eq!(r#gen, expected_gen, "StartPlayback generation");
                reply
            }
            _ => panic!("expected StartPlayback on pump channel"),
        }
    }

    #[cfg(target_os = "linux")]
    fn custom_commands(
        handler: impl Fn(CaptureCommand) + Send + 'static,
    ) -> crate::audio::CommandSender {
        ::pipewire::init();
        let (sender, receiver) = ::pipewire::channel::channel::<CaptureCommand>();
        std::thread::Builder::new()
            .name("test-custom-capture".into())
            .spawn(move || {
                let mainloop =
                    ::pipewire::main_loop::MainLoopRc::new(None).expect("fake backend mainloop");
                let _attached = receiver.attach(mainloop.loop_(), handler);
                mainloop.run();
            })
            .expect("fake backend thread");
        crate::audio::CommandSender::PipeWire(crate::audio::pipewire::CommandSender::from_commands(
            sender,
        ))
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn start_and_stop_playback_stream_sends_active_true_and_false() {
        let (commands, log, mut active_rx) = recording_commands_notifying(true, true);
        let reset = Arc::new(TestAtomicBool::new(false));
        let mut rig = test_rig(reset);
        let (initial_capture, _initial_resolved) = fake_capture_route_keep();
        rig.capture = Some(initial_capture);
        let runtime = test_runtime(commands, Some(rig));
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        runtime.attach_session_hardware(&tx, ConnId(1), OpId(1), loopback_connection().await);
        let op = OpId(2);
        runtime.start_playback_stream(&tx, op, Epoch::new(1).expect("epoch"));
        let started = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("playback start in time")
            .expect("coordinator event");
        match started {
            CoordinatorInput::Desktop(DesktopEvent::PlaybackStreamStarted { op: got, result }) => {
                assert_eq!(got, op);
                assert_eq!(result, Ok(()), "playback stream start result");
            }
            _other => panic!("expected PlaybackStreamStarted"),
        }
        assert!(
            tokio::time::timeout(Duration::from_secs(5), active_rx.recv())
                .await
                .expect("active in time")
                .expect("active notification")
        );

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
        assert_eq!(lock(&log).as_slice(), &[true]);
        assert!(lock(&runtime.rig).is_none());

        runtime.stop_playback_stream();
        assert!(
            !tokio::time::timeout(Duration::from_secs(5), active_rx.recv())
                .await
                .expect("active in time")
                .expect("active notification")
        );
        assert_eq!(lock(&log).as_slice(), &[true, false]);
    }

    #[tokio::test]
    async fn playback_start_without_capture_fails_route_conflict() {
        let (commands, log) = recording_commands(true);
        let reset = Arc::new(TestAtomicBool::new(false));
        let runtime = test_runtime(commands, Some(test_rig(reset)));
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        runtime.attach_session_hardware(&tx, ConnId(1), OpId(1), loopback_connection().await);
        let op = OpId(2);
        runtime.start_playback_stream(&tx, op, Epoch::new(1).expect("epoch"));
        let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("playback event in time")
            .expect("coordinator event");
        match event {
            CoordinatorInput::Desktop(DesktopEvent::PlaybackStreamStarted { op: got, result }) => {
                assert_eq!(got, op);
                assert_eq!(result, Err(Code::RouteConflict));
            }
            _other => panic!("expected PlaybackStreamStarted"),
        }
        assert!(lock(&log).is_empty(), "no capture activation on refusal");
    }

    #[tokio::test]
    async fn playback_start_rolls_back_when_active_returns_false() {
        let (commands, log) = recording_commands_answering(true, false);
        let reset = Arc::new(TestAtomicBool::new(false));
        let mut rig = test_rig(reset);
        let (initial_capture, _initial_resolved) = fake_capture_route_keep();
        rig.capture = Some(initial_capture);
        let runtime = test_runtime(commands, Some(rig));
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        runtime.attach_session_hardware(&tx, ConnId(1), OpId(1), loopback_connection().await);
        let op = OpId(2);
        runtime.start_playback_stream(&tx, op, Epoch::new(1).expect("epoch"));
        let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("playback event in time")
            .expect("coordinator event");
        match event {
            CoordinatorInput::Desktop(DesktopEvent::PlaybackStreamStarted { op: got, result }) => {
                assert_eq!(got, op);
                assert_eq!(result, Err(Code::RouteConflict));
            }
            _other => panic!("expected PlaybackStreamStarted"),
        }
        assert_eq!(lock(&log).as_slice(), &[true]);
    }

    #[tokio::test]
    async fn mic_start_without_pump_reports_busy() {
        let runtime = test_runtime(fake_commands(), None);
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let op = OpId(7);
        runtime.start_mic_stream(&tx, op, OpId(99), Epoch::new(1).expect("epoch"));
        let event = rx.try_recv().expect("immediate busy event");
        match event {
            CoordinatorInput::Desktop(DesktopEvent::MicStreamStarted { op: got, result }) => {
                assert_eq!(got, op);
                assert_eq!(result, Err(Code::Busy));
            }
            _other => panic!("expected MicStreamStarted"),
        }
    }

    #[test]
    fn active_sequencer_rejects_stale_and_cancelled_across_iterations() {
        let mut seq = ActiveSequencer::new();
        for round in 1u64..6 {
            let base = round * 10;
            assert_eq!(seq.admit(&CommandTicket::new(base)), ActiveAdmit::Apply);
            assert_eq!(seq.admit(&CommandTicket::new(base)), ActiveAdmit::Stale);
            assert_eq!(seq.admit(&CommandTicket::new(base - 1)), ActiveAdmit::Stale);
            let cancelled = CommandTicket::new(base + 5);
            cancelled.cancel();
            assert_eq!(seq.admit(&cancelled), ActiveAdmit::Cancelled);
            assert_eq!(seq.admit(&CommandTicket::new(base + 2)), ActiveAdmit::Apply);
            assert_eq!(seq.admit(&CommandTicket::new(base + 2)), ActiveAdmit::Stale);
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(start_paused = true)]
    async fn timed_out_capture_command_cancels_ticket_and_backend_skips_it() {
        use std::sync::mpsc as std_mpsc;
        ::pipewire::init();
        let (sender, receiver) = ::pipewire::channel::channel::<CaptureCommand>();
        let (ticket_tx, mut ticket_rx) = mpsc::unbounded_channel();
        let (gate_tx, gate_rx) = std_mpsc::channel::<()>();
        let gate_rx = std::cell::RefCell::new(gate_rx);
        let (done_tx, mut done_rx) = mpsc::unbounded_channel::<&'static str>();
        let executed = Arc::new(TestAtomicBool::new(false));
        let executed_in_backend = executed.clone();
        let answer = move |(ticket, operation, _permit): CaptureCommand| {
            let _ = ticket_tx.send(ticket.clone());
            let _ = gate_rx.borrow().recv();
            if ticket.is_cancelled() {
                let _ = done_tx.send("skipped");
            } else {
                executed_in_backend.store(true, Ordering::Release);
                if let CaptureOperation::Route(_, reply) = operation {
                    let _ = reply.send(None);
                }
                let _ = done_tx.send("executed");
            }
        };
        std::thread::Builder::new()
            .name("test-gated-capture".into())
            .spawn(move || {
                let mainloop =
                    ::pipewire::main_loop::MainLoopRc::new(None).expect("fake backend mainloop");
                let _attached = receiver.attach(mainloop.loop_(), answer);
                mainloop.run();
            })
            .expect("fake backend thread");
        let commands = crate::audio::CommandSender::PipeWire(
            crate::audio::pipewire::CommandSender::from_commands(sender),
        );
        let control = ActiveControl {
            gate: Arc::new(Mutex::new(ActiveGate::default())),
            commands: Arc::new(commands),
            command_slots: Arc::new(tokio::sync::Semaphore::new(8)),
            backend_closed: Arc::new(AtomicBool::new(false)),
        };
        let route = core_route(&StateRoute::Mirror { name: None });
        let command = control.route_command_if_gen(0, route);
        let advance = async {
            tokio::task::yield_now().await;
            tokio::time::advance(Duration::from_secs(4)).await;
        };
        let (result, ()) = tokio::join!(command, advance);
        assert!(
            matches!(result, RouteCommandOutcome::TimedOut),
            "timed out route command returns TimedOut"
        );
        let ticket = ticket_rx.recv().await.expect("backend received ticket");
        assert!(ticket.is_cancelled(), "timeout must cancel the ticket");
        gate_tx.send(()).expect("open backend gate");
        let outcome = done_rx.recv().await.expect("backend decision");
        assert_eq!(outcome, "skipped");
        assert!(!executed.load(Ordering::Acquire));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn await_in_flight_release_waits_for_release_task() {
        use std::sync::mpsc as std_mpsc;
        ::pipewire::init();
        let (sender, receiver) = ::pipewire::channel::channel::<CaptureCommand>();
        let (got_tx, mut got_rx) = mpsc::unbounded_channel::<()>();
        let (gate_tx, gate_rx) = std_mpsc::channel::<()>();
        let gate_rx = std::cell::RefCell::new(gate_rx);
        let answer = move |(ticket, operation, _permit): CaptureCommand| {
            if ticket.is_cancelled() {
                return;
            }
            let _ = got_tx.send(());
            let _ = gate_rx.borrow().recv();
            if let CaptureOperation::Active(_, reply) = operation {
                let _ = reply.send(true);
            }
        };
        std::thread::Builder::new()
            .name("test-release-capture".into())
            .spawn(move || {
                let mainloop =
                    ::pipewire::main_loop::MainLoopRc::new(None).expect("fake backend mainloop");
                let _attached = receiver.attach(mainloop.loop_(), answer);
                mainloop.run();
            })
            .expect("fake backend thread");
        let commands = crate::audio::CommandSender::PipeWire(
            crate::audio::pipewire::CommandSender::from_commands(sender),
        );
        let runtime = test_runtime(commands, None);
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        runtime.release_session_hardware(&tx, OpId(9), false);
        got_rx
            .recv()
            .await
            .expect("release command reached backend");
        let waiter = runtime.clone();
        let (started_tx, started_rx) = oneshot::channel();
        let wait_task = tokio::spawn(async move {
            let _ = started_tx.send(());
            waiter.await_in_flight_release().await;
        });
        started_rx.await.expect("waiter started");
        assert!(
            !wait_task.is_finished(),
            "await must wait for the in-flight release task"
        );
        gate_tx.send(()).expect("open backend gate");
        tokio::time::timeout(Duration::from_secs(5), wait_task)
            .await
            .expect("release wait finished")
            .expect("wait task");
        let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("release event in time")
            .expect("coordinator event");
        match event {
            CoordinatorInput::Desktop(DesktopEvent::AudioHardwareReleased { session_op }) => {
                assert_eq!(session_op, OpId(9));
            }
            _other => panic!("expected AudioHardwareReleased"),
        }
    }

    #[tokio::test]
    async fn stale_retire_voice_worker_does_not_stop_newer_mic_session() {
        let (commands, _log) = recording_commands(false);
        let (runtime, mut pump_rx) = runtime_with_fake_pump(commands, None);
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let build_epoch = runtime.begin_worker_build(OpId(5));
        let worker =
            crate::audio::voice::Worker::try_new(omamic_core::protocol::VoiceSettings::default())
                .expect("worker");
        complete_worker_build(&runtime.workers, &tx, build_epoch, OpId(5), Ok(worker));
        let _ready = rx.try_recv().expect("worker ready event");

        runtime.retire_voice_worker(OpId(3));
        match pump_rx.try_recv().expect("stale retire forwarded to pump") {
            MediaPumpCmd::RetireVoiceWorker { op } => assert_eq!(op, OpId(3)),
            _ => panic!("expected RetireVoiceWorker op3"),
        }
        assert!(
            lock(&runtime.workers).pending.contains_key(&OpId(5)),
            "stale retire must not remove the newer pending worker"
        );

        runtime.retire_voice_worker(OpId(5));
        match pump_rx.try_recv().expect("exact retire forwarded to pump") {
            MediaPumpCmd::RetireVoiceWorker { op } => assert_eq!(op, OpId(5)),
            _ => panic!("expected RetireVoiceWorker op5"),
        }
        assert!(
            lock(&runtime.workers).pending.is_empty(),
            "exact retire must remove pending worker"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn delayed_start_playback_cannot_overtake_stop_playback_active_false() {
        let (commands, log, mut active_rx) = recording_commands_notifying(true, true);
        let reset = Arc::new(TestAtomicBool::new(false));
        let mut rig = test_rig(reset);
        let (initial_capture, _initial_resolved) = fake_capture_route_keep();
        rig.capture = Some(initial_capture);
        let runtime = test_runtime(commands, Some(rig));
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        runtime.attach_session_hardware(&tx, ConnId(1), OpId(1), loopback_connection().await);

        let op = OpId(2);
        runtime.start_playback_stream(&tx, op, Epoch::new(1).expect("epoch"));
        runtime.stop_playback_stream();

        let event = rx.recv().await.expect("coordinator event");
        match event {
            CoordinatorInput::Desktop(DesktopEvent::PlaybackStreamStarted { op: got, result }) => {
                assert_eq!(got, op);
                assert_eq!(result, Err(Code::Busy));
            }
            _other => panic!("expected PlaybackStreamStarted Busy"),
        }
        let active = active_rx.recv().await.expect("active notification");
        assert!(!active, "stop must enqueue Active(false)");
        let barrier = runtime.active_control().inventory_command().await;
        assert!(matches!(barrier, CommandOutcome::Replied(Ok(_))));
        assert_eq!(
            lock(&log).as_slice(),
            &[false],
            "delayed start must never send Active(true) after stop"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn backend_closed_short_circuits_capture_command_and_release_without_timeout() {
        let (commands, log) = recording_commands(true);
        let runtime = test_runtime(commands, None);
        runtime.backend_closed.store(true, Ordering::Release);
        let began = tokio::time::Instant::now();
        assert!(matches!(
            runtime.active_control().inventory_command().await,
            CommandOutcome::Closed
        ));
        assert_eq!(began.elapsed(), Duration::ZERO);

        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        runtime.release_session_hardware(&tx, OpId(9), false);
        tokio::time::timeout(Duration::from_secs(5), runtime.await_in_flight_release())
            .await
            .expect("release completes without timeout");
        assert_eq!(began.elapsed(), Duration::ZERO);
        match rx.try_recv().expect("release event") {
            CoordinatorInput::Desktop(DesktopEvent::AudioHardwareReleased { session_op }) => {
                assert_eq!(session_op, OpId(9));
            }
            _other => panic!("expected AudioHardwareReleased"),
        }
        assert!(
            lock(&log).is_empty(),
            "closed backend must skip Active(false) entirely"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn route_open_cancelled_after_open_keeps_previous_capture() {
        use std::sync::mpsc as std_mpsc;
        ::pipewire::init();
        let (sender, receiver) = ::pipewire::channel::channel::<CaptureCommand>();
        let (opened_tx, mut opened_rx) = mpsc::unbounded_channel::<()>();
        let (gate_tx, gate_rx) = std_mpsc::channel::<()>();
        let gate_rx = std::cell::RefCell::new(gate_rx);
        let (done_tx, mut done_rx) = mpsc::unbounded_channel::<()>();
        let kept = std::cell::RefCell::new(Vec::new());
        let swapped = Arc::new(TestAtomicBool::new(false));
        let swapped_backend = swapped.clone();
        let answer = move |(ticket, operation, _permit): CaptureCommand| {
            if let CaptureOperation::Route(_, reply) = operation {
                let _ = opened_tx.send(());
                let _ = gate_rx.borrow().recv();
                if route_reply_open(&ticket, &reply) {
                    let (route, sender) = fake_capture_route_keep();
                    kept.borrow_mut().push(sender);
                    if reply.send(Some(route)).is_ok() {
                        swapped_backend.store(true, Ordering::Release);
                    }
                }
                let _ = done_tx.send(());
            }
        };
        std::thread::Builder::new()
            .name("test-route-capture".into())
            .spawn(move || {
                let mainloop =
                    ::pipewire::main_loop::MainLoopRc::new(None).expect("fake backend mainloop");
                let _attached = receiver.attach(mainloop.loop_(), answer);
                mainloop.run();
            })
            .expect("fake backend thread");
        let commands = crate::audio::CommandSender::PipeWire(
            crate::audio::pipewire::CommandSender::from_commands(sender),
        );
        let control = ActiveControl {
            gate: Arc::new(Mutex::new(ActiveGate::default())),
            commands: Arc::new(commands),
            command_slots: Arc::new(tokio::sync::Semaphore::new(8)),
            backend_closed: Arc::new(AtomicBool::new(false)),
        };
        let route = core_route(&StateRoute::Mirror { name: None });
        let command = control.route_command_if_gen(0, route);
        tokio::pin!(command);
        tokio::select! {
            _ = opened_rx.recv() => {}
            _ = &mut command => panic!("route command completed before timeout"),
        }
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(4)).await;
        let result = tokio::time::timeout(Duration::from_secs(1), &mut command)
            .await
            .expect("route command timed out");
        assert!(matches!(result, RouteCommandOutcome::TimedOut));
        gate_tx.send(()).expect("open backend gate");
        done_rx.recv().await.expect("backend finished");
        assert!(
            !swapped.load(Ordering::Acquire),
            "cancelled route must not replace the previous capture"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn stale_stop_playback_cannot_deactivate_newer_start_playback() {
        {
            let (commands, log, _active_rx) = recording_commands_notifying(true, true);
            let control = ActiveControl {
                gate: Arc::new(Mutex::new(ActiveGate::default())),
                commands: Arc::new(commands),
                command_slots: Arc::new(tokio::sync::Semaphore::new(8)),
                backend_closed: Arc::new(AtomicBool::new(false)),
            };
            let stale_stop_gen = control.bump_playback_gen();
            let start_gen = control.bump_playback_gen();
            let deadline = tokio::time::Instant::now() + CAPTURE_COMMAND_TIMEOUT;
            let started = control
                .enqueue_active_if_gen(start_gen, true, deadline)
                .await;
            let ActiveEnqueue::Sent { reply, .. } = started else {
                panic!("fresh start must be enqueued");
            };
            assert!(reply.await.expect("active reply"));
            assert_eq!(lock(&log).as_slice(), &[true]);
            let superseded = control
                .enqueue_active_if_gen(
                    stale_stop_gen,
                    false,
                    tokio::time::Instant::now() + CAPTURE_COMMAND_TIMEOUT,
                )
                .await;
            assert!(
                matches!(superseded, ActiveEnqueue::Superseded),
                "stale stop must be superseded by newer generation"
            );
            assert_eq!(
                lock(&log).as_slice(),
                &[true],
                "stale stop must not send Active(false)"
            );
        }

        let (commands, log, mut active_rx) = recording_commands_notifying(true, true);
        let reset = Arc::new(TestAtomicBool::new(false));
        let mut rig = test_rig(reset);
        let (capture, _keep) = fake_capture_route_keep();
        rig.capture = Some(capture);
        let runtime = test_runtime(commands, Some(rig));
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        runtime.attach_session_hardware(&tx, ConnId(1), OpId(1), loopback_connection().await);
        let control = runtime.active_control();
        let stale_stop_gen = control.bump_playback_gen();
        let op = OpId(2);
        runtime.start_playback_stream(&tx, op, Epoch::new(1).expect("epoch"));
        let event = rx.recv().await.expect("playback event");
        match event {
            CoordinatorInput::Desktop(DesktopEvent::PlaybackStreamStarted { op: got, result }) => {
                assert_eq!(got, op);
                assert_eq!(result, Ok(()));
            }
            _other => panic!("expected PlaybackStreamStarted Ok"),
        }
        assert!(active_rx.recv().await.expect("active notification"));
        let superseded = control
            .enqueue_active_if_gen(
                stale_stop_gen,
                false,
                tokio::time::Instant::now() + CAPTURE_COMMAND_TIMEOUT,
            )
            .await;
        assert!(
            matches!(superseded, ActiveEnqueue::Superseded),
            "stale runtime stop must be superseded"
        );
        let barrier = runtime.active_control().inventory_command().await;
        assert!(matches!(barrier, CommandOutcome::Replied(Ok(_))));
        assert_eq!(
            lock(&log).as_slice(),
            &[true],
            "stale stop must not deactivate the newer playback stream"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn stale_start_playback_task_cannot_stop_newer_stream() {
        let (commands, log, mut active_rx) = recording_commands_notifying(true, true);
        let (runtime, mut pump_rx) = runtime_with_fake_pump(commands, None);
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let op1 = OpId(2);
        let op2 = OpId(3);
        runtime.start_playback_stream(&tx, op1, Epoch::new(1).expect("epoch"));
        let reply1 = expect_start_playback(&mut pump_rx, 1).await;

        runtime.stop_playback_stream();
        runtime.start_playback_stream(&tx, op2, Epoch::new(2).expect("epoch"));
        match pump_rx.recv().await {
            Some(MediaPumpCmd::StopPlayback { r#gen }) => assert_eq!(r#gen, 2),
            _ => panic!("expected StopPlayback gen 2"),
        }
        let reply2 = expect_start_playback(&mut pump_rx, 3).await;
        reply2.send(Ok(())).expect("pump ack Start #2");
        let event2 = rx.recv().await.expect("playback event for op2");
        match event2 {
            CoordinatorInput::Desktop(DesktopEvent::PlaybackStreamStarted { op, result }) => {
                assert_eq!(op, op2);
                assert_eq!(result, Ok(()));
            }
            _other => panic!("expected PlaybackStreamStarted Ok for op2"),
        }
        assert!(active_rx.recv().await.expect("active notification"));

        reply1.send(Ok(())).expect("pump ack Start #1");
        let event1 = rx.recv().await.expect("playback event for op1");
        match event1 {
            CoordinatorInput::Desktop(DesktopEvent::PlaybackStreamStarted { op, result }) => {
                assert_eq!(op, op1);
                assert_eq!(result, Err(Code::Busy));
            }
            _other => panic!("expected PlaybackStreamStarted Busy for op1"),
        }
        let barrier = runtime.active_control().inventory_command().await;
        assert!(matches!(barrier, CommandOutcome::Replied(Ok(_))));
        assert!(
            matches!(pump_rx.try_recv(), Err(mpsc::error::TryRecvError::Empty)),
            "stale start task must not send StopPlayback"
        );
        assert_eq!(
            lock(&log).as_slice(),
            &[true],
            "stale start task must not send Active(false)"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn activation_timeout_reconciles_with_fenced_deactivate() {
        let (active_tx, mut active_rx) =
            mpsc::unbounded_channel::<(CommandTicket, bool, oneshot::Sender<bool>)>();
        let commands =
            custom_commands(
                move |(ticket, operation, _permit): CaptureCommand| match operation {
                    CaptureOperation::Active(active, reply) => {
                        if !ticket.is_cancelled() {
                            let _ = active_tx.send((ticket, active, reply));
                        }
                    }
                    CaptureOperation::Inventory(reply) => {
                        let _ = reply.send(Ok(vec![]));
                    }
                    CaptureOperation::Route(_, reply) => {
                        let _ = reply.send(None);
                    }
                },
            );
        let (runtime, mut pump_rx) = runtime_with_fake_pump(commands, None);
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let op = OpId(2);
        runtime.start_playback_stream(&tx, op, Epoch::new(1).expect("epoch"));
        let start_reply = expect_start_playback(&mut pump_rx, 1).await;
        start_reply.send(Ok(())).expect("StartPlayback ack");
        let (ticket1, active1, reply1) = active_rx.recv().await.expect("Active(true)");
        assert!(active1);
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(4)).await;
        tokio::time::resume();
        let event = rx.recv().await.expect("playback event");
        match event {
            CoordinatorInput::Desktop(DesktopEvent::PlaybackStreamStarted { op: got, result }) => {
                assert_eq!(got, op);
                assert_eq!(result, Err(Code::RouteConflict));
            }
            _other => panic!("expected PlaybackStreamStarted RouteConflict"),
        }
        match pump_rx.recv().await {
            Some(MediaPumpCmd::StopPlayback { r#gen }) => assert_eq!(r#gen, 2),
            _ => panic!("expected StopPlayback cleanup"),
        }
        let (ticket2, active2, reply2) = active_rx.recv().await.expect("Active(false)");
        assert!(!active2, "timeout cleanup must enqueue Active(false)");
        assert!(
            ticket1.is_cancelled(),
            "timed-out Active(true) ticket must be cancelled"
        );
        assert!(
            ticket2.seq > ticket1.seq,
            "cleanup deactivate must be fenced after Active(true)"
        );
        drop(reply2);
        drop(reply1);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn route_timeout_restores_last_committed_route() {
        let (route_tx, mut route_rx) =
            mpsc::unbounded_channel::<(Route, oneshot::Sender<Option<CaptureRoute>>)>();
        let commands =
            custom_commands(
                move |(ticket, operation, _permit): CaptureCommand| match operation {
                    CaptureOperation::Route(route, reply) => {
                        if !ticket.is_cancelled() {
                            let _ = route_tx.send((route, reply));
                        }
                    }
                    CaptureOperation::Active(_, reply) => {
                        let _ = reply.send(false);
                    }
                    CaptureOperation::Inventory(reply) => {
                        let _ = reply.send(Ok(vec![]));
                    }
                },
            );
        let reset = Arc::new(TestAtomicBool::new(false));
        let runtime = test_runtime(commands, Some(test_rig(reset)));
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let op = OpId(7);
        runtime.open_route(
            &tx,
            op,
            StateRoute::Mirror {
                name: Some(EndpointText::new("B").expect("route B")),
            },
        );
        let (first_route, first_reply) = route_rx.recv().await.expect("route B command");
        assert_eq!(
            first_route,
            Route::Mirror {
                name: Some("B".to_string())
            }
        );
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(4)).await;
        tokio::time::resume();
        let (restored_route, restored_reply) =
            route_rx.recv().await.expect("restored route command");
        assert_eq!(
            restored_route,
            Route::Mirror { name: None },
            "timeout must restore the last committed route first"
        );
        assert!(
            rx.try_recv().is_err(),
            "RouteOpened must not be emitted before restore command"
        );
        let (capture, _keep) = fake_capture_route_keep();
        assert!(
            restored_reply.send(Some(capture)).is_ok(),
            "route restore reply"
        );
        drop(first_reply);
        let event = rx.recv().await.expect("route opened event");
        match event {
            CoordinatorInput::Desktop(DesktopEvent::RouteOpened {
                op: got,
                result: Err(Code::RouteConflict),
            }) => assert_eq!(got, op),
            _other => panic!("expected RouteOpened RouteConflict"),
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn stale_session_route_timeout_restore_cannot_clobber_newer_session() {
        let (route_tx, mut route_rx) =
            mpsc::unbounded_channel::<(Route, oneshot::Sender<Option<CaptureRoute>>)>();
        let routes = Arc::new(Mutex::new(Vec::<Route>::new()));
        let routes_in_backend = routes.clone();
        let kept = std::cell::RefCell::new(Vec::<watch::Sender<Option<String>>>::new());
        let commands =
            custom_commands(
                move |(ticket, operation, _permit): CaptureCommand| match operation {
                    CaptureOperation::Route(route, reply) => {
                        lock(&routes_in_backend).push(route.clone());
                        if !route_reply_open(&ticket, &reply) {
                            return;
                        }
                        if route
                            == (Route::Mirror {
                                name: Some("A".to_string()),
                            })
                        {
                            let _ = route_tx.send((route, reply));
                        } else {
                            let id = match &route {
                                Route::Mirror { name: Some(name) } => format!("capture-{name}"),
                                Route::Mirror { name: None } => "capture-O".to_string(),
                            };
                            let (capture, sender) = fake_capture_route_named(&id);
                            kept.borrow_mut().push(sender);
                            let _ = reply.send(Some(capture));
                        }
                    }
                    CaptureOperation::Active(_, reply) => {
                        let _ = reply.send(false);
                    }
                    CaptureOperation::Inventory(reply) => {
                        let _ = reply.send(Ok(vec![]));
                    }
                },
            );
        let reset = Arc::new(TestAtomicBool::new(false));
        let runtime = test_runtime(commands, Some(test_rig(reset)));
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();

        let route_a_op = OpId(10);
        runtime.open_route(
            &tx,
            route_a_op,
            StateRoute::Mirror {
                name: Some(EndpointText::new("A").expect("route A")),
            },
        );
        let (_held_a_route, _held_a_reply) = route_rx.recv().await.expect("route A command");
        assert_eq!(
            lock(&routes).as_slice(),
            &[Route::Mirror {
                name: Some("A".to_string())
            }]
        );

        let session_a = OpId(11);
        runtime.release_session_hardware(&tx, session_a, false);
        runtime.await_in_flight_release().await;
        match rx.recv().await.expect("release A event") {
            CoordinatorInput::Desktop(DesktopEvent::AudioHardwareReleased { session_op }) => {
                assert_eq!(session_op, session_a);
            }
            _other => panic!("expected AudioHardwareReleased for session A"),
        }

        let control = runtime.active_control();
        control.bump_generations();
        let _ = control.bump_route_gen();
        control.set_session_op(Some(OpId(12)));
        let _rig_b = lock(&runtime.rig).take();
        let (handle_b, mut pump_b_rx) = MediaPumpHandle::test_channel();
        *lock(&runtime.pump) = Some(handle_b);
        runtime.open_route(
            &tx,
            OpId(13),
            StateRoute::Mirror {
                name: Some(EndpointText::new("B").expect("route B")),
            },
        );
        match rx.recv().await.expect("route B opened event") {
            CoordinatorInput::Desktop(DesktopEvent::RouteOpened { op, result }) => {
                assert_eq!(op, OpId(13));
                assert_eq!(result, Ok(()), "session B route open succeeds");
            }
            _other => panic!("expected RouteOpened Ok for session B"),
        }
        let capture_b = match pump_b_rx.recv().await.expect("pump B route install") {
            MediaPumpCmd::SetCaptureRoute(Some(capture)) => capture,
            _other => panic!("expected SetCaptureRoute on pump B"),
        };
        assert_eq!(
            (*capture_b.resolved.borrow()).as_deref(),
            Some("capture-B"),
            "pump B captures route B"
        );
        let resolved_b = runtime.resolved_watch().expect("resolved watch");
        assert_eq!(
            (*resolved_b.borrow()).as_deref(),
            Some("capture-B"),
            "resolved watch publishes route B"
        );
        assert_eq!(
            *lock(&runtime.last_committed_route),
            Route::Mirror {
                name: Some("B".to_string())
            }
        );

        let routes_before_stale_timeout = lock(&routes).clone();
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(4)).await;
        tokio::time::resume();
        match rx.recv().await.expect("route A timeout event") {
            CoordinatorInput::Desktop(DesktopEvent::RouteOpened { op, result }) => {
                assert_eq!(op, route_a_op);
                assert_eq!(result, Err(Code::RouteConflict));
            }
            _other => panic!("expected RouteOpened conflict for session A"),
        }
        assert_eq!(
            *lock(&routes),
            routes_before_stale_timeout,
            "stale session A timeout must not send another route command"
        );
        assert!(
            matches!(pump_b_rx.try_recv(), Err(mpsc::error::TryRecvError::Empty)),
            "stale session A timeout must not replace pump B's capture"
        );
        let resolved_after = runtime.resolved_watch().expect("resolved watch");
        assert_eq!(
            (*resolved_after.borrow()).as_deref(),
            Some("capture-B"),
            "resolved watch must still point at route B"
        );
        assert_eq!(
            *lock(&runtime.last_committed_route),
            Route::Mirror {
                name: Some("B".to_string())
            },
            "last_committed_route must remain route B"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn duplicate_force_release_does_not_invalidate_in_flight_deactivate() {
        let (active_tx, mut active_rx) =
            mpsc::unbounded_channel::<(CommandTicket, bool, oneshot::Sender<bool>)>();
        let commands =
            custom_commands(
                move |(ticket, operation, _permit): CaptureCommand| match operation {
                    CaptureOperation::Active(active, reply) => {
                        if !ticket.is_cancelled() {
                            let _ = active_tx.send((ticket, active, reply));
                        }
                    }
                    CaptureOperation::Inventory(reply) => {
                        let _ = reply.send(Ok(vec![]));
                    }
                    CaptureOperation::Route(_, reply) => {
                        let _ = reply.send(None);
                    }
                },
            );
        let runtime = test_runtime(commands, None);
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let session_op = OpId(9);
        runtime.release_session_hardware(&tx, session_op, false);
        let playback_gen = runtime.active_control().current_playback_gen();
        runtime.release_session_hardware(&tx, session_op, true);
        assert_eq!(
            runtime.active_control().current_playback_gen(),
            playback_gen,
            "duplicate ForceReset must not bump playback_gen again"
        );
        let (ticket, active, reply) =
            tokio::time::timeout(Duration::from_secs(5), active_rx.recv())
                .await
                .expect("in-flight deactivate must still be delivered")
                .expect("Active(false) command");
        assert!(!active, "release deactivates capture");
        assert!(
            !ticket.is_cancelled(),
            "duplicate force release must not cancel in-flight Active(false)"
        );
        let mut seq = ActiveSequencer::new();
        assert_eq!(
            seq.admit(&ticket),
            ActiveAdmit::Apply,
            "Active(false) must not be superseded"
        );
        let _ = reply.send(false);
        runtime.await_in_flight_release().await;
        match rx.recv().await.expect("release event") {
            CoordinatorInput::Desktop(DesktopEvent::AudioHardwareReleased { session_op: got }) => {
                assert_eq!(got, session_op);
            }
            _other => panic!("expected AudioHardwareReleased"),
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn superseded_open_route_tracks_dirty_across_playback_and_clean_overwrite() {
        type RouteRequest = (CommandTicket, oneshot::Sender<Option<CaptureRoute>>);
        let make_commands = || {
            let (route_tx, route_rx) = mpsc::unbounded_channel::<RouteRequest>();
            let commands = custom_commands(move |(ticket, operation, _permit): CaptureCommand| {
                if ticket.is_cancelled() {
                    return;
                }
                match operation {
                    CaptureOperation::Active(_, reply) => {
                        let _ = reply.send(false);
                    }
                    CaptureOperation::Inventory(reply) => {
                        let _ = reply.send(Ok(vec![]));
                    }
                    CaptureOperation::Route(_, reply) => {
                        let _ = route_tx.send((ticket, reply));
                    }
                }
            });
            (commands, route_rx)
        };

        {
            let (commands, mut route_rx) = make_commands();
            let reset = Arc::new(TestAtomicBool::new(false));
            let runtime = test_runtime(commands, Some(test_rig(reset)));
            let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
            let op_a = OpId(10);
            runtime.open_route(
                &tx,
                op_a,
                StateRoute::Mirror {
                    name: Some(EndpointText::new("A").expect("route A")),
                },
            );
            let (ticket_a, reply_a) = route_rx.recv().await.expect("route A command");
            assert_eq!(ticket_a.seq, 1);
            let control = runtime.active_control();
            assert!(
                control.is_route_dirty(),
                "route is dirty before any reply is handled"
            );

            runtime.release_session_hardware(&tx, OpId(11), false);
            let (ticket_restore, reply_restore) =
                route_rx.recv().await.expect("release restore command");
            assert!(ticket_restore.seq > ticket_a.seq);
            let (capture, _keep) = fake_capture_route_keep();
            assert!(
                reply_restore.send(Some(capture)).is_ok(),
                "restore route reply"
            );
            match tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("release event in time")
                .expect("coordinator event")
            {
                CoordinatorInput::Desktop(DesktopEvent::AudioHardwareReleased { session_op }) => {
                    assert_eq!(session_op, OpId(11))
                }
                _other => panic!("expected AudioHardwareReleased"),
            }
            assert!(
                !control.is_route_dirty(),
                "clean restore supersedes the earlier unconfirmed route"
            );

            let (capture_a, _keep_a) = fake_capture_route_keep();
            assert!(reply_a.send(Some(capture_a)).is_ok(), "stale route A reply");
            match tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("route A event in time")
                .expect("coordinator event")
            {
                CoordinatorInput::Desktop(DesktopEvent::RouteOpened {
                    op,
                    result: Err(Code::RouteConflict),
                }) => assert_eq!(op, op_a),
                _other => panic!("expected RouteOpened conflict for stale route A"),
            }
            assert!(
                !control.is_route_dirty(),
                "stale route task must not re-dirty the clean restore"
            );
        }

        {
            let (commands, mut route_rx) = make_commands();
            let reset = Arc::new(TestAtomicBool::new(false));
            let runtime = test_runtime(commands, Some(test_rig(reset)));
            let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
            let control = runtime.active_control();
            control.set_session_op(Some(OpId(1)));
            let op_a = OpId(20);
            runtime.open_route(
                &tx,
                op_a,
                StateRoute::Mirror {
                    name: Some(EndpointText::new("A").expect("route A")),
                },
            );
            let (ticket_a, reply_a) = route_rx.recv().await.expect("route A command");
            assert_eq!(ticket_a.seq, 1);
            assert!(control.is_route_dirty());

            runtime.start_playback_stream(&tx, OpId(2), Epoch::new(1).expect("epoch"));
            match tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("playback event in time")
                .expect("coordinator event")
            {
                CoordinatorInput::Desktop(DesktopEvent::PlaybackStreamStarted {
                    op,
                    result: Err(Code::Busy),
                }) => assert_eq!(op, OpId(2)),
                _other => panic!("expected PlaybackStreamStarted Busy without pump"),
            }

            let (capture_a, _keep_a) = fake_capture_route_keep();
            assert!(
                reply_a.send(Some(capture_a)).is_ok(),
                "superseded route A reply"
            );
            match tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("route A event in time")
                .expect("coordinator event")
            {
                CoordinatorInput::Desktop(DesktopEvent::RouteOpened {
                    op,
                    result: Err(Code::RouteConflict),
                }) => assert_eq!(op, op_a),
                _other => panic!("expected RouteOpened conflict for superseded route A"),
            }
            assert!(
                control.is_route_dirty(),
                "superseded route stays dirty across playback while session is attached"
            );

            let op_b = OpId(21);
            runtime.open_route(
                &tx,
                op_b,
                StateRoute::Mirror {
                    name: Some(EndpointText::new("B").expect("route B")),
                },
            );
            let (ticket_b, reply_b) = route_rx.recv().await.expect("route B command");
            assert_eq!(ticket_b.seq, 2);
            let (capture_b, _keep_b) = fake_capture_route_keep();
            assert!(reply_b.send(Some(capture_b)).is_ok(), "route B reply");
            match tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("route B event in time")
                .expect("coordinator event")
            {
                CoordinatorInput::Desktop(DesktopEvent::RouteOpened { op, result: Ok(()) }) => {
                    assert_eq!(op, op_b)
                }
                _other => panic!("expected RouteOpened Ok for route B"),
            }
            assert!(
                !control.is_route_dirty(),
                "clean newer route install confirms all older routes"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn shutdown_escalation_aborts_in_flight_dirty_restore_and_forces_non_forced_release() {
        type RouteRequest = (CommandTicket, oneshot::Sender<Option<CaptureRoute>>);
        let (route_tx, mut route_rx) = mpsc::unbounded_channel::<RouteRequest>();
        let commands = custom_commands(move |(ticket, operation, _permit): CaptureCommand| {
            if ticket.is_cancelled() {
                return;
            }
            match operation {
                CaptureOperation::Active(_, reply) => {
                    let _ = reply.send(false);
                }
                CaptureOperation::Inventory(reply) => {
                    let _ = reply.send(Ok(vec![]));
                }
                CaptureOperation::Route(_, reply) => {
                    let _ = route_tx.send((ticket, reply));
                }
            }
        });
        let reset = Arc::new(TestAtomicBool::new(false));
        let runtime = test_runtime(commands, Some(test_rig(reset)));
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let control = runtime.active_control();
        let route_gen = control.current_route_gen();
        let opener = {
            let control = control.clone();
            tokio::spawn(async move {
                control
                    .route_command_if_gen(route_gen, Route::Mirror { name: None })
                    .await
            })
        };
        let (ticket_dirty, reply_dirty) = route_rx.recv().await.expect("dirty setup route command");
        assert_eq!(ticket_dirty.seq, 1);
        let (capture, _keep) = fake_capture_route_keep();
        assert!(
            reply_dirty.send(Some(capture)).is_ok(),
            "dirty setup route reply"
        );
        match opener.await.expect("dirty setup task") {
            RouteCommandOutcome::Replied {
                seq,
                capture: Some(_),
            } => assert_eq!(seq, 1),
            _other => panic!("expected Replied route for dirty setup"),
        }
        assert!(
            control.is_route_dirty(),
            "unconfirmed route must mark dirty"
        );

        runtime.release_session_hardware(&tx, OpId(9), false);
        let (ticket_restore, _reply_restore) =
            route_rx.recv().await.expect("dirty restore route command");
        assert!(ticket_restore.seq > ticket_dirty.seq);
        assert!(
            !ticket_restore.is_cancelled(),
            "restore is in flight before shutdown"
        );

        runtime.escalate_in_flight_release_for_shutdown();
        match tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("release must not wait for the 3s restore timeout")
            .expect("coordinator event")
        {
            CoordinatorInput::Desktop(DesktopEvent::AudioHardwareReleased { session_op }) => {
                assert_eq!(session_op, OpId(9))
            }
            _other => panic!("expected AudioHardwareReleased"),
        }
        assert!(
            ticket_restore.is_cancelled(),
            "shutdown escalation must cancel the in-flight restore ticket"
        );
        runtime.await_in_flight_release().await;
    }

    #[tokio::test]
    async fn network_drop_sets_backend_closed_before_engine_shutdown() {
        let server = start_test_server("network-drop");
        let backend_closed = server.backend_closed.clone();
        let StartedServer { network, dir, .. } = server;
        assert!(!backend_closed.load(Ordering::Acquire));
        drop(network);
        assert!(
            backend_closed.load(Ordering::Acquire),
            "dropping Network must mark the backend closed"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[tokio::test]
    async fn prepare_voice_worker_fails_honestly_without_fallback_or_runtime_leak() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let workers = Mutex::new(WorkerRegistry::default());
        let build_epoch = {
            let mut registry = lock(&workers);
            registry.in_flight.insert(OpId(7));
            registry.session_epoch
        };
        complete_worker_build(
            &workers,
            &tx,
            build_epoch,
            OpId(7),
            Err("DeepFilterNet model not installed".into()),
        );
        let event = rx.try_recv().expect("MicWorkerFailed queued");
        match event {
            CoordinatorInput::Desktop(DesktopEvent::MicWorkerFailed { op }) => {
                assert_eq!(op, OpId(7));
            }
            _ => panic!("expected MicWorkerFailed"),
        }
        assert!(
            lock(&workers).pending.is_empty(),
            "failed prepare must not park a fallback worker"
        );
        assert!(
            lock(&workers).in_flight.is_empty(),
            "failed prepare must clear in-flight entry"
        );
        assert!(
            rx.try_recv().is_err(),
            "failed prepare must not emit VoiceRuntimeChanged"
        );
    }

    #[tokio::test]
    async fn cancelled_worker_build_emits_nothing_and_leaves_no_tombstones() {
        let runtime = test_runtime(fake_commands(), None);
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let build_epoch = runtime.begin_worker_build(OpId(1));
        runtime.retire_voice_worker(OpId(1));
        let late =
            crate::audio::voice::Worker::try_new(omamic_core::protocol::VoiceSettings::default())
                .expect("late worker");
        complete_worker_build(&runtime.workers, &tx, build_epoch, OpId(1), Ok(late));
        complete_worker_build(
            &runtime.workers,
            &tx,
            build_epoch,
            OpId(1),
            Err("late failure".into()),
        );
        assert!(
            lock(&runtime.workers).pending.is_empty(),
            "cancelled build must not enter pending"
        );
        assert!(
            lock(&runtime.workers).in_flight.is_empty(),
            "cancelled build must leave no in-flight entry"
        );
        assert!(rx.try_recv().is_err(), "cancelled build must emit nothing");
    }

    #[tokio::test]
    async fn reset_worker_registry_blocks_in_flight_build_from_entering_new_session() {
        let runtime = test_runtime(fake_commands(), None);
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let old_epoch = runtime.begin_worker_build(OpId(1));
        reset_worker_registry(&runtime.workers);
        let late =
            crate::audio::voice::Worker::try_new(omamic_core::protocol::VoiceSettings::default())
                .expect("old-session worker");
        complete_worker_build(&runtime.workers, &tx, old_epoch, OpId(1), Ok(late));
        assert!(
            lock(&runtime.workers).pending.is_empty(),
            "old-session build must not enter new session pending"
        );
        assert!(
            lock(&runtime.workers).in_flight.is_empty(),
            "reset must clear in-flight builds"
        );
        assert!(
            rx.try_recv().is_err(),
            "old-session build must emit nothing"
        );
    }

    #[tokio::test]
    async fn normal_swap_and_retire_old_leaves_registry_empty() {
        let (commands, _log) = recording_commands(false);
        let (runtime, mut pump_rx) = runtime_with_fake_pump(
            commands,
            Some(test_rig(Arc::new(TestAtomicBool::new(false)))),
        );
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let settings = omamic_core::protocol::VoiceSettings::default();

        let epoch1 = runtime.begin_worker_build(OpId(1));
        let worker1 = crate::audio::voice::Worker::try_new(settings).expect("worker1");
        complete_worker_build(&runtime.workers, &tx, epoch1, OpId(1), Ok(worker1));
        let _ready1 = rx.try_recv().expect("ready op1");
        let epoch = Epoch::new(1).expect("epoch");
        runtime.start_mic_stream(&tx, OpId(10), OpId(1), epoch);
        let start_cmd = tokio::time::timeout(Duration::from_secs(5), pump_rx.recv())
            .await
            .expect("StartMic in time")
            .expect("pump channel open");
        match start_cmd {
            MediaPumpCmd::StartMic {
                r#gen,
                worker_op,
                reply,
                ..
            } => {
                assert_eq!(r#gen, 1);
                assert_eq!(worker_op, OpId(1));
                let _ = reply.send(Ok(()));
            }
            _ => panic!("expected StartMic"),
        }
        let started = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("MicStreamStarted in time")
            .expect("coordinator event");
        match started {
            CoordinatorInput::Desktop(DesktopEvent::MicStreamStarted { op, result }) => {
                assert_eq!(op, OpId(10));
                assert_eq!(result, Ok(()));
            }
            _ => panic!("expected MicStreamStarted"),
        }

        let epoch2 = runtime.begin_worker_build(OpId(2));
        let worker2 = crate::audio::voice::Worker::try_new(settings).expect("worker2");
        complete_worker_build(&runtime.workers, &tx, epoch2, OpId(2), Ok(worker2));
        let _ready2 = rx.try_recv().expect("ready op2");
        runtime.swap_voice_worker(OpId(2));
        match pump_rx.try_recv().expect("swap install reaches pump") {
            MediaPumpCmd::InstallVoiceWorker { op, .. } => assert_eq!(op, OpId(2)),
            _ => panic!("expected InstallVoiceWorker op2"),
        }
        runtime.retire_voice_worker(OpId(1));
        match pump_rx.try_recv().expect("retire old reaches pump") {
            MediaPumpCmd::RetireVoiceWorker { op } => assert_eq!(op, OpId(1)),
            _ => panic!("expected RetireVoiceWorker op1"),
        }
        let registry = lock(&runtime.workers);
        assert!(registry.in_flight.is_empty(), "in-flight must drain");
        assert!(registry.pending.is_empty(), "pending must drain");
    }

    #[tokio::test]
    async fn start_mic_with_closed_pump_retires_worker_and_emits_busy() {
        let runtime = test_runtime(fake_commands(), None);
        let (handle, pump_rx) = MediaPumpHandle::test_channel();
        *lock(&runtime.pump) = Some(handle);
        drop(pump_rx);
        let (tx, mut rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let epoch = Epoch::new(1).expect("epoch");
        let build_epoch = runtime.begin_worker_build(OpId(1));
        let worker =
            crate::audio::voice::Worker::try_new(omamic_core::protocol::VoiceSettings::default())
                .expect("worker");
        complete_worker_build(&runtime.workers, &tx, build_epoch, OpId(1), Ok(worker));
        let _ready = rx.try_recv().expect("ready op1");
        runtime.start_mic_stream(&tx, OpId(10), OpId(1), epoch);
        let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("MicStreamStarted in time")
            .expect("coordinator event");
        match event {
            CoordinatorInput::Desktop(DesktopEvent::MicStreamStarted { op, result }) => {
                assert_eq!(op, OpId(10));
                assert_eq!(result, Err(Code::Busy));
            }
            _ => panic!("expected MicStreamStarted Busy"),
        }
        assert!(
            lock(&runtime.workers).pending.is_empty(),
            "closed pump must retire staged worker"
        );
    }

    #[tokio::test]
    async fn start_mic_stream_enqueues_synchronously_before_subsequent_configure_and_stop() {
        let runtime = test_runtime(fake_commands(), None);
        let (handle, mut pump_rx) = MediaPumpHandle::test_channel();
        *lock(&runtime.pump) = Some(handle);
        let op2 = OpId(2);
        let start_op = OpId(10);
        lock(&runtime.workers).pending.insert(
            op2,
            crate::audio::voice::Worker::try_new(omamic_core::protocol::VoiceSettings::default())
                .expect("pending worker"),
        );
        let (events_tx, _events_rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        let epoch = Epoch::new(1).expect("epoch");
        runtime.start_mic_stream(&events_tx, start_op, op2, epoch);
        runtime.configure_voice_worker(op2, omamic_state::types::VoiceSettings::default());
        runtime.stop_mic_stream();

        match pump_rx
            .try_recv()
            .expect("StartMic must be queued synchronously")
        {
            MediaPumpCmd::StartMic { worker_op, .. } => assert_eq!(worker_op, op2),
            _ => panic!("expected StartMic first"),
        }
        match pump_rx
            .try_recv()
            .expect("ConfigureVoiceWorker must be queued synchronously")
        {
            MediaPumpCmd::ConfigureVoiceWorker { op, .. } => assert_eq!(op, op2),
            _ => panic!("expected ConfigureVoiceWorker second"),
        }
        match pump_rx
            .try_recv()
            .expect("StopMic must be queued synchronously")
        {
            MediaPumpCmd::StopMic { .. } => {}
            _ => panic!("expected StopMic third"),
        }
        assert!(pump_rx.try_recv().is_err(), "no extra pump commands");
    }

    #[tokio::test]
    async fn prepare_voice_worker_enqueues_snapshot_synchronously_on_coordinator_thread() {
        let runtime = test_runtime(fake_commands(), None);
        let (handle, mut pump_rx) = MediaPumpHandle::test_channel();
        *lock(&runtime.pump) = Some(handle);
        let (events_tx, _events_rx) = mpsc::unbounded_channel::<CoordinatorInput>();
        runtime.prepare_voice_worker(
            &events_tx,
            OpId(3),
            omamic_state::types::VoiceSettings::default(),
        );
        match pump_rx
            .try_recv()
            .expect("SnapshotVoiceWarmState must be queued synchronously")
        {
            MediaPumpCmd::SnapshotVoiceWarmState { .. } => {}
            _ => panic!("expected SnapshotVoiceWarmState"),
        }
    }
}
