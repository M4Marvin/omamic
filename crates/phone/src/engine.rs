//! Clean-slate phone engine: one process-wide `PhoneEngine` owning a
//! single-threaded Tokio runtime thread that drives `PhoneCore`, the
//! serialized `OboeActor`, QUIC v3 connections, and registry persistence.
//! The engine keeps no protocol or registry state of its own: every
//! decision is `PhoneCore`'s; this shell only moves bytes and events.

use crate::audio::{AudioInfo, ListeningStats};
use crate::failure::Failure;
use crate::helpers::{dto_voice, state_voice};
use crate::oboe_actor::{LocalAudioPrefs, OboeCmd, OboeHandle, OboeShared, lock_unpoisoned};
use omamic_core::transport::{self, Control};
use omamic_state::phone::{
    ActiveDirections, AudioIntent, AudioPathPrefs, AudioRouteConfig, ConnectTls,
    ConnectionView as StateConnectionView, DirectionView as StateDirectionView,
    PairTrust as StatePairTrust, PairingView as StatePairingView, PhoneCore, PhoneEffect,
    PhoneEvent,
};
use omamic_state::registry::PhoneRegistry;
use omamic_state::types::{
    CertDer, CloseCode, ConnId, DeviceId, DisplayName, EndpointText, Failure as StateFailure,
    Fingerprint, Generation, MonoMs, OpId,
};
use omamic_state::wire::{self};
use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, mpsc};

const _: () = assert!(omamic_core::protocol::VERSION == omamic_state::wire::VERSION);

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Suppression {
    None,
    Rnnoise,
    DeepFilterNet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SuppressionLevel {
    Light,
    Balanced,
    Max,
    CustomDb(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoiceChainConfig {
    pub high_pass: bool,
    pub voice_gate_expander: bool,
    pub auto_leveling: bool,
}
impl Default for VoiceChainConfig {
    fn default() -> Self {
        Self {
            high_pass: true,
            voice_gate_expander: true,
            auto_leveling: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct VoiceSettings {
    pub suppression: Suppression,
    pub level: SuppressionLevel,
    pub voice_chain: VoiceChainConfig,
    pub eq_db: Vec<i8>,
}
impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            suppression: Suppression::None,
            level: SuppressionLevel::Balanced,
            voice_chain: VoiceChainConfig::default(),
            eq_db: vec![0, 0, 0],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Route {
    Mirror { name: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PairTrust {
    RequireUserConfirm,
    CameraQr { token: String },
    UserTrustedMode,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PairingRequest {
    pub endpoint: SocketAddr,
    pub expected_fingerprint: Option<String>,
    pub desktop_name: String,
    pub phone_name: String,
    pub trust: PairTrust,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct AudioSettings {
    #[uniffi(default)]
    pub mic: bool,
    #[uniffi(default)]
    pub playback: bool,
    #[uniffi(default)]
    pub muted: bool,
    #[uniffi(default = 1.0)]
    pub playback_gain: f32,
    #[uniffi(default)]
    pub input: i32,
    #[uniffi(default)]
    pub source: i32,
    #[uniffi(default)]
    pub output: i32,
    #[uniffi(default)]
    pub raw_supported: bool,
    #[uniffi(default)]
    pub takeover: Option<u64>,
}
impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            mic: false,
            playback: false,
            muted: false,
            playback_gain: 1.0,
            input: 0,
            source: 0,
            output: 0,
            raw_supported: false,
            takeover: None,
        }
    }
}

/// Whether `source` is a recording mode the engine accepts; 0 lets it choose.
#[uniffi::export]
pub fn is_capture_source(source: i32) -> bool {
    [0, 1, 5, 6, 7, 9, 10].contains(&source)
}

/// Whether applying `next` opens, closes or restarts the phone's audio.
/// Muting keeps the open audio and only stops or starts the mic stream.
#[uniffi::export]
pub fn changes_audio_path(current: AudioSettings, next: AudioSettings) -> bool {
    current.mic != next.mic
        || current.playback != next.playback
        || current.source != next.source
        || current.input != next.input
        || current.output != next.output
        || current.raw_supported != next.raw_supported
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionView {
    NoDesktop,
    Idle,
    Connecting,
    Reconnecting,
    Connected {
        endpoint: SocketAddr,
        fingerprint: String,
    },
    Revoked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DirectionView {
    Stopped,
    Starting,
    Running,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PairingView {
    Idle,
    Connecting,
    AwaitingNonce,
    AwaitingApproval { code: String },
    Confirming { code: String },
    AwaitingFinal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AudioIntentView {
    Stopped,
    MicOnly { muted: bool },
    PlaybackOnly,
    Duplex { muted: bool },
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct SavedDesktopView {
    pub fingerprint: String,
    pub name: String,
    pub endpoint: SocketAddr,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct EndpointView {
    pub name: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct DesktopRoutesView {
    pub name: String,
    pub platform: String,
    pub mic_available: Option<bool>,
    pub voice_runtime: Option<String>,
    pub endpoints: Vec<EndpointView>,
    pub effective_route: Option<String>,
    pub resolved: Option<String>,
    pub revision: u64,
    pub voice: VoiceSettings,
    pub suppression_algorithms: Vec<Suppression>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PhoneStateSnapshot {
    pub version: u64,
    pub selected: Option<String>,
    pub connection: ConnectionView,
    pub intent: AudioIntentView,
    pub mic: DirectionView,
    pub playback: DirectionView,
    pub pairing: PairingView,
    pub saved: Vec<SavedDesktopView>,
    pub error: Option<Failure>,
    pub desktop_routes: Option<DesktopRoutesView>,
    pub ownership_owner: Option<String>,
    pub ownership_generation: Option<u64>,
    pub audio: Option<AudioInfo>,
    pub listening_stats: Option<ListeningStats>,
    pub callback_frames: Option<u64>,
    pub rtt_ms: Option<f64>,
    pub transport_drops: Option<u64>,
    pub capture_drops: u64,
    pub microphone_level: f32,
}
impl Default for PhoneStateSnapshot {
    fn default() -> Self {
        Self {
            version: 0,
            selected: None,
            connection: ConnectionView::NoDesktop,
            intent: AudioIntentView::Stopped,
            mic: DirectionView::Stopped,
            playback: DirectionView::Stopped,
            pairing: PairingView::Idle,
            saved: Vec::new(),
            error: None,
            desktop_routes: None,
            ownership_owner: None,
            ownership_generation: None,
            audio: None,
            listening_stats: None,
            callback_frames: None,
            rtt_ms: None,
            transport_drops: None,
            capture_drops: 0,
            microphone_level: 0.0,
        }
    }
}

/// App-provided registry persistence (encrypted at rest by the app).
#[uniffi::export(callback_interface)]
pub trait RegistryStorage: Send + Sync {
    fn save(&self, blob: Vec<u8>) -> Result<(), Failure>;
}

fn state_route(route: &Route) -> omamic_state::types::Route {
    match route {
        Route::Mirror { name } => omamic_state::types::Route::Mirror {
            name: name.as_deref().and_then(EndpointText::new),
        },
    }
}

fn clamp_gain(gain: f32) -> f32 {
    if gain.is_finite() {
        gain.clamp(0.0, 2.0)
    } else {
        1.0
    }
}

fn start_event(settings: &AudioSettings) -> PhoneEvent {
    PhoneEvent::UserStart {
        takeover: settings.takeover.map(Generation),
        mic: settings.mic,
        muted: settings.muted,
        playback: settings.playback,
        config: AudioRouteConfig {
            path: AudioPathPrefs {
                input: settings.input,
                source: settings.source,
                output: settings.output,
                raw_supported: settings.raw_supported,
            },
        },
    }
}

fn reachable(endpoint: &SocketAddr) -> bool {
    use std::net::IpAddr;
    if endpoint.port() == 0 {
        return false;
    }
    match endpoint.ip() {
        IpAddr::V4(ip) => !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast(),
        IpAddr::V6(ip) => !ip.is_unspecified() && !ip.is_multicast(),
    }
}

fn project(snap: &omamic_state::phone::PhoneSnapshot, rtt_ms: Option<f64>) -> PhoneStateSnapshot {
    let connection = match &snap.connection {
        StateConnectionView::NoDesktop => ConnectionView::NoDesktop,
        StateConnectionView::Idle => ConnectionView::Idle,
        StateConnectionView::Connecting => ConnectionView::Connecting,
        StateConnectionView::Reconnecting => ConnectionView::Reconnecting,
        StateConnectionView::Connected {
            endpoint,
            fingerprint,
        } => ConnectionView::Connected {
            endpoint: *endpoint,
            fingerprint: fingerprint.to_string(),
        },
        StateConnectionView::Revoked => ConnectionView::Revoked,
    };
    let direction = |view: &StateDirectionView| match view {
        StateDirectionView::Stopped => DirectionView::Stopped,
        StateDirectionView::Starting => DirectionView::Starting,
        StateDirectionView::Running => DirectionView::Running,
        StateDirectionView::Error(_) => DirectionView::Error,
    };
    let pairing = match &snap.pairing {
        StatePairingView::Idle => PairingView::Idle,
        StatePairingView::Connecting => PairingView::Connecting,
        StatePairingView::AwaitingNonce => PairingView::AwaitingNonce,
        StatePairingView::AwaitingApproval { code } => {
            PairingView::AwaitingApproval { code: code.clone() }
        }
        StatePairingView::Confirming { code } => PairingView::Confirming { code: code.clone() },
        StatePairingView::AwaitingFinal => PairingView::AwaitingFinal,
    };
    let intent = match &snap.intent {
        AudioIntent::Stopped => AudioIntentView::Stopped,
        AudioIntent::Active { directions, .. } => match directions {
            ActiveDirections::MicOnly { muted } => AudioIntentView::MicOnly { muted: *muted },
            ActiveDirections::PlaybackOnly => AudioIntentView::PlaybackOnly,
            ActiveDirections::Duplex { muted } => AudioIntentView::Duplex { muted: *muted },
        },
    };
    let desktop_routes = snap
        .desktop_routes
        .as_ref()
        .map(|routes| DesktopRoutesView {
            name: routes.name.as_str().to_string(),
            platform: routes.platform.as_str().to_string(),
            mic_available: routes.mic_available,
            voice_runtime: routes.voice_runtime.map(|value| format!("{value:?}")),
            endpoints: routes
                .endpoints
                .as_slice()
                .iter()
                .map(|endpoint| EndpointView {
                    name: endpoint.name.as_str().to_string(),
                    label: endpoint.label.as_str().to_string(),
                })
                .collect(),
            effective_route: routes
                .effective
                .as_ref()
                .and_then(|route| route.output())
                .map(|text| text.as_str().to_string()),
            resolved: routes
                .resolved
                .as_ref()
                .map(|text| text.as_str().to_string()),
            revision: routes.revision.0,
            voice: dto_voice(&routes.voice),
            suppression_algorithms: routes
                .suppression_algorithms
                .as_slice()
                .iter()
                .map(|suppression| match suppression {
                    omamic_state::types::Suppression::None => Suppression::None,
                    omamic_state::types::Suppression::Rnnoise => Suppression::Rnnoise,
                    omamic_state::types::Suppression::DeepFilterNet => Suppression::DeepFilterNet,
                })
                .collect(),
        });
    PhoneStateSnapshot {
        version: snap.version,
        selected: snap.selected.map(|fp| fp.to_string()),
        connection,
        intent,
        mic: direction(&snap.mic),
        playback: direction(&snap.playback),
        pairing,
        saved: snap
            .saved
            .iter()
            .map(|desktop| SavedDesktopView {
                fingerprint: desktop.fingerprint.to_string(),
                name: desktop.name.as_str().to_string(),
                endpoint: desktop.endpoint,
            })
            .collect(),
        error: snap.error.clone().map(|failure| match failure {
            StateFailure::InUse { owner: None, .. }
                if !matches!(snap.connection, StateConnectionView::Connected { .. }) =>
            {
                Failure::Moved
            }
            other => Failure::from(other),
        }),
        desktop_routes,
        ownership_owner: snap
            .ownership
            .as_ref()
            .and_then(|ownership| ownership.owner_name())
            .map(|name| name.as_str().to_string()),
        ownership_generation: snap.ownership.as_ref().map(|o| o.generation.0),
        audio: None,
        listening_stats: None,
        callback_frames: None,
        rtt_ms,
        transport_drops: None,
        capture_drops: 0,
        microphone_level: 0.0,
    }
}

#[derive(Default)]
struct Latest {
    version: u64,
    snapshot: Option<PhoneStateSnapshot>,
    closed: bool,
}

pub struct Published {
    latest: Mutex<Latest>,
    changed: Condvar,
    active_quinn: Arc<Mutex<Option<quinn::Connection>>>,
    #[cfg(test)]
    entered_wait: AtomicBool,
}

impl Default for Published {
    fn default() -> Self {
        Self {
            latest: Mutex::default(),
            changed: Condvar::new(),
            active_quinn: Arc::new(Mutex::new(None)),
            #[cfg(test)]
            entered_wait: AtomicBool::new(false),
        }
    }
}

struct PublishedGuard(Arc<Published>);
impl Drop for PublishedGuard {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl Published {
    fn offer(&self, snapshot: PhoneStateSnapshot) {
        let mut latest = lock_unpoisoned(&self.latest);
        if snapshot.version < latest.version {
            return;
        }
        latest.version = snapshot.version;
        latest.snapshot = Some(snapshot);
        self.changed.notify_all();
    }
    fn close(&self) {
        lock_unpoisoned(&self.latest).closed = true;
        self.changed.notify_all();
    }
    fn current(&self, shared: &OboeShared) -> PhoneStateSnapshot {
        let latest = lock_unpoisoned(&self.latest);
        let mut snapshot = latest.snapshot.clone().unwrap_or_default();
        drop(latest);
        refresh(&mut snapshot, shared, &self.active_quinn);
        snapshot
    }
    fn wait_next(
        &self,
        seen_version: u64,
        shared: &OboeShared,
    ) -> Result<PhoneStateSnapshot, Failure> {
        let mut latest = lock_unpoisoned(&self.latest);
        #[cfg(test)]
        self.entered_wait.store(true, Ordering::Release);
        loop {
            if latest.closed {
                return Err(Failure::EngineClosed);
            }
            if latest.version > seen_version
                && let Some(snapshot) = &latest.snapshot
            {
                let mut snapshot = snapshot.clone();
                drop(latest);
                refresh(&mut snapshot, shared, &self.active_quinn);
                return Ok(snapshot);
            }
            latest = self
                .changed
                .wait(latest)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
}

fn refresh(
    snapshot: &mut PhoneStateSnapshot,
    shared: &OboeShared,
    active_quinn: &Mutex<Option<quinn::Connection>>,
) {
    snapshot.microphone_level = f32::from_bits(shared.level.load(Ordering::Relaxed));
    snapshot.capture_drops = shared.capture_drops.load(Ordering::Relaxed);
    snapshot.transport_drops = Some(shared.transport_drops.load(Ordering::Relaxed));
    let info = *lock_unpoisoned(&shared.info);
    snapshot.audio = info;
    snapshot.callback_frames = info.map(|_| shared.callback_frames.load(Ordering::Relaxed));
    snapshot.listening_stats = info.map(|_| *lock_unpoisoned(&shared.listening));
    if let Some(conn) = lock_unpoisoned(active_quinn).as_ref() {
        snapshot.rtt_ms = Some(conn.rtt().as_secs_f64() * 1000.0);
    } else {
        snapshot.rtt_ms = None;
    }
}

#[derive(Clone)]
enum Cmd {
    Connect,
    Disconnect,
    Start {
        settings: AudioSettings,
        generation: u64,
    },
    Stop,
    SetMuted(bool),
    SetPlaybackGain(f32),
    SelectDesktop(String),
    ForgetDesktop(String),
    ApplyRoute(Route),
    ApplyVoice(VoiceSettings),
    RefreshRoutes,
    Pair(PairDial),
    ConfirmPair,
    CancelPair,
    DiscoveryAdvert {
        fingerprint: String,
        endpoint: SocketAddr,
    },
    AudioDevicesChanged,
    Shutdown,
}

#[derive(Clone)]
struct PairDial {
    endpoint: SocketAddr,
    id: DeviceId,
    phone_name: DisplayName,
    desktop_name: DisplayName,
    trust: StatePairTrust,
    phone_nonce: [u8; 32],
}

/// Monotonic incarnation per engine instance; starts at 1 so the version
/// sequence of every process-wide engine is strictly increasing.
static NEXT_INCARNATION: AtomicU32 = AtomicU32::new(1);

#[derive(uniffi::Object)]
pub struct PhoneEngine {
    tx: Mutex<Option<mpsc::UnboundedSender<Cmd>>>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    worker_thread: std::thread::ThreadId,
    shutdown_notify: Arc<Notify>,
    published: Arc<Published>,
    shared: Arc<OboeShared>,
    silenced: Arc<AtomicBool>,
    audio_gen: Arc<AtomicU64>,
    gate_lock: Mutex<bool>,
    closed: AtomicBool,
}

impl PhoneEngine {
    fn send(&self, cmd: Cmd) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        if let Some(tx) = lock_unpoisoned(&self.tx).as_ref() {
            let _ = tx.send(cmd);
        }
    }
}

impl Drop for PhoneEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[uniffi::export]
impl PhoneEngine {
    #[uniffi::constructor]
    pub fn new(
        stored_registry: Option<Vec<u8>>,
        storage: Box<dyn RegistryStorage>,
    ) -> Result<Arc<Self>, Failure> {
        let storage: Arc<dyn RegistryStorage> = Arc::from(storage);
        let loaded = stored_registry.as_deref().and_then(|bytes| {
            serde_json::from_slice::<PhoneRegistry>(bytes)
                .ok()
                .or_else(|| PhoneRegistry::from_v2_json(bytes).ok())
        });
        let (registry, fresh) = match loaded {
            Some(registry) => (registry, false),
            None => {
                let generated =
                    rcgen::generate_simple_self_signed(vec!["omamic.local".to_string()]).map_err(
                        |error| Failure::Internal {
                            detail: error.to_string(),
                        },
                    )?;
                let cert = CertDer::new(generated.cert.der().to_vec()).ok_or_else(|| {
                    Failure::Internal {
                        detail: "generated certificate out of bounds".to_string(),
                    }
                })?;
                let key = generated.signing_key.serialize_der();
                let registry = PhoneRegistry::new(cert, key).ok_or_else(|| Failure::Internal {
                    detail: "generated identity is invalid".to_string(),
                })?;
                (registry, true)
            }
        };
        if fresh {
            let blob = serde_json::to_vec(&registry).map_err(|error| Failure::Internal {
                detail: error.to_string(),
            })?;
            storage.save(blob)?;
        }
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|error| Failure::Internal {
            detail: error.to_string(),
        })?;
        let incarnation = NEXT_INCARNATION.fetch_add(1, Ordering::Relaxed);
        let jitter = u64::from_le_bytes(random[8..].try_into().expect("eight bytes"));
        let core = PhoneCore::new(incarnation, registry, jitter);
        let published = Arc::new(Published::default());
        published.offer(project(&core.snapshot(), None));
        let shared = Arc::new(OboeShared::default());
        let silenced = Arc::new(AtomicBool::new(false));
        let audio_gen = Arc::new(AtomicU64::new(0));
        let shutdown_notify = Arc::new(Notify::new());
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (evt_tx, evt_rx) = mpsc::unbounded_channel();
        let loop_published = published.clone();
        let loop_shared = shared.clone();
        let loop_silenced = silenced.clone();
        let loop_audio_gen = audio_gen.clone();
        let loop_active_quinn = published.active_quinn.clone();
        let loop_notify = shutdown_notify.clone();
        let worker = std::thread::Builder::new()
            .name("omamic-phone".to_string())
            .spawn(move || {
                crate::platform::log_panics();
                crate::platform::raise_thread_priority();
                let guard = PublishedGuard(loop_published.clone());
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(_) => return,
                };
                runtime.block_on(run_loop(LoopArgs {
                    core,
                    cmd_rx,
                    evt_rx,
                    evt_tx,
                    published: loop_published,
                    shared: loop_shared,
                    silenced: loop_silenced,
                    audio_gen: loop_audio_gen,
                    active_quinn: loop_active_quinn,
                    shutdown_notify: loop_notify,
                    storage,
                }));
                drop(guard);
                runtime.shutdown_timeout(Duration::from_secs(5));
            })
            .map_err(|error| Failure::Internal {
                detail: error.to_string(),
            })?;
        let worker_thread = worker.thread().id();
        Ok(Arc::new(Self {
            tx: Mutex::new(Some(cmd_tx)),
            worker: Mutex::new(Some(worker)),
            worker_thread,
            shutdown_notify,
            published,
            shared,
            silenced,
            audio_gen,
            gate_lock: Mutex::new(false),
            closed: AtomicBool::new(false),
        }))
    }

    pub fn snapshot(&self) -> PhoneStateSnapshot {
        self.published.current(&self.shared)
    }

    pub fn next_snapshot(&self, seen_version: u64) -> Result<PhoneStateSnapshot, Failure> {
        self.published.wait_next(seen_version, &self.shared)
    }

    pub fn microphone_level(&self) -> f32 {
        f32::from_bits(self.shared.level.load(Ordering::Relaxed))
    }

    pub fn capture_drops(&self) -> u64 {
        self.shared.capture_drops.load(Ordering::Relaxed)
    }

    pub fn connect(&self) {
        self.send(Cmd::Connect);
    }

    pub fn disconnect(&self) {
        let _guard = lock_unpoisoned(&self.gate_lock);
        self.silenced.store(true, Ordering::Release);
        self.audio_gen.fetch_add(1, Ordering::AcqRel);
        self.send(Cmd::Disconnect);
    }

    pub fn start(&self, settings: AudioSettings) {
        let shutting_down = lock_unpoisoned(&self.gate_lock);
        if *shutting_down {
            return;
        }
        if settings.mic || settings.playback {
            let generation = if self.silenced.swap(false, Ordering::AcqRel) {
                self.audio_gen
                    .fetch_add(1, Ordering::AcqRel)
                    .wrapping_add(1)
            } else {
                self.audio_gen.load(Ordering::Acquire)
            };
            self.send(Cmd::Start {
                settings,
                generation,
            });
        } else {
            self.silenced.store(true, Ordering::Release);
            self.audio_gen.fetch_add(1, Ordering::AcqRel);
            self.send(Cmd::Stop);
        }
    }

    pub fn stop(&self) {
        let _guard = lock_unpoisoned(&self.gate_lock);
        self.silenced.store(true, Ordering::Release);
        self.audio_gen.fetch_add(1, Ordering::AcqRel);
        self.send(Cmd::Stop);
    }

    pub fn set_muted(&self, muted: bool) {
        self.send(Cmd::SetMuted(muted));
    }

    pub fn set_playback_gain(&self, gain: f32) {
        self.send(Cmd::SetPlaybackGain(gain));
    }

    pub fn select_desktop(&self, fingerprint: String) {
        self.send(Cmd::SelectDesktop(fingerprint));
    }

    pub fn forget_desktop(&self, fingerprint: String) {
        self.send(Cmd::ForgetDesktop(fingerprint));
    }

    pub fn apply_route(&self, route: Route) {
        self.send(Cmd::ApplyRoute(route));
    }

    pub fn apply_voice(&self, voice: VoiceSettings) {
        self.send(Cmd::ApplyVoice(voice));
    }

    pub fn refresh_routes(&self) {
        self.send(Cmd::RefreshRoutes);
    }

    pub fn pair(&self, target: PairingRequest) -> Result<(), Failure> {
        if !reachable(&target.endpoint) {
            return Err(Failure::Internal {
                detail: "pairing endpoint is not reachable".to_string(),
            });
        }
        let expected = match target
            .expected_fingerprint
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            Some(text) => Some(
                Fingerprint::parse_hex(text).ok_or_else(|| Failure::Internal {
                    detail: "invalid pairing fingerprint".to_string(),
                })?,
            ),
            None => None,
        };
        let trust =
            match &target.trust {
                PairTrust::RequireUserConfirm => StatePairTrust::RequireUserConfirm { expected },
                PairTrust::UserTrustedMode => match expected {
                    Some(expected) => StatePairTrust::UserTrustedMode { expected },
                    None => StatePairTrust::RequireUserConfirm { expected: None },
                },
                PairTrust::CameraQr { token } => {
                    let expected = expected.ok_or_else(|| Failure::Internal {
                        detail: "camera QR pairing requires a fingerprint".to_string(),
                    })?;
                    let token = omamic_state::pairing_uri::PairingToken::parse_hex(token)
                        .ok_or_else(|| Failure::Internal {
                            detail: "invalid pairing token".to_string(),
                        })?;
                    StatePairTrust::CameraQr { expected, token }
                }
            };
        let desktop_name =
            DisplayName::new(target.desktop_name).ok_or_else(|| Failure::Internal {
                detail: "invalid desktop name".to_string(),
            })?;
        let phone_name = DisplayName::new(target.phone_name).ok_or_else(|| Failure::Internal {
            detail: "invalid phone name".to_string(),
        })?;
        let mut id = [0u8; 16];
        let mut nonce = [0u8; 32];
        if getrandom::fill(&mut id).is_err() || getrandom::fill(&mut nonce).is_err() {
            return Err(Failure::Internal {
                detail: "pairing randomness unavailable".to_string(),
            });
        }
        if nonce == [0u8; 32] {
            nonce[0] = 1;
        }
        if self.closed.load(Ordering::Acquire) {
            return Err(Failure::EngineClosed);
        }
        let tx = lock_unpoisoned(&self.tx);
        let Some(tx) = tx.as_ref() else {
            return Err(Failure::EngineClosed);
        };
        tx.send(Cmd::Pair(PairDial {
            endpoint: target.endpoint,
            id: DeviceId(id),
            phone_name,
            desktop_name,
            trust,
            phone_nonce: nonce,
        }))
        .map_err(|_| Failure::EngineClosed)
    }

    pub fn confirm_pair(&self) {
        self.send(Cmd::ConfirmPair);
    }

    pub fn cancel_pair(&self) {
        self.send(Cmd::CancelPair);
    }

    pub fn discovery_advert(&self, fingerprint: String, endpoint: SocketAddr) {
        self.send(Cmd::DiscoveryAdvert {
            fingerprint,
            endpoint,
        });
    }

    pub fn audio_devices_changed(&self) {
        self.send(Cmd::AudioDevicesChanged);
    }

    pub fn shutdown(&self) {
        {
            let mut shutting_down = lock_unpoisoned(&self.gate_lock);
            *shutting_down = true;
            self.silenced.store(true, Ordering::Release);
            self.audio_gen.fetch_add(1, Ordering::AcqRel);
            self.closed.store(true, Ordering::Release);
            self.shutdown_notify.notify_waiters();
            if let Some(tx) = lock_unpoisoned(&self.tx).take() {
                let _ = tx.send(Cmd::Shutdown);
                drop(tx);
            }
        }
        self.published.close();
        if std::thread::current().id() == self.worker_thread {
            return;
        }
        if let Some(worker) = lock_unpoisoned(&self.worker).take() {
            let _ = worker.join();
        }
    }
}

enum ConnCmd {
    Frame(Vec<u8>),
    Close,
}

struct ConnHandle {
    connection_slot: Arc<Mutex<Option<quinn::Connection>>>,
    cancelled: Arc<AtomicBool>,
    writer: mpsc::Sender<ConnCmd>,
    task: tokio::task::JoinHandle<()>,
}

struct EngineLoop {
    core: PhoneCore,
    conns: BTreeMap<ConnId, ConnHandle>,
    dials: BTreeMap<OpId, ConnId>,
    active_conn: Arc<Mutex<Option<ConnId>>>,
    next_conn: u64,
    oboe: OboeHandle,
    persist_tx: Option<mpsc::UnboundedSender<(u64, Vec<u8>)>>,
    evt_tx: mpsc::UnboundedSender<PhoneEvent>,
    deferred: VecDeque<PhoneEvent>,
    published: Arc<Published>,
    active_quinn: Arc<Mutex<Option<quinn::Connection>>>,
    playback_gain: f32,
    active_audio_gen: u64,
    started_at: Instant,
}

impl EngineLoop {
    fn now(&self) -> MonoMs {
        MonoMs(self.started_at.elapsed().as_millis() as u64)
    }

    fn apply(&mut self, event: PhoneEvent) {
        match &event {
            PhoneEvent::Disconnected { conn, .. } => {
                self.take_conn(*conn);
            }
            PhoneEvent::ConnectionFailed { op, .. } | PhoneEvent::HandoffFailed { op, .. } => {
                if let Some(conn) = self.dials.get(op).copied() {
                    self.take_conn(conn);
                }
            }
            _ => {}
        }
        let now = self.now();
        let effects = self.core.handle(now, event);
        for effect in effects {
            self.execute(effect);
        }
        self.sync_streams();
        self.publish();
    }

    fn take_conn(&mut self, conn: ConnId) -> Option<ConnHandle> {
        self.dials.retain(|_, mapped| *mapped != conn);
        self.conns.remove(&conn)
    }

    fn close_stalled(&mut self, conn: ConnId) {
        if let Some(handle) = self.take_conn(conn) {
            let connection = lock_unpoisoned(&handle.connection_slot).clone();
            if let Some(connection) = connection {
                connection.close(omamic_core::protocol::close::ENDED, b"stalled");
            }
            drop(handle.writer);
        }
    }

    fn publish(&self) {
        let snap = self.core.snapshot();
        let rtt_ms = self.core.active_conn().and_then(|conn| {
            self.conns
                .get(&conn)
                .and_then(|handle| lock_unpoisoned(&handle.connection_slot).clone())
                .map(|connection| connection.rtt().as_secs_f64() * 1000.0)
        });
        self.published.offer(project(&snap, rtt_ms));
    }

    fn sync_streams(&mut self) {
        let active = self.core.active_conn();
        *lock_unpoisoned(&self.active_conn) = active;
        let conn = active.and_then(|id| {
            self.conns
                .get(&id)
                .and_then(|handle| lock_unpoisoned(&handle.connection_slot).clone())
        });
        *lock_unpoisoned(&self.active_quinn) = conn.clone();
        self.oboe.send(OboeCmd::SetStreams {
            conn,
            running: self.core.running_streams(),
        });
    }

    fn execute(&mut self, effect: PhoneEffect) {
        match effect {
            PhoneEffect::SendWire { conn, record } => match wire::encode_client(&record) {
                Ok(framed) if framed.len() > 4 => {
                    let sent = self
                        .conns
                        .get(&conn)
                        .map(|handle| handle.writer.try_send(ConnCmd::Frame(framed[4..].to_vec())));
                    match sent {
                        Some(Ok(())) | None => {}
                        Some(Err(mpsc::error::TrySendError::Full(_))) => {
                            crate::platform::log_warning(
                                "control outbound channel full; closing stalled connection",
                            );
                            self.close_stalled(conn);
                        }
                        Some(Err(mpsc::error::TrySendError::Closed(_))) => {
                            self.take_conn(conn);
                        }
                    }
                }
                _ => crate::platform::log_warning("control encode failed"),
            },
            PhoneEffect::OpenConnection { op, endpoint, tls } => {
                self.open_connection(op, endpoint, tls);
            }
            PhoneEffect::CloseConnection { conn } => {
                if let Some(handle) = self.take_conn(conn) {
                    let _ = handle.writer.try_send(ConnCmd::Close);
                }
            }
            PhoneEffect::CancelDial { op } => {
                if let Some(conn) = self.dials.get(&op).copied()
                    && let Some(handle) = self.take_conn(conn)
                {
                    handle.cancelled.store(true, Ordering::Release);
                    handle.task.abort();
                }
            }
            PhoneEffect::OpenAudio {
                op,
                want_mic,
                want_playback,
                config,
            } => {
                self.oboe.set_latest_op(op);
                self.oboe.send(OboeCmd::Open {
                    op,
                    generation: self.active_audio_gen,
                    want_mic,
                    want_playback,
                    prefs: LocalAudioPrefs {
                        input: config.path.input,
                        source: config.path.source,
                        output: config.path.output,
                        raw_supported: config.path.raw_supported,
                        playback_gain: self.playback_gain,
                    },
                });
            }
            PhoneEffect::CloseAudio { op } => {
                self.oboe.set_latest_op(op);
                self.oboe.send(OboeCmd::Close { op });
            }
            PhoneEffect::PersistRegistry { seq, blob } => {
                if let Some(tx) = &self.persist_tx {
                    let _ = tx.send((seq, blob));
                }
            }
        }
    }

    fn open_connection(&mut self, op: OpId, endpoint: SocketAddr, tls: ConnectTls) {
        let conn = ConnId(self.next_conn);
        self.next_conn = self.next_conn.saturating_add(1);
        let (cert, key) = {
            let (cert, key) = self.core.client_identity();
            (cert.as_bytes().to_vec(), key.to_vec())
        };
        let bind: SocketAddr = if endpoint.is_ipv4() {
            "0.0.0.0:0".parse().expect("wildcard")
        } else {
            "[::]:0".parse().expect("wildcard")
        };
        let (writer, writer_rx) = mpsc::channel(16);
        let connection_slot = Arc::new(Mutex::new(None));
        let cancelled = Arc::new(AtomicBool::new(false));
        let task = tokio::spawn(serve_connection(ServeConnection {
            bind,
            target: endpoint,
            conn,
            op,
            tls,
            cert,
            key,
            evt_tx: self.evt_tx.clone(),
            playback_tx: self.oboe.playback_sender(),
            active_conn: self.active_conn.clone(),
            connection_slot: connection_slot.clone(),
            cancelled: cancelled.clone(),
            writer_rx,
        }));
        self.dials.insert(op, conn);
        self.conns.insert(
            conn,
            ConnHandle {
                connection_slot,
                cancelled,
                writer,
                task,
            },
        );
    }

    fn handle_cmd(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Shutdown => return false,
            Cmd::Connect => self.apply(PhoneEvent::UserConnect),
            Cmd::Disconnect => self.apply(PhoneEvent::UserDisconnect),
            Cmd::Start {
                settings,
                generation,
            } => {
                self.playback_gain = clamp_gain(settings.playback_gain);
                self.active_audio_gen = generation;
                self.oboe.send(OboeCmd::SetGain(self.playback_gain));
                self.oboe.send(OboeCmd::SetMuted(settings.muted));
                self.apply(start_event(&settings));
            }
            Cmd::Stop => self.apply(PhoneEvent::UserStop),
            Cmd::SetMuted(muted) => {
                self.oboe.send(OboeCmd::SetMuted(muted));
                self.apply(PhoneEvent::UserSetMuted { muted });
            }
            Cmd::SetPlaybackGain(gain) => {
                let gain = clamp_gain(gain);
                self.playback_gain = gain;
                self.oboe.send(OboeCmd::SetGain(gain));
            }
            Cmd::SelectDesktop(fingerprint) => {
                if let Some(fingerprint) = Fingerprint::parse_hex(&fingerprint) {
                    self.apply(PhoneEvent::UserSelectDesktop { fingerprint });
                }
            }
            Cmd::ForgetDesktop(fingerprint) => {
                if let Some(fingerprint) = Fingerprint::parse_hex(&fingerprint) {
                    self.apply(PhoneEvent::UserForgetDesktop { fingerprint });
                }
            }
            Cmd::ApplyRoute(route) => {
                self.apply(PhoneEvent::UserApplyRoute {
                    route: state_route(&route),
                });
            }
            Cmd::ApplyVoice(voice) => {
                self.apply(PhoneEvent::UserApplyVoice {
                    voice: state_voice(&voice),
                });
            }
            Cmd::RefreshRoutes => self.apply(PhoneEvent::UserRefreshRoutes),
            Cmd::Pair(pair) => self.apply(PhoneEvent::UserPair {
                endpoint: pair.endpoint,
                id: pair.id,
                phone_name: pair.phone_name,
                desktop_name: pair.desktop_name,
                trust: pair.trust,
                phone_nonce: pair.phone_nonce,
            }),
            Cmd::ConfirmPair => self.apply(PhoneEvent::UserPairConfirm { accepted: true }),
            Cmd::CancelPair => self.apply(PhoneEvent::UserCancelPair),
            Cmd::DiscoveryAdvert {
                fingerprint,
                endpoint,
            } => {
                if let Some(fingerprint) = Fingerprint::parse_hex(&fingerprint) {
                    self.apply(PhoneEvent::DiscoveryAdvert {
                        fingerprint,
                        endpoint,
                    });
                }
            }
            Cmd::AudioDevicesChanged => self.apply(PhoneEvent::AudioDeviceChanged),
        }
        true
    }
}

fn frame_payload(payload: &[u8]) -> Vec<u8> {
    let mut framed = Vec::with_capacity(payload.len() + 4);
    framed.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    framed.extend_from_slice(payload);
    framed
}

fn map_connect_error(error: &quinn::ConnectionError) -> StateFailure {
    match error {
        quinn::ConnectionError::TransportError(transport)
            if u64::from(transport.code) == omamic_core::protocol::close::NO_COMMON_PROTOCOL =>
        {
            StateFailure::ProtocolMismatch
        }
        quinn::ConnectionError::TimedOut => StateFailure::ConnectTimeout,
        quinn::ConnectionError::TransportError(_) => StateFailure::IdentityChanged,
        quinn::ConnectionError::LocallyClosed => StateFailure::Cancelled,
        _ => StateFailure::DesktopUnavailable,
    }
}

fn map_close_code(error: &quinn::ConnectionError) -> CloseCode {
    match error {
        quinn::ConnectionError::ApplicationClosed(closed) => match closed.error_code.into_inner() {
            0 => CloseCode::Ended,
            1 => CloseCode::Failed,
            0x20 => CloseCode::Moved,
            0x21 => CloseCode::Forgotten,
            0x22 => CloseCode::Storage,
            _ => CloseCode::Ended,
        },
        quinn::ConnectionError::TransportError(_) => CloseCode::Failed,
        _ => CloseCode::Ended,
    }
}

fn close_code_of(error: &(dyn std::error::Error + 'static)) -> CloseCode {
    for source in std::iter::successors(Some(error), |e| e.source()) {
        if let Some(connection) = source.downcast_ref::<quinn::ConnectionError>() {
            return map_close_code(connection);
        }
        if let Some(quinn::ReadError::ConnectionLost(connection)) =
            source.downcast_ref::<quinn::ReadError>()
        {
            return map_close_code(connection);
        }
    }
    CloseCode::Failed
}

fn close_code_for(
    connection: &quinn::Connection,
    error: &(dyn std::error::Error + 'static),
) -> CloseCode {
    connection
        .close_reason()
        .map(|reason| map_close_code(&reason))
        .unwrap_or_else(|| close_code_of(error))
}

struct SlotGuard(Arc<Mutex<Option<quinn::Connection>>>);
impl Drop for SlotGuard {
    fn drop(&mut self) {
        *lock_unpoisoned(&self.0) = None;
    }
}

struct ConnGuard {
    evt_tx: mpsc::UnboundedSender<PhoneEvent>,
    conn: ConnId,
    op: OpId,
    cancelled: Arc<AtomicBool>,
    connected: bool,
    done: bool,
}
impl ConnGuard {
    fn new(
        evt_tx: mpsc::UnboundedSender<PhoneEvent>,
        conn: ConnId,
        op: OpId,
        cancelled: Arc<AtomicBool>,
    ) -> Self {
        Self {
            evt_tx,
            conn,
            op,
            cancelled,
            connected: false,
            done: false,
        }
    }
    fn on_connected(&mut self) {
        self.connected = true;
    }
    fn fail(&mut self, failure: StateFailure) {
        if self.done {
            return;
        }
        self.done = true;
        if !self.cancelled.load(Ordering::Acquire) {
            let _ = self.evt_tx.send(PhoneEvent::ConnectionFailed {
                op: self.op,
                failure,
            });
        }
    }
    fn report(&mut self, code: CloseCode) {
        if self.done {
            return;
        }
        self.done = true;
        if self.connected {
            let _ = self.evt_tx.send(PhoneEvent::Disconnected {
                conn: self.conn,
                code,
            });
        } else if !self.cancelled.load(Ordering::Acquire) {
            let _ = self.evt_tx.send(PhoneEvent::ConnectionFailed {
                op: self.op,
                failure: StateFailure::DesktopUnavailable,
            });
        }
    }
}
impl Drop for ConnGuard {
    fn drop(&mut self) {
        if self.connected {
            self.report(CloseCode::Failed);
        } else {
            self.report(CloseCode::Ended);
        }
    }
}

fn is_clean_control_eof(error: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(error), |e| e.source()).any(|e| {
        e.downcast_ref::<transport::ControlError>() == Some(&transport::ControlError::Closed)
    })
}

struct ServeConnection {
    bind: SocketAddr,
    target: SocketAddr,
    conn: ConnId,
    op: OpId,
    tls: ConnectTls,
    cert: Vec<u8>,
    key: Vec<u8>,
    evt_tx: mpsc::UnboundedSender<PhoneEvent>,
    playback_tx: mpsc::Sender<Vec<u8>>,
    active_conn: Arc<Mutex<Option<ConnId>>>,
    connection_slot: Arc<Mutex<Option<quinn::Connection>>>,
    cancelled: Arc<AtomicBool>,
    writer_rx: mpsc::Receiver<ConnCmd>,
}

async fn serve_connection(args: ServeConnection) {
    let ServeConnection {
        bind,
        target,
        conn,
        op,
        tls,
        cert,
        key,
        evt_tx,
        playback_tx,
        active_conn,
        connection_slot,
        cancelled,
        mut writer_rx,
    } = args;
    let mut guard = ConnGuard::new(evt_tx.clone(), conn, op, cancelled);
    let quinn_endpoint = match tls {
        ConnectTls::Pinned { cert: desktop } => {
            transport::client_endpoint_v3_pinned(bind, desktop.into_vec(), cert, key)
        }
        ConnectTls::Provisional => transport::client_endpoint_v3_provisional(bind, cert, key),
    };
    let quinn_endpoint = match quinn_endpoint {
        Ok(endpoint) => endpoint,
        Err(_) => {
            guard.fail(StateFailure::DesktopUnavailable);
            return;
        }
    };
    let connecting = match quinn_endpoint.connect(target, "omamic.local") {
        Ok(connecting) => connecting,
        Err(_) => {
            guard.fail(StateFailure::DesktopUnavailable);
            quinn_endpoint.close(omamic_core::protocol::close::ENDED, b"closed");
            return;
        }
    };
    let connection = match tokio::time::timeout(Duration::from_secs(5), connecting).await {
        Ok(Ok(connection)) => connection,
        Ok(Err(error)) => {
            guard.fail(map_connect_error(&error));
            quinn_endpoint.close(omamic_core::protocol::close::ENDED, b"closed");
            return;
        }
        Err(_) => {
            guard.fail(StateFailure::ConnectTimeout);
            quinn_endpoint.close(omamic_core::protocol::close::ENDED, b"closed");
            return;
        }
    };
    *lock_unpoisoned(&connection_slot) = Some(connection.clone());
    let _slot_guard = SlotGuard(connection_slot);
    let verified = match transport::peer_certificate(&connection)
        .ok()
        .and_then(CertDer::new)
    {
        Some(cert) => cert,
        None => {
            guard.fail(StateFailure::IdentityChanged);
            connection.close(omamic_core::protocol::close::ENDED, b"closed");
            quinn_endpoint.close(omamic_core::protocol::close::ENDED, b"closed");
            return;
        }
    };
    let _ = evt_tx.send(PhoneEvent::Connected {
        conn,
        op,
        verified_cert: verified,
        endpoint: target,
    });
    guard.on_connected();
    let stream = match tokio::time::timeout(Duration::from_secs(5), connection.open_bi()).await {
        Ok(Ok(stream)) => stream,
        _ => {
            guard.report(CloseCode::Failed);
            connection.close(omamic_core::protocol::close::ENDED, b"closed");
            quinn_endpoint.close(omamic_core::protocol::close::ENDED, b"closed");
            return;
        }
    };
    let mut control = Control::new(stream);
    loop {
        tokio::select! {
            biased;
            cmd = writer_rx.recv() => {
                match cmd {
                    Some(ConnCmd::Frame(bytes)) => {
                        if let Err(error) = control.write_frame(&bytes).await {
                            guard.report(close_code_for(&connection, &*error));
                            break;
                        }
                    }
                    Some(ConnCmd::Close) => {
                        let _ = control.send.finish();
                        let _ = tokio::time::timeout(
                            Duration::from_millis(500),
                            control.send.stopped(),
                        )
                        .await;
                        break;
                    }
                    None => break,
                }
            }
            datagram = connection.read_datagram() => {
                match datagram {
                    Ok(bytes) => {
                        if *lock_unpoisoned(&active_conn) == Some(conn) {
                            let _ = playback_tx.try_send(bytes.to_vec());
                        }
                    }
                    Err(error) => {
                        guard.report(map_close_code(&error));
                        break;
                    }
                }
            }
            frame = control.read_frame() => {
                match frame {
                    Ok(payload) => match wire::decode_server(&frame_payload(&payload)) {
                        Ok(record) => {
                            let _ = evt_tx.send(PhoneEvent::RpcReply { conn, record });
                        }
                        Err(_) => {
                            guard.report(CloseCode::Failed);
                            break;
                        }
                    },
                    Err(error) => {
                        if let Some(reason) = connection.close_reason() {
                            guard.report(map_close_code(&reason));
                            break;
                        }
                        if is_clean_control_eof(&*error) {
                            let _ = tokio::time::timeout(
                                Duration::from_millis(300),
                                connection.closed(),
                            )
                            .await;
                            let code = connection
                                .close_reason()
                                .map(|reason| map_close_code(&reason))
                                .unwrap_or(CloseCode::Ended);
                            guard.report(code);
                        } else {
                            guard.report(close_code_of(&*error));
                        }
                        break;
                    }
                }
            }
        }
    }
    guard.report(CloseCode::Ended);
    connection.close(omamic_core::protocol::close::ENDED, b"closed");
    quinn_endpoint.close(omamic_core::protocol::close::ENDED, b"closed");
}
struct LoopArgs {
    core: PhoneCore,
    cmd_rx: mpsc::UnboundedReceiver<Cmd>,
    evt_rx: mpsc::UnboundedReceiver<PhoneEvent>,
    evt_tx: mpsc::UnboundedSender<PhoneEvent>,
    published: Arc<Published>,
    shared: Arc<OboeShared>,
    silenced: Arc<AtomicBool>,
    audio_gen: Arc<AtomicU64>,
    active_quinn: Arc<Mutex<Option<quinn::Connection>>>,
    shutdown_notify: Arc<Notify>,
    storage: Arc<dyn RegistryStorage>,
}

async fn run_loop(args: LoopArgs) {
    let LoopArgs {
        core,
        mut cmd_rx,
        mut evt_rx,
        evt_tx,
        published,
        shared,
        silenced,
        audio_gen,
        active_quinn,
        shutdown_notify,
        storage,
    } = args;
    let (persist_tx, mut persist_rx) = mpsc::unbounded_channel::<(u64, Vec<u8>)>();
    let persist_evt = evt_tx.clone();
    let persist_task = tokio::spawn(async move {
        while let Some((seq, blob)) = persist_rx.recv().await {
            let storage = storage.clone();
            let succeeded = matches!(
                tokio::task::spawn_blocking(move || storage.save(blob)).await,
                Ok(Ok(()))
            );
            if succeeded {
                let _ = persist_evt.send(PhoneEvent::RegistryPersisted { seq });
            } else {
                let _ = persist_evt.send(PhoneEvent::RegistryPersistFailed { seq });
            }
        }
    });
    let latest_audio_op = Arc::new(AtomicU64::new(0));
    let oboe = OboeHandle::spawn_with_controls(
        evt_tx.clone(),
        shared,
        silenced,
        audio_gen,
        latest_audio_op,
    );
    let active_conn = Arc::new(Mutex::new(None));
    let mut state = EngineLoop {
        core,
        conns: BTreeMap::new(),
        dials: BTreeMap::new(),
        active_conn,
        next_conn: 1,
        oboe,
        persist_tx: Some(persist_tx),
        evt_tx: evt_tx.clone(),
        deferred: VecDeque::new(),
        published: published.clone(),
        active_quinn,
        playback_gain: 1.0,
        active_audio_gen: 0,
        started_at: Instant::now(),
    };
    state.publish();
    'outer: loop {
        let deadline = match state.core.next_deadline() {
            Some(deadline) => {
                let now = state.now().0;
                Duration::from_millis(deadline.0.saturating_sub(now))
            }
            None => Duration::from_secs(3600),
        };
        tokio::select! {
            biased;
            _ = shutdown_notify.notified() => {
                break 'outer;
            }
            _ = tokio::time::sleep(deadline) => {
                state.apply(PhoneEvent::DeadlineReached);
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(cmd) => {
                        if !state.handle_cmd(cmd) {
                            break 'outer;
                        }
                    }
                    None => break 'outer,
                }
            }
            evt = evt_rx.recv() => {
                match evt {
                    Some(event) => state.apply(event),
                    None => break 'outer,
                }
            }
        }
        while let Some(event) = state.deferred.pop_front() {
            state.apply(event);
        }
    }
    state.oboe.silence_and_invalidate();
    state.oboe.shutdown().await;
    let handles: Vec<ConnHandle> = std::mem::take(&mut state.conns).into_values().collect();
    for handle in &handles {
        let _ = handle.writer.try_send(ConnCmd::Close);
    }
    let _ = tokio::time::timeout(Duration::from_secs(1), async move {
        for handle in handles {
            let _ = handle.task.await;
        }
    })
    .await;
    state.persist_tx.take();
    match tokio::time::timeout(Duration::from_secs(5), persist_task).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            crate::platform::log_warning(&format!("registry persist task failed: {error}"));
        }
        Err(_) => crate::platform::log_warning("registry persist drain timed out"),
    }
    published.close();
}
#[cfg(test)]
mod tests {
    use super::*;
    use omamic_core::media::codec::Encoder as MediaEncoder;
    use omamic_core::protocol::{Config as MediaConfig, Stream as MediaStream};
    use omamic_state::desktop::{
        DesktopConfig, DesktopCore, DesktopEffect, DesktopEvent, PeerSourceId,
    };
    use omamic_state::trust::{SavedPeer, TrustStore};
    use omamic_state::types::{
        CertDer as StateCertDer, DisplayName as StateDisplayName, EndpointList, EndpointText,
        Epoch as StateEpoch, MonoMs as StateMonoMs, PairToken as StatePairToken, PersistedSettings,
        PlatformText, SuppressionList, UnixSecs as StateUnixSecs,
        VoiceRuntime as StateVoiceRuntime,
    };
    use omamic_state::wire::{decode_client, encode_server};
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

    #[derive(Clone, Default)]
    struct MemStorage {
        saved: Arc<Mutex<Vec<Vec<u8>>>>,
        fail: Arc<AtomicBool>,
    }
    impl MemStorage {
        fn set_fail(&self, fail: bool) {
            self.fail.store(fail, Ordering::Relaxed);
        }
        fn count(&self) -> usize {
            lock_unpoisoned(&self.saved).len()
        }
        fn registries(&self) -> Vec<PhoneRegistry> {
            lock_unpoisoned(&self.saved)
                .iter()
                .filter_map(|blob| serde_json::from_slice(blob).ok())
                .collect()
        }
    }
    impl RegistryStorage for MemStorage {
        fn save(&self, blob: Vec<u8>) -> Result<(), Failure> {
            if self.fail.load(Ordering::Relaxed) {
                return Err(Failure::Internal {
                    detail: "storage failure".to_string(),
                });
            }
            lock_unpoisoned(&self.saved).push(blob);
            Ok(())
        }
    }

    fn gen_cert() -> (Vec<u8>, Vec<u8>) {
        let generated =
            rcgen::generate_simple_self_signed(vec!["omamic.local".to_string()]).unwrap();
        (
            generated.cert.der().to_vec(),
            generated.signing_key.serialize_der(),
        )
    }

    fn fingerprint_hex(der: &[u8]) -> String {
        StateCertDer::new(der.to_vec())
            .unwrap()
            .fingerprint()
            .to_string()
    }

    enum ServerCmd {
        Frame(Vec<u8>),
        Close(u32),
        FinOnly,
        TruncatedFin,
        Playback(Vec<u8>),
    }

    enum ServerIn {
        Wire {
            conn: ConnId,
            record: omamic_state::wire::ClientRecord,
        },
        Datagram {
            conn: ConnId,
            bytes: Vec<u8>,
        },
        Gone {
            conn: ConnId,
        },
    }

    #[derive(Clone)]
    struct DesktopHandle {
        addr: SocketAddr,
        fp_hex: String,
        inject: mpsc::UnboundedSender<DesktopEvent>,
        mic_datagrams: Arc<AtomicU64>,
        playback_sent: Arc<AtomicU64>,
        pair_requests: Arc<AtomicU64>,
        mic_epoch: Arc<Mutex<Option<u32>>>,
        phone_certs: Arc<Mutex<BTreeMap<ConnId, StateCertDer>>>,
        pair_names: Arc<Mutex<Vec<String>>>,
        close_now: mpsc::UnboundedSender<u32>,
        graceful_fin: mpsc::UnboundedSender<()>,
        truncated_fin: mpsc::UnboundedSender<()>,
        lease_conn_shared: Arc<Mutex<Option<ConnId>>>,
        mic_conns: Arc<Mutex<BTreeMap<ConnId, u64>>>,
    }

    impl DesktopHandle {
        fn set_qr(&self, token_hex: &str) {
            self.inject
                .send(DesktopEvent::QrTokenSet {
                    token: StatePairToken::new(token_hex.to_string()).unwrap(),
                    expires_at: StateMonoMs(1 << 62),
                })
                .unwrap();
        }
        fn mic_counter(&self) -> u64 {
            self.mic_datagrams.load(AtomicOrdering::Relaxed)
        }
    }

    struct Harness {
        core: DesktopCore,
        writers: BTreeMap<ConnId, mpsc::Sender<ServerCmd>>,
        started_at: Instant,
        queue: VecDeque<DesktopEvent>,
        mic_epoch: Option<StateEpoch>,
        playback_epoch: Option<StateEpoch>,
        lease_conn: Option<ConnId>,
        playback_encoder: Option<MediaEncoder>,
        mic_datagrams: Arc<AtomicU64>,
        playback_sent: Arc<AtomicU64>,
        pair_requests: Arc<AtomicU64>,
        mic_epoch_shared: Arc<Mutex<Option<u32>>>,
        lease_conn_shared: Arc<Mutex<Option<ConnId>>>,
    }

    impl Harness {
        fn now(&self) -> StateMonoMs {
            StateMonoMs(self.started_at.elapsed().as_millis() as u64)
        }
        fn wall(&self) -> StateUnixSecs {
            StateUnixSecs(1_700_000_000)
        }
        fn drive_event(&mut self, event: DesktopEvent) {
            self.queue.push_back(event);
            while let Some(event) = self.queue.pop_front() {
                let now = self.now();
                let wall = self.wall();
                let effects = self.core.handle(now, wall, event);
                for effect in effects {
                    self.execute(effect);
                }
            }
        }
        fn execute(&mut self, effect: DesktopEffect) {
            match effect {
                DesktopEffect::Send { conn, record } => {
                    if let Ok(framed) = encode_server(&record)
                        && framed.len() > 4
                        && let Some(writer) = self.writers.get(&conn)
                    {
                        let _ = writer.try_send(ServerCmd::Frame(framed[4..].to_vec()));
                    }
                }
                DesktopEffect::CloseConnection { conn, code } => {
                    if let Some(writer) = self.writers.get(&conn) {
                        let _ = writer.try_send(ServerCmd::Close(code.wire_value()));
                    }
                }
                DesktopEffect::GenerateServerNonce { op } => {
                    let mut nonce = [0u8; 32];
                    for (index, byte) in nonce.iter_mut().enumerate() {
                        *byte = (op.0 as u8).wrapping_add(index as u8).wrapping_add(1);
                    }
                    self.queue
                        .push_back(DesktopEvent::ServerNonceGenerated { op, nonce });
                }
                DesktopEffect::PersistTrust { op, .. } => {
                    self.queue
                        .push_back(DesktopEvent::TrustPersisted { op, result: Ok(()) });
                }
                DesktopEffect::PersistSettings { op, .. } => {
                    self.queue
                        .push_back(DesktopEvent::SettingsPersisted { op, result: Ok(()) });
                }
                DesktopEffect::SpawnVoiceWorker { op, .. }
                | DesktopEffect::PrepareVoiceWorker { op, .. } => {
                    self.queue.push_back(DesktopEvent::MicWorkerReady { op });
                }
                DesktopEffect::RequestHumanApproval { op, .. } => {
                    self.queue.push_back(DesktopEvent::HumanApproved { op });
                }
                DesktopEffect::ReleaseAudioHardware { session_op }
                | DesktopEffect::ForceResetAudioHardware { session_op } => {
                    self.queue
                        .push_back(DesktopEvent::AudioHardwareReleased { session_op });
                }
                DesktopEffect::OpenRoute { op, .. } => {
                    self.queue
                        .push_back(DesktopEvent::RouteOpened { op, result: Ok(()) });
                }
                DesktopEffect::AcquireAudioHardware { .. } => {
                    self.lease_conn = self.core.snapshot().lease_owner;
                    *lock_unpoisoned(&self.lease_conn_shared) = self.lease_conn;
                }
                DesktopEffect::StartMicStream { op, epoch, .. } => {
                    self.mic_epoch = Some(epoch);
                    *lock_unpoisoned(&self.mic_epoch_shared) = Some(epoch.get().get());
                    self.queue
                        .push_back(DesktopEvent::MicStreamStarted { op, result: Ok(()) });
                }
                DesktopEffect::StopMicStream => {
                    self.mic_epoch = None;
                    *lock_unpoisoned(&self.mic_epoch_shared) = None;
                }
                DesktopEffect::StartPlaybackStream { op, epoch } => {
                    self.playback_epoch = Some(epoch);
                    self.playback_encoder = MediaEncoder::try_new(MediaConfig {
                        stream: MediaStream::Playback,
                        epoch: epoch.get(),
                    })
                    .ok();
                    if self.core.snapshot().lease_owner.is_some() {
                        self.lease_conn = self.core.snapshot().lease_owner;
                    }
                    self.queue
                        .push_back(DesktopEvent::PlaybackStreamStarted { op, result: Ok(()) });
                }
                DesktopEffect::StopPlaybackStream => {
                    self.playback_epoch = None;
                    self.playback_encoder = None;
                }
                DesktopEffect::RetireVoiceWorker { .. }
                | DesktopEffect::SwapVoiceWorker { .. }
                | DesktopEffect::ConfigureVoiceWorker { .. }
                | DesktopEffect::CancelHumanApproval { .. }
                | DesktopEffect::ResumeNetworkAndAudio => {}
            }
        }
        fn on_datagram(&mut self, bytes: &[u8]) -> bool {
            if bytes.len() > 20
                && bytes.get(2..4) == Some(&[0, 1])
                && let Some(epoch) = self.mic_epoch
            {
                let seen = u32::from_be_bytes(bytes[4..8].try_into().unwrap());
                if seen == epoch.get().get() {
                    self.mic_datagrams.fetch_add(1, AtomicOrdering::Relaxed);
                    return true;
                }
            }
            false
        }
        fn on_tick(&mut self) {
            if let Some(deadline) = self.core.next_deadline()
                && self.now().0 >= deadline.0
            {
                self.drive_event(DesktopEvent::DeadlineReached);
            }
            if self.playback_epoch.is_some()
                && let (Some(encoder), Some(conn)) =
                    (self.playback_encoder.as_mut(), self.lease_conn)
                && let Some(writer) = self.writers.get(&conn)
            {
                let mut packet = [0u8; omamic_core::protocol::MAX_DATAGRAM];
                let pcm = [0.2f32; omamic_core::protocol::FRAME * 2];
                if let Ok(size) =
                    encoder.encode(&pcm, &mut packet, omamic_core::protocol::MAX_DATAGRAM)
                {
                    let _ = writer.try_send(ServerCmd::Playback(packet[..size].to_vec()));
                    self.playback_sent.fetch_add(1, AtomicOrdering::Relaxed);
                }
            }
        }
    }

    async fn conn_task(
        connection: quinn::Connection,
        conn: ConnId,
        in_tx: mpsc::UnboundedSender<ServerIn>,
        mut cmd_rx: mpsc::Receiver<ServerCmd>,
        mut control: Control,
    ) {
        loop {
            tokio::select! {
                biased;
                cmd = cmd_rx.recv() => {
                    match cmd {
                        Some(ServerCmd::Frame(payload)) => {
                            if control.write_frame(&payload).await.is_err() {
                                break;
                            }
                        }
                        Some(ServerCmd::Close(code)) => {
                            connection.close(quinn::VarInt::from_u32(code), b"closed");
                            break;
                        }
                        Some(ServerCmd::FinOnly) => {
                            if let Ok(framed) = encode_server(&omamic_state::wire::ServerRecord::Push {
                                message: omamic_state::wire::ServerPush::Status {
                                    revision: omamic_state::types::Revision(0),
                                    running: omamic_state::wire::RunningStreams::default(),
                                },
                            }) && framed.len() > 4
                            {
                                let _ = control.write_frame(&framed[4..]).await;
                            }
                            let _ = control.send.finish();
                            // Keep the connection open: the phone must map the
                            // clean control-stream EOF to Ended without a close code.
                        }
                        Some(ServerCmd::TruncatedFin) => {
                            let _ = control.send.write_all(&[0u8, 0]).await;
                            let _ = control.send.finish();
                        }
                        Some(ServerCmd::Playback(bytes)) => {
                            let _ = connection.send_datagram(bytes.into());
                        }
                        None => break,
                    }
                }
                datagram = connection.read_datagram() => {
                    match datagram {
                        Ok(bytes) => {
                            let _ = in_tx.send(ServerIn::Datagram { conn, bytes: bytes.to_vec() });
                        }
                        Err(_) => break,
                    }
                }
                frame = control.read_frame() => {
                    match frame {
                        Ok(payload) => match decode_client(&frame_payload(&payload)) {
                            Ok(record) => {
                                let _ = in_tx.send(ServerIn::Wire { conn, record });
                            }
                            Err(_) => break,
                        },
                        Err(_) => break,
                    }
                }
            }
        }
        connection.close(omamic_core::protocol::close::ENDED, b"closed");
        let _ = in_tx.send(ServerIn::Gone { conn });
    }

    async fn start_desktop_inner(
        cert_der: Vec<u8>,
        key_der: Vec<u8>,
        trust: TrustStore,
    ) -> DesktopHandle {
        let config = DesktopConfig {
            desktop_cert: StateCertDer::new(cert_der.clone()).unwrap(),
            trusted_mode: false,
            mic_available: true,
            voice_runtime: StateVoiceRuntime::Off,
            platform: PlatformText::new("Test").unwrap(),
            name: EndpointText::new("TestPC").unwrap(),
            endpoints: EndpointList::new(Vec::new()).unwrap(),
            suppression_algorithms: SuppressionList::new(Vec::new()).unwrap(),
            persisted: PersistedSettings::default(),
        };
        let endpoint = transport::server_endpoint_v3(
            transport::server_v3(cert_der.clone(), key_der).unwrap(),
            "127.0.0.1:0".parse().unwrap(),
        )
        .unwrap();
        let addr = endpoint.local_addr().unwrap();
        let (in_tx, mut in_rx) = mpsc::unbounded_channel::<ServerIn>();
        let (inject_tx, mut inject_rx) = mpsc::unbounded_channel::<DesktopEvent>();
        let mic_datagrams = Arc::new(AtomicU64::new(0));
        let playback_sent = Arc::new(AtomicU64::new(0));
        let pair_requests = Arc::new(AtomicU64::new(0));
        let mic_epoch_shared = Arc::new(Mutex::new(None));
        let phone_certs = Arc::new(Mutex::new(BTreeMap::new()));
        let pair_names = Arc::new(Mutex::new(Vec::new()));
        let (close_now, mut close_rx) = mpsc::unbounded_channel::<u32>();
        let (graceful_fin, mut fin_rx) = mpsc::unbounded_channel::<()>();
        let (truncated_fin, mut truncated_rx) = mpsc::unbounded_channel::<()>();
        let lease_conn_shared = Arc::new(Mutex::new(None));
        let mic_conns = Arc::new(Mutex::new(BTreeMap::new()));
        let mut harness = Harness {
            core: DesktopCore::new(config, trust),
            writers: BTreeMap::new(),
            started_at: Instant::now(),
            queue: VecDeque::new(),
            mic_epoch: None,
            playback_epoch: None,
            lease_conn: None,
            playback_encoder: None,
            mic_datagrams: mic_datagrams.clone(),
            playback_sent: playback_sent.clone(),
            pair_requests: pair_requests.clone(),
            mic_epoch_shared: mic_epoch_shared.clone(),
            lease_conn_shared: lease_conn_shared.clone(),
        };
        let handle = DesktopHandle {
            addr,
            fp_hex: fingerprint_hex(&cert_der),
            inject: inject_tx.clone(),
            mic_datagrams: mic_datagrams.clone(),
            playback_sent: playback_sent.clone(),
            pair_requests: pair_requests.clone(),
            mic_epoch: mic_epoch_shared.clone(),
            phone_certs: phone_certs.clone(),
            pair_names: pair_names.clone(),
            close_now,
            graceful_fin,
            truncated_fin,
            lease_conn_shared,
            mic_conns: mic_conns.clone(),
        };
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(10));
            let mut next_id = 1u64;
            loop {
                tokio::select! {
                    biased;
                    incoming = endpoint.accept() => {
                        let Some(incoming) = incoming else { break };
                        let Ok(connection) = incoming.await else { continue };
                        let conn = ConnId(next_id);
                        next_id += 1;
                        let cert_bytes = transport::peer_certificate(&connection)
                            .unwrap_or_default();
                        let cert = StateCertDer::new(cert_bytes.clone())
                            .unwrap_or_else(|| StateCertDer::new(vec![1]).unwrap());
                        lock_unpoisoned(&phone_certs).insert(conn, cert.clone());
                        let accepted = match connection.accept_bi().await {
                            Ok(stream) => stream,
                            Err(_) => continue,
                        };
                        let (writer, writer_rx) = mpsc::channel(64);
                        harness.writers.insert(conn, writer);
                        let task_in = in_tx.clone();
                        tokio::spawn(conn_task(
                            connection,
                            conn,
                            task_in,
                            writer_rx,
                            Control::new(accepted),
                        ));
                        harness.drive_event(DesktopEvent::ConnectionOpened {
                            conn,
                            cert,
                            source: PeerSourceId(conn.0),
                        });
                        harness.drive_event(DesktopEvent::ConnectionAuthenticated { conn });
                    }
                    event = in_rx.recv() => {
                        match event {
                            Some(ServerIn::Wire { conn, record }) => {
                                if let omamic_state::wire::ClientMessage::PairRequest { name, .. } =
                                    &record.message
                                {
                                    harness.pair_requests.fetch_add(1, AtomicOrdering::Relaxed);
                                    lock_unpoisoned(&pair_names)
                                        .push(name.as_str().to_string());
                                }
                                harness.drive_event(DesktopEvent::WireIn { conn, record });
                            }
                            Some(ServerIn::Datagram { conn, bytes }) => {
                                if harness.on_datagram(&bytes) {
                                    *lock_unpoisoned(&mic_conns).entry(conn).or_default() += 1;
                                }
                            }
                            Some(ServerIn::Gone { conn }) => {
                                harness.writers.remove(&conn);
                                harness.drive_event(DesktopEvent::Disconnected { conn });
                            }
                            None => break,
                        }
                    }
                    event = inject_rx.recv() => {
                        match event {
                            Some(event) => harness.drive_event(event),
                            None => break,
                        }
                    }
                    code = close_rx.recv() => {
                        if let Some(code) = code {
                            for writer in harness.writers.values() {
                                let _ = writer.try_send(ServerCmd::Close(code));
                            }
                        } else {
                            break;
                        }
                    }
                    truncated = truncated_rx.recv() => {
                        if truncated.is_some() {
                            for writer in harness.writers.values() {
                                let _ = writer.try_send(ServerCmd::TruncatedFin);
                            }
                        } else {
                            break;
                        }
                    }
                    fin = fin_rx.recv() => {
                        if fin.is_some() {
                            for writer in harness.writers.values() {
                                let _ = writer.try_send(ServerCmd::FinOnly);
                            }
                        } else {
                            break;
                        }
                    }
                    _ = tick.tick() => {
                        harness.on_tick();
                    }
                }
            }
        });
        handle
    }

    fn start_desktop_with(cert_der: Vec<u8>, key_der: Vec<u8>, trust: TrustStore) -> DesktopHandle {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let handle = start_desktop_inner(cert_der, key_der, trust).await;
                let _ = tx.send(handle);
                std::future::pending::<()>().await;
            });
        });
        rx.recv().unwrap()
    }

    fn start_desktop(trust: TrustStore) -> DesktopHandle {
        let (cert, key) = gen_cert();
        start_desktop_with(cert, key, trust)
    }

    fn wait_until<F: FnMut(&PhoneStateSnapshot) -> bool>(
        engine: &PhoneEngine,
        mut pred: F,
        what: &str,
    ) -> PhoneStateSnapshot {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let snapshot = engine.snapshot();
            if pred(&snapshot) {
                return snapshot;
            }
            if Instant::now() > deadline {
                panic!("timeout waiting for {what}: {snapshot:?}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_counter(counter: &AtomicU64, min: u64, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if counter.load(AtomicOrdering::Relaxed) >= min {
                return;
            }
            if Instant::now() > deadline {
                panic!("timeout waiting for {what}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn shutdown_bounded(engine: &Arc<PhoneEngine>) {
        let engine = engine.clone();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            engine.shutdown();
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(15))
            .expect("engine shutdown must be bounded");
    }

    fn pair_engine(
        storage: MemStorage,
        desktop: &DesktopHandle,
        token_hex: &str,
    ) -> Arc<PhoneEngine> {
        let engine = PhoneEngine::new(None, Box::new(storage)).unwrap();
        engine
            .pair(PairingRequest {
                endpoint: desktop.addr,
                expected_fingerprint: Some(desktop.fp_hex.clone()),
                desktop_name: "TestPC".to_string(),
                phone_name: "TestPhone".to_string(),
                trust: PairTrust::CameraQr {
                    token: token_hex.to_string(),
                },
            })
            .expect("pair accepted");
        engine
    }

    #[test]
    fn phone_engine_v3_next_snapshot_wakes_and_advances_version() {
        let engine = PhoneEngine::new(None, Box::new(MemStorage::default())).unwrap();
        let initial = engine.snapshot();
        let reader_engine = engine.clone();
        let reader = std::thread::spawn(move || reader_engine.next_snapshot(initial.version));
        while !engine.published.entered_wait.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        engine.stop();
        let next = reader
            .join()
            .expect("snapshot reader thread")
            .expect("next_snapshot wakes after an engine command");
        assert!(
            next.version > initial.version,
            "snapshot version must strictly advance: {} -> {}",
            initial.version,
            next.version
        );
        shutdown_bounded(&engine);
    }

    #[test]
    fn changes_audio_path_only_when_the_open_device_changes() {
        let base = AudioSettings::default();
        assert!(!changes_audio_path(
            base.clone(),
            AudioSettings {
                muted: true,
                playback_gain: 0.5,
                takeover: Some(1),
                ..base.clone()
            }
        ));
        for next in [
            AudioSettings {
                mic: true,
                ..base.clone()
            },
            AudioSettings {
                playback: true,
                ..base.clone()
            },
            AudioSettings {
                source: 6,
                ..base.clone()
            },
            AudioSettings {
                input: 1,
                ..base.clone()
            },
            AudioSettings {
                output: 1,
                ..base.clone()
            },
            AudioSettings {
                raw_supported: true,
                ..base.clone()
            },
        ] {
            assert!(changes_audio_path(base.clone(), next));
        }
    }

    #[test]
    fn phone_engine_v3_pair_persist_connect_and_stream_duplex() {
        let desktop = start_desktop(TrustStore::new());
        let token = "0123456789abcdef0123456789abcdef";
        desktop.set_qr(token);
        let storage = MemStorage::default();
        let engine = pair_engine(storage.clone(), &desktop, token);
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
            },
            "pairing committed and selected",
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let found = storage.registries().iter().any(|registry| {
                registry.selected().map(|fp| fp.to_string()) == Some(desktop.fp_hex.clone())
                    && registry
                        .saved()
                        .iter()
                        .any(|saved| saved.fingerprint().to_string() == desktop.fp_hex)
            });
            if found {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "persisted registry must contain the paired desktop"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        engine.start(AudioSettings {
            mic: true,
            playback: true,
            ..AudioSettings::default()
        });
        wait_counter(&desktop.mic_datagrams, 5, "mic Opus datagrams");
        wait_counter(&desktop.playback_sent, 5, "playback Opus datagrams");
        let snap = wait_until(
            &engine,
            |s| s.mic == DirectionView::Running && s.playback == DirectionView::Running,
            "duplex running",
        );
        assert!(
            snap.listening_stats.is_some(),
            "playback stats reach the engine: {snap:?}"
        );
        engine.set_muted(true);
        let mute_deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if lock_unpoisoned(&desktop.mic_epoch).is_none() {
                break;
            }
            assert!(
                Instant::now() < mute_deadline,
                "mute must stop the mic stream"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(300));
        let muted_count = desktop.mic_counter();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(
            desktop.mic_counter(),
            muted_count,
            "muted mic must send no datagrams"
        );
        engine.set_muted(false);
        wait_until(
            &engine,
            |s| s.mic == DirectionView::Running,
            "mic running after unmute",
        );
        wait_counter(&desktop.mic_datagrams, muted_count + 3, "mic after unmute");
        shutdown_bounded(&engine);
    }

    #[test]
    fn phone_engine_v3_mitm_cert_rejected_before_pair_request() {
        let desktop = start_desktop(TrustStore::new());
        let storage = MemStorage::default();
        let engine = PhoneEngine::new(None, Box::new(storage.clone())).unwrap();
        let blobs_before = storage.count();
        let wrong = gen_cert();
        engine
            .pair(PairingRequest {
                endpoint: desktop.addr,
                expected_fingerprint: Some(fingerprint_hex(&wrong.0)),
                desktop_name: "TestPC".to_string(),
                phone_name: "TestPhone".to_string(),
                trust: PairTrust::RequireUserConfirm,
            })
            .expect("pair accepted");
        wait_until(
            &engine,
            |s| s.error == Some(Failure::IdentityChanged) && s.pairing == PairingView::Idle,
            "MITM fingerprint rejected",
        );
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(
            desktop.pair_requests.load(AtomicOrdering::Relaxed),
            0,
            "no PairRequest may reach an unverified peer"
        );
        assert_eq!(
            storage.count(),
            blobs_before,
            "storage must not mutate with the MITM certificate"
        );
        shutdown_bounded(&engine);
    }

    #[test]
    fn phone_engine_v3_migrates_legacy_v2_registry_and_connects() {
        let (phone_cert, phone_key) = gen_cert();
        let (desktop_cert, desktop_key) = gen_cert();
        let trust = TrustStore::from_persisted(vec![SavedPeer::new(
            StateCertDer::new(phone_cert.clone()).unwrap(),
            StateDisplayName::new("TestPhone").unwrap(),
            StateUnixSecs(1),
        )])
        .unwrap();
        let desktop = start_desktop_with(desktop_cert.clone(), desktop_key, trust);
        let v2 = serde_json::json!({
            "registry_version": 1,
            "certificate": phone_cert,
            "private_key": phone_key,
            "desktop": desktop_cert,
            "endpoint": desktop.addr.to_string(),
            "known_desktops": [{
                "name": "TestPC",
                "certificate": desktop_cert,
                "endpoint": desktop.addr.to_string(),
            }],
        });
        let storage = MemStorage::default();
        let engine = PhoneEngine::new(
            Some(serde_json::to_vec(&v2).unwrap()),
            Box::new(storage.clone()),
        )
        .unwrap();
        wait_until(
            &engine,
            |s| s.selected.as_deref() == Some(desktop.fp_hex.as_str()),
            "migrated desktop selected",
        );
        engine.connect();
        wait_until(
            &engine,
            |s| {
                matches!(
                    &s.connection,
                    ConnectionView::Connected { fingerprint, .. }
                        if fingerprint == &desktop.fp_hex
                )
            },
            "migrated desktop connected over v3",
        );
        shutdown_bounded(&engine);
    }

    #[test]
    fn phone_engine_v3_cancel_pair_aborts_cleanly_without_disturbing_live_session() {
        let desktop_a = start_desktop(TrustStore::new());
        let desktop_b = start_desktop(TrustStore::new());
        let token = "fedcba9876543210fedcba9876543210";
        desktop_a.set_qr(token);
        let storage = MemStorage::default();
        let engine = pair_engine(storage, &desktop_a, token);
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop_a.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
            },
            "paired with desktop A",
        );
        engine.start(AudioSettings {
            mic: true,
            ..AudioSettings::default()
        });
        wait_until(
            &engine,
            |s| s.mic == DirectionView::Running,
            "mic running on A",
        );
        engine
            .pair(PairingRequest {
                endpoint: desktop_b.addr,
                expected_fingerprint: Some(desktop_b.fp_hex.clone()),
                desktop_name: "Desktop B".to_string(),
                phone_name: "TestPhone".to_string(),
                trust: PairTrust::RequireUserConfirm,
            })
            .expect("pair accepted");
        wait_until(
            &engine,
            |s| matches!(s.pairing, PairingView::Confirming { .. }),
            "pairing B awaiting confirmation",
        );
        engine.cancel_pair();
        let snap = wait_until(
            &engine,
            |s| {
                s.pairing == PairingView::Idle
                    && s.selected.as_deref() == Some(desktop_a.fp_hex.as_str())
            },
            "cancel returns pairing to idle",
        );
        assert_eq!(
            snap.mic,
            DirectionView::Running,
            "live session must survive"
        );
        assert!(matches!(
            &snap.connection,
            ConnectionView::Connected { fingerprint, .. } if fingerprint == &desktop_a.fp_hex
        ));
        shutdown_bounded(&engine);
    }

    #[test]
    fn phone_engine_v3_revoked_and_moved_close_codes_handled_cleanly() {
        // Revoked: the desktop forgets the phone mid-session.
        let desktop = start_desktop(TrustStore::new());
        let token = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        desktop.set_qr(token);
        let storage = MemStorage::default();
        let engine = pair_engine(storage, &desktop, token);
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
            },
            "paired for revoke test",
        );
        engine.start(AudioSettings {
            mic: true,
            ..AudioSettings::default()
        });
        wait_until(&engine, |s| s.mic == DirectionView::Running, "mic running");
        let phone_cert = lock_unpoisoned(&desktop.phone_certs)
            .values()
            .next()
            .cloned()
            .expect("desktop saw the phone certificate");
        desktop
            .inject
            .send(DesktopEvent::ForgetPhone { cert: phone_cert })
            .unwrap();
        wait_until(
            &engine,
            |s| s.connection == ConnectionView::Revoked && s.error == Some(Failure::Revoked),
            "revoked close code",
        );
        std::thread::sleep(Duration::from_millis(1200));
        assert_eq!(
            engine.snapshot().connection,
            ConnectionView::Revoked,
            "revoked phones must not reconnect-storm"
        );
        shutdown_bounded(&engine);

        // Moved: a second phone takes over the lease.
        let desktop2 = start_desktop(TrustStore::new());
        let token1 = "11111111111111111111111111111111";
        desktop2.set_qr(token1);
        let engine_a = pair_engine(MemStorage::default(), &desktop2, token1);
        wait_until(
            &engine_a,
            |s| {
                s.selected.as_deref() == Some(desktop2.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
            },
            "phone A paired",
        );
        engine_a.start(AudioSettings {
            mic: true,
            ..AudioSettings::default()
        });
        wait_until(
            &engine_a,
            |s| s.mic == DirectionView::Running,
            "phone A streaming",
        );
        let token2 = "22222222222222222222222222222222";
        desktop2.set_qr(token2);
        let engine_b = pair_engine(MemStorage::default(), &desktop2, token2);
        wait_until(
            &engine_b,
            |s| {
                s.selected.as_deref() == Some(desktop2.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
            },
            "phone B paired",
        );
        engine_b.start(AudioSettings {
            mic: true,
            ..AudioSettings::default()
        });
        let generation = wait_until(
            &engine_b,
            |s| s.ownership_generation.is_some(),
            "phone B learns the lease generation",
        )
        .ownership_generation
        .unwrap_or_default();
        engine_b.start(AudioSettings {
            mic: true,
            takeover: Some(generation),
            ..AudioSettings::default()
        });
        wait_until(
            &engine_b,
            |s| s.mic == DirectionView::Running,
            "phone B takes over",
        );
        wait_until(
            &engine_a,
            |s| s.error == Some(Failure::Moved),
            "phone A sees Moved",
        );
        shutdown_bounded(&engine_a);
        shutdown_bounded(&engine_b);
    }

    #[test]
    fn phone_engine_v3_preemptive_forgotten_and_moved_arrive_immediately_without_fin() {
        for (code, expect_revoked) in [
            (omamic_state::types::CloseCode::Forgotten, true),
            (omamic_state::types::CloseCode::Moved, false),
        ] {
            let desktop = start_desktop(TrustStore::new());
            let token = "0123456789abcdef0123456789abcdef";
            desktop.set_qr(token);
            let engine = pair_engine(MemStorage::default(), &desktop, token);
            wait_until(
                &engine,
                |s| {
                    s.selected.as_deref() == Some(desktop.fp_hex.as_str())
                        && s.pairing == PairingView::Idle
                        && matches!(s.connection, ConnectionView::Connected { .. })
                },
                "paired and connected before preemptive close",
            );
            desktop
                .close_now
                .send(code.wire_value())
                .expect("server accepts preemptive close command");
            if expect_revoked {
                let snap = wait_until(
                    &engine,
                    |s| {
                        s.connection == ConnectionView::Revoked && s.error == Some(Failure::Revoked)
                    },
                    "preemptive Forgotten arrives immediately",
                );
                assert_ne!(snap.error, Some(Failure::DesktopUnavailable));
            } else {
                let snap = wait_until(
                    &engine,
                    |s| s.error == Some(Failure::Moved),
                    "preemptive Moved arrives immediately",
                );
                assert_ne!(snap.error, Some(Failure::DesktopUnavailable));
            }
            shutdown_bounded(&engine);
        }
    }

    #[test]
    fn phone_engine_v3_graceful_fin_without_transport_error_maps_to_ended() {
        let desktop = start_desktop(TrustStore::new());
        let token = "0123456789abcdef0123456789abcdef";
        desktop.set_qr(token);
        let engine = pair_engine(MemStorage::default(), &desktop, token);
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
                    && matches!(s.connection, ConnectionView::Connected { .. })
            },
            "paired and connected before graceful FIN",
        );
        desktop
            .graceful_fin
            .send(())
            .expect("server accepts graceful FIN command");
        let snap = wait_until(
            &engine,
            |s| !matches!(s.connection, ConnectionView::Connected { .. }),
            "graceful control-stream FIN ends the session",
        );
        assert_eq!(
            snap.connection,
            ConnectionView::Idle,
            "clean EOF without a transport error must map to CloseCode::Ended"
        );
        assert_ne!(
            snap.error,
            Some(Failure::DesktopUnavailable),
            "clean control-stream FIN must not surface as Failed"
        );
        shutdown_bounded(&engine);
    }

    #[test]
    fn active_conn_ignores_same_fingerprint_pairing_connection() {
        let desktop = start_desktop(TrustStore::new());
        let token = "0123456789abcdef0123456789abcdef";
        desktop.set_qr(token);
        let engine = pair_engine(MemStorage::default(), &desktop, token);
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
                    && matches!(s.connection, ConnectionView::Connected { .. })
            },
            "initial pairing connected",
        );
        engine.disconnect();
        wait_until(
            &engine,
            |s| !matches!(s.connection, ConnectionView::Connected { .. }),
            "initial session disconnected",
        );
        engine
            .pair(PairingRequest {
                endpoint: desktop.addr,
                expected_fingerprint: Some(desktop.fp_hex.clone()),
                desktop_name: "TestPC".to_string(),
                phone_name: "TestPhone".to_string(),
                trust: PairTrust::RequireUserConfirm,
            })
            .expect("second pairing opens");
        wait_until(
            &engine,
            |s| matches!(s.pairing, PairingView::Confirming { .. }),
            "second pairing waits for confirmation",
        );
        engine.connect();
        wait_until(
            &engine,
            |s| {
                s.pairing != PairingView::Idle
                    && matches!(s.connection, ConnectionView::Connected { .. })
            },
            "active session connects while pairing stays open",
        );
        engine.start(AudioSettings {
            mic: true,
            ..AudioSettings::default()
        });
        wait_counter(
            &desktop.mic_datagrams,
            3,
            "mic datagrams on the active session",
        );
        let lease = lock_unpoisoned(&desktop.lease_conn_shared).expect("desktop lease owner");
        let senders: Vec<ConnId> = lock_unpoisoned(&desktop.mic_conns)
            .keys()
            .copied()
            .collect();
        assert_eq!(
            senders,
            vec![lease],
            "mic datagrams must come from the confirmed active connection, not the same-fingerprint pairing connection"
        );
        shutdown_bounded(&engine);
    }

    #[test]
    fn phone_engine_v3_manual_ip_tofu_pairs_and_saves_desktop_name() {
        let desktop = start_desktop(TrustStore::new());
        let storage = MemStorage::default();
        let engine = PhoneEngine::new(None, Box::new(storage.clone())).unwrap();
        engine
            .pair(PairingRequest {
                endpoint: desktop.addr,
                expected_fingerprint: None,
                desktop_name: "Omarchy Box".to_string(),
                phone_name: "Pixel".to_string(),
                trust: PairTrust::RequireUserConfirm,
            })
            .expect("manual-IP TOFU pair accepted");
        wait_until(
            &engine,
            |s| matches!(s.pairing, PairingView::Confirming { .. }),
            "manual-IP TOFU waits for human confirmation",
        );
        assert_eq!(
            lock_unpoisoned(&desktop.pair_names).as_slice(),
            ["Pixel".to_string()],
            "desktop receives the phone name"
        );
        assert!(
            storage
                .registries()
                .iter()
                .all(|registry| registry.saved().is_empty()),
            "manual-IP TOFU must not commit before confirmation"
        );
        engine.confirm_pair();
        let snap = wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
                    && s.desktop_routes.is_some()
            },
            "manual-IP TOFU commits and loads routes immediately",
        );
        assert!(matches!(snap.connection, ConnectionView::Connected { .. }));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let saved = storage
                .registries()
                .into_iter()
                .flat_map(|registry| registry.saved().to_vec())
                .find(|saved| saved.fingerprint().to_string() == desktop.fp_hex);
            if let Some(saved) = saved {
                assert_eq!(saved.name().as_str(), "Omarchy Box");
                assert_ne!(saved.name().as_str(), "Pixel");
                break;
            }
            assert!(
                Instant::now() < deadline,
                "persisted registry must save the desktop name"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        shutdown_bounded(&engine);
    }

    #[test]
    fn phone_engine_v3_forget_stops_stream_and_allows_repair_and_select() {
        let desktop_a = start_desktop(TrustStore::new());
        let desktop_b = start_desktop(TrustStore::new());
        let token_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let token_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        desktop_a.set_qr(token_a);
        desktop_b.set_qr(token_b);
        let storage = MemStorage::default();
        let engine = pair_engine(storage, &desktop_a, token_a);
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop_a.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
            },
            "paired with desktop A",
        );
        engine
            .pair(PairingRequest {
                endpoint: desktop_b.addr,
                expected_fingerprint: Some(desktop_b.fp_hex.clone()),
                desktop_name: "Desktop B".to_string(),
                phone_name: "TestPhone".to_string(),
                trust: PairTrust::CameraQr {
                    token: token_b.to_string(),
                },
            })
            .expect("pair B accepted");
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop_b.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
            },
            "paired with desktop B",
        );
        engine.select_desktop(desktop_a.fp_hex.clone());
        engine.start(AudioSettings {
            mic: true,
            ..AudioSettings::default()
        });
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop_a.fp_hex.as_str())
                    && s.mic == DirectionView::Running
            },
            "mic running on A",
        );
        wait_counter(&desktop_a.mic_datagrams, 3, "mic datagrams on A");
        engine.forget_desktop(desktop_a.fp_hex.clone());
        wait_until(
            &engine,
            |s| {
                s.selected.is_none()
                    && s.intent == AudioIntentView::Stopped
                    && s.mic == DirectionView::Stopped
            },
            "forget stops the A stream",
        );
        let stop_deadline = Instant::now() + Duration::from_secs(10);
        while lock_unpoisoned(&desktop_a.mic_epoch).is_some() {
            assert!(Instant::now() < stop_deadline, "desktop A mic must stop");
            std::thread::sleep(Duration::from_millis(10));
        }
        engine.select_desktop(desktop_b.fp_hex.clone());
        engine.connect();
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop_b.fp_hex.as_str())
                    && matches!(
                        &s.connection,
                        ConnectionView::Connected { fingerprint, .. }
                            if fingerprint == &desktop_b.fp_hex
                    )
            },
            "select B connects",
        );
        let repair_token = "cccccccccccccccccccccccccccccccc";
        desktop_a.set_qr(repair_token);
        engine
            .pair(PairingRequest {
                endpoint: desktop_a.addr,
                expected_fingerprint: Some(desktop_a.fp_hex.clone()),
                desktop_name: "Desktop A".to_string(),
                phone_name: "TestPhone".to_string(),
                trust: PairTrust::CameraQr {
                    token: repair_token.to_string(),
                },
            })
            .expect("repair pair accepted");
        let repaired = wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop_a.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
                    && s.saved
                        .iter()
                        .any(|saved| saved.fingerprint == desktop_a.fp_hex)
            },
            "forgotten desktop A repaired in same engine",
        );
        assert!(matches!(
            repaired.connection,
            ConnectionView::Connected { .. }
        ));
        shutdown_bounded(&engine);
    }

    #[test]
    fn phone_engine_v3_set_muted_does_not_reopen_audio_or_resurrect_stopped_session() {
        let desktop = start_desktop(TrustStore::new());
        let token = "dddddddddddddddddddddddddddddddd";
        desktop.set_qr(token);
        let engine = pair_engine(MemStorage::default(), &desktop, token);
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
                    && matches!(s.connection, ConnectionView::Connected { .. })
            },
            "paired before mute test",
        );
        engine.start(AudioSettings {
            mic: true,
            ..AudioSettings::default()
        });
        wait_until(
            &engine,
            |s| s.mic == DirectionView::Running,
            "mic running before mute",
        );
        assert_eq!(
            engine.shared.audio_opens.load(AtomicOrdering::Relaxed),
            1,
            "one audio open for the live session"
        );
        engine.set_muted(true);
        wait_until(
            &engine,
            |s| {
                s.intent == AudioIntentView::MicOnly { muted: true }
                    && s.mic == DirectionView::Stopped
            },
            "muted in place",
        );
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            engine.shared.audio_opens.load(AtomicOrdering::Relaxed),
            1,
            "muting must not reopen Oboe hardware"
        );
        engine.set_muted(false);
        wait_until(
            &engine,
            |s| s.mic == DirectionView::Running,
            "mic running after unmute",
        );
        assert_eq!(
            engine.shared.audio_opens.load(AtomicOrdering::Relaxed),
            1,
            "unmuting must not reopen Oboe hardware"
        );
        engine.stop();
        wait_until(
            &engine,
            |s| s.intent == AudioIntentView::Stopped && s.mic == DirectionView::Stopped,
            "stopped",
        );
        engine.set_muted(false);
        std::thread::sleep(Duration::from_millis(200));
        let snap = engine.snapshot();
        assert_eq!(snap.intent, AudioIntentView::Stopped);
        assert_eq!(snap.mic, DirectionView::Stopped);
        assert_eq!(
            engine.shared.audio_opens.load(AtomicOrdering::Relaxed),
            1,
            "muting/unmuting must never reopen audio"
        );
        shutdown_bounded(&engine);
    }

    #[test]
    fn start_with_changed_audio_path_reopens_hardware_including_raw_supported() {
        let desktop = start_desktop(TrustStore::new());
        let token = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
        desktop.set_qr(token);
        let engine = pair_engine(MemStorage::default(), &desktop, token);
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
                    && matches!(s.connection, ConnectionView::Connected { .. })
            },
            "paired before audio path change",
        );
        engine.start(AudioSettings {
            mic: true,
            ..AudioSettings::default()
        });
        wait_until(
            &engine,
            |s| {
                s.mic == DirectionView::Running
                    && s.audio.as_ref().is_some_and(|audio| audio.source == 6)
            },
            "mic running with default capture source",
        );
        wait_counter(&engine.shared.audio_opens, 1, "first audio open");
        assert_eq!(engine.shared.audio_opens.load(AtomicOrdering::Relaxed), 1);
        engine.start(AudioSettings {
            mic: true,
            raw_supported: true,
            ..AudioSettings::default()
        });
        wait_until(
            &engine,
            |s| {
                s.mic == DirectionView::Running
                    && s.audio.as_ref().is_some_and(|audio| audio.source == 9)
            },
            "mic running with raw capture source after path change",
        );
        wait_counter(
            &engine.shared.audio_opens,
            2,
            "audio reopened for path change",
        );
        assert_eq!(
            engine.shared.audio_opens.load(AtomicOrdering::Relaxed),
            2,
            "raw_supported change must reopen hardware exactly once"
        );
        shutdown_bounded(&engine);
    }

    #[test]
    fn shutdown_sets_silenced_immediately_and_stops_audio_before_conn_drain() {
        let desktop = start_desktop(TrustStore::new());
        let token = "ffffffffffffffffffffffffffffffff";
        desktop.set_qr(token);
        let engine = pair_engine(MemStorage::default(), &desktop, token);
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
                    && matches!(s.connection, ConnectionView::Connected { .. })
            },
            "paired before shutdown",
        );
        engine.start(AudioSettings {
            mic: true,
            ..AudioSettings::default()
        });
        wait_until(
            &engine,
            |s| s.mic == DirectionView::Running && s.audio.is_some(),
            "mic running before shutdown",
        );
        let initial = engine.snapshot().version;
        shutdown_bounded(&engine);
        assert!(
            engine.silenced.load(Ordering::Acquire),
            "shutdown must silence immediately"
        );
        assert!(matches!(
            engine.next_snapshot(initial),
            Err(Failure::EngineClosed)
        ));
        assert!(
            lock_unpoisoned(&engine.shared.info).is_none(),
            "audio telemetry must be cleared on shutdown"
        );
        assert_eq!(engine.shared.level.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn truncated_control_stream_maps_to_failed_not_ended() {
        let desktop = start_desktop(TrustStore::new());
        let token = "abababababababababababababababab";
        desktop.set_qr(token);
        let engine = pair_engine(MemStorage::default(), &desktop, token);
        wait_until(
            &engine,
            |s| {
                s.selected.as_deref() == Some(desktop.fp_hex.as_str())
                    && s.pairing == PairingView::Idle
                    && matches!(s.connection, ConnectionView::Connected { .. })
            },
            "paired and connected before truncated FIN",
        );
        desktop
            .truncated_fin
            .send(())
            .expect("server accepts truncated FIN command");
        let snap = wait_until(
            &engine,
            |s| !matches!(s.connection, ConnectionView::Connected { .. }),
            "truncated control stream ends the session",
        );
        assert_eq!(
            snap.error,
            Some(Failure::DesktopUnavailable),
            "mid-frame truncation must surface as Failed, not clean Ended"
        );
        assert_eq!(snap.connection, ConnectionView::Idle);
        shutdown_bounded(&engine);
    }

    #[test]
    fn registry_persist_failure_reports_local_storage_failed_and_clears_on_later_success() {
        let storage = MemStorage::default();
        let engine = PhoneEngine::new(None, Box::new(storage.clone())).unwrap();
        storage.set_fail(true);
        engine.forget_desktop("11".repeat(32));
        wait_until(
            &engine,
            |s| s.error == Some(Failure::LocalStorageFailed),
            "failed registry save reports LocalStorageFailed",
        );
        storage.set_fail(false);
        engine.forget_desktop("22".repeat(32));
        let snap = wait_until(
            &engine,
            |s| s.error.is_none(),
            "later successful registry save clears LocalStorageFailed",
        );
        assert_eq!(snap.error, None);
        shutdown_bounded(&engine);
    }
}
