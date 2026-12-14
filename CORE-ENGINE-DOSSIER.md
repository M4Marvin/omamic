# Omamic Core Engine Dossier — state types, control flow, seams, baseline

- **Repo:** `/home/marvin/codes/omamic` · **HEAD:** `1a05fd6` · **Date:** 2026-12-14
- **Companion:** `CORE-ENGINE-REPORT.md` (audit findings S/P-F/T-F/R-F/PH-F/A-F/X). This dossier is the code-grounded reference: verbatim type definitions and control-flow slices, consumer maps, testability seams, harness anatomy, dependency lists, and measured baseline. Finding IDs (S1, PH-F1, …) refer to the report.
- **Method:** read-only inspection of HEAD; baseline commands actually run (§5). Verbatim blocks are exact copies; telemetry counters in `Streaming` are compressed to one commented line (full fields at `stream.rs:150-168`).

---

## 1. Core state types & UniFFI boundary

### 1.1 Desktop (`crates/desktop/src/`)

**`server.rs:38-74` — `Demand`, `CaptureOperation`, `CaptureRoute`, `Ports`:**
```rust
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
pub struct Ports {
    pub mic: PcmProducer,
    pub mic_available: Arc<AtomicBool>,
    /// `None` while the chosen output is gone.
    pub capture: Option<CaptureRoute>,
    pub demand: rtrb::Consumer<Demand>,
    pub wake: Wake,
    pub reset: Arc<AtomicBool>,
    pub route: Route,
    /// The chosen output's label, to name it while it is gone.
    pub label: Option<String>,
    /// Marked changed whenever an output appears or goes away.
    pub outputs: tokio::sync::watch::Receiver<()>,
    pub revision: u64,
    pub voice: VoiceSettings,
    pub commands: crate::audio::CommandSender,
    pub command_slots: Arc<tokio::sync::Semaphore>,
    /// Pair phones without asking; from the saved settings or `--trusted`.
    pub trusted: bool,
    pub ui: Arc<crate::ui_state::UiState>,
}
```
`Ports::output()` (`server.rs:76-82`): `capture.as_ref().and_then(|c| c.resolved.borrow().clone())`.

**`ui_state.rs:35-54` — `UiState`** (header comment `:1-4`: Windows shell is the only reader; Linux drives same fields through server):
```rust
pub struct UiState {
    connected_phone: Mutex<Option<String>>,
    rtt_ms: AtomicU32,
    muted: AtomicBool,
    mic_level_bits: AtomicU32,
    mic_available: AtomicBool,
    paired_empty: AtomicBool,
    qr_token: Mutex<Option<QrToken>>,
    /// The pairing URI without a token, restored when the window closes.
    pairing_base: Mutex<Option<String>>,
    just_paired_phone: Mutex<Option<String>>,
    pairing_uri: Mutex<Option<String>>,
    pairing_endpoint: Mutex<Option<String>>,
    update_version: Mutex<Option<String>>,
    suspended: AtomicBool,
    power_tx: mpsc::UnboundedSender<PowerEvent>,
    power_rx: Mutex<Option<mpsc::UnboundedReceiver<PowerEvent>>>,
    refresh_cb: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}
```
`struct QrToken { token: String, expires_at: Instant }` (`:13-16`), `QR_TOKEN_TTL = 300s` (`:25`), `enum PowerEvent { Suspend, Resume }` (`:28-31`). Method signatures: `new(mic_available) -> Arc<Self>` `:56`, `set_refresh_callback` `:78`, `notify_ui` `:82`, `take_power_rx` `:91`, `send_power_event` `:95`, `set_connected(Option<String>)` `:103`, `connected_phone()` `:113`, `set_rtt_ms(Option<u32>)` `:117`, `rtt_ms()` `:123`, `is_muted` `:128`, `toggle_muted` `:132`, `set_mic_level` `:142`, `mic_level` `:152`, `set_mic_available` `:156`, `mic_available` `:161`, `set_paired_empty` `:165`, `paired_empty` `:169`, `activate_qr_pairing() -> io::Result<String>` `:175`, `deactivate_qr_pairing` `:196`, `matches_qr_token(&str) -> bool` `:204`, `consume_qr_token(&str) -> bool` `:214`, `set_just_paired_phone` `:230`, `just_paired_phone` `:235`, `set_pairing_info` `:239`, `pairing_uri()` `:255`, plus `pairing_endpoint()`/`update_version()`/`set_update_version()` (used `windows/pairing_window.rs:714`, `windows/tray.rs:113,303`).

**`pairing.rs:15-55` — `Owner`, `Lease`, `Hub`:**
```rust
struct Owner {
    certificate: Vec<u8>,
    name: String,
    connection: quinn::Connection,
}
#[derive(Default)]
struct Lease {
    generation: u64,
    owner: Option<Owner>,
}
impl Lease {
    fn held_by(&self, connection: &quinn::Connection) -> bool {
        self.owner.as_ref().is_some_and(|o| o.connection.stable_id() == connection.stable_id())
    }
    /// Every change of owner starts a new generation, so a phone that read an
    /// older one cannot take over by accident.
    fn hand_to(&mut self, owner: Option<Owner>) -> Option<Owner> {
        self.generation += 1;
        std::mem::replace(&mut self.owner, owner)
    }
}
pub struct Hub {
    identity: Arc<Mutex<Identity>>,
    path: PathBuf,
    /// Pairs without asking; a fork toggle for a private LAN.
    trusted: bool,
    lease: Mutex<Lease>,
    attempts: Mutex<(Instant, u32)>,
    persistence: Arc<tokio::sync::Semaphore>,
    approval: Arc<tokio::sync::Semaphore>,
    failed: tokio::sync::watch::Sender<bool>,
    connections: Mutex<Vec<(Vec<u8>, quinn::Connection)>>,
}
```
Key `Hub` methods: `new(identity, path, trusted) -> Arc<Self>` `:57`, `trusted_mode()` `:73`, `begin_pairing() -> Result<OwnedSemaphorePermit>` `:77`, `acquire(cert, connection, expected: Option<u64>) -> Result<Message>` `:290`, `release(connection)` `:336`, `status(connection)`, `trusted(cert)`, `touch`, `forget/forget_all/approve/replacement`, `register/release/unregister`, `describe(cert)`, `trust()`.

**`stream.rs:28-105` — `Exit`, `MicStart`, `VoiceChange`, `RouteWork`:**
```rust
pub enum Exit {
    Released(u32),
    Unpaired,
}
type Task<T> = JoinHandle<std::result::Result<T, String>>;

struct MicStart {
    request_id: u32,
    config: Config,
    worker: Task<(Worker, Receiver)>,
}

enum VoiceChange {
    Preparing {
        request_id: u32,
        settings: VoiceSettings,
        expected: u64,
        task: Task<Option<Worker>>,
    },
    Committing {
        request_id: u32,
        settings: VoiceSettings,
        expected: u64,
        next: Box<Option<Worker>>,
        task: Task<()>,
    },
}
enum VoiceStep {
    Prepared(Box<std::result::Result<std::result::Result<Option<Worker>, String>, JoinError>>),
    Persisted(std::result::Result<std::result::Result<(), String>, JoinError>),
}
enum RouteWork {
    Inventory { request_id: u32, recover: bool, task: Pending<Vec<Endpoint>> },
    Apply { request_id: u32, route: Route, task: Pending<Applied> },
    Reopen { start: Option<(u32, Config)>, task: Pending<Option<CaptureRoute>> },
}
enum RouteDone {
    Inventory(Result<Vec<Endpoint>>),
    Apply(Result<Applied>),
    Reopen(Result<Option<CaptureRoute>>),
}
```
**`stream.rs:128-170` — `Streaming`** (verbatim fields; telemetry counters compressed):
```rust
struct Streaming<'a> {
    c: &'a quinn::Connection,
    control: &'a mut Control,
    ports: &'a mut Ports,
    hub: &'a Arc<Hub>,
    session: Session,
    voice: Option<Worker>,
    receiver: Option<Receiver>,
    encoder: Option<Encoder>,
    mic: MicBlock,
    captured: [f32; FRAME * 2],
    captured_frames: usize,
    mic_start: Option<MicStart>,
    voice_change: Option<VoiceChange>,
    route_work: Option<RouteWork>,
    /// The capture failed while listening and is reopened once route work settles.
    lost: bool,
    advertised: DesktopRoutes,
    packet: [u8; MAX_DATAGRAM],
    sender: MediaSender,
    origin: Instant,
    push_errors: u64, /* + dropped_no_receiver, dropped_idle, fill_mic_timeouts,
                        render_errors, last_*_log: Option<Instant>, buffer_min/sum/max_ms,
                        buffer_samples (stream.rs:150-168) */
}
```

**`settings.rs:12-26` — desktop `Settings`:**
```rust
#[derive(Serialize, Deserialize)]
pub struct Settings {
    pub revision: u64,
    pub route: Option<Route>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, deserialize_with = "deserialize_voice_resilient")]
    pub voice: omamic_core::protocol::VoiceSettings,
    /// Trusted network: pair phones without asking. Disabled by default so a
    /// fresh install prompts; `--trusted`/`--untrusted` override it for one run.
    #[serde(default = "default_trusted")]
    pub trusted: bool,
    /// Poll GitHub Releases at most once per 24 hours in release builds.
    #[serde(default = "default_check_updates")]
    pub check_updates: bool,
}
```
`load()`/`save()` at `settings.rs:98-115` (path `identity::directory()/settings.json`, atomic write).

### 1.2 Core (`crates/core/src/`)

**`protocol.rs:76-81` `Config` (+ `Stream` `:44-73`), `:237-249` `Route`, `:160-227` `Message`:**
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stream { Mic, Playback }
impl Stream {
    pub const ALL: [Self; 2] = [Self::Mic, Self::Playback];
    pub fn index(self) -> usize { self as usize }
    pub fn channels(self) -> usize { match self { Self::Mic => 1, Self::Playback => 2 } }
    pub fn max_bitrate(self) -> i32 { match self { Self::Mic => 80_000, Self::Playback => 192_000 } }
    pub fn min_bitrate(self) -> i32 { self.max_bitrate() / 2 }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub stream: Stream,
    pub epoch: NonZeroU32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Route {
    Mirror {
        #[serde(deserialize_with = "bounds::optional_text::<_, MAX_ENDPOINT_TEXT>")]
        name: Option<String>,
    },
}
pub enum Message {
    Capabilities { #[serde(default, skip_serializing_if = "Option::is_none")] desktop: Option<DesktopRoutes> },
    GetState {},
    ApplySettings { expected_revision: u64, route: Route },
    ApplyVoice { expected_revision: u64, voice: VoiceSettings },
    Start(Config),
    Stop { stream: Stream },
    Status { revision: u64, running: [Option<Config>; 2] },
    Error { code: Code },
    Unpair {},
    /// Pairing is commit-then-reveal: the phone commits to its nonce before it
    /// sees the computer's, so neither side can steer the verification code.
    PairRequest {
        id: DeviceId,
        #[serde(deserialize_with = "bounds::display_name")] name: String,
        commitment: [u8; 32],
        #[serde(default, skip_serializing_if = "Option::is_none",
                deserialize_with = "bounds::optional_text::<_, 64>")] token: Option<String>,
    },
    PairNonce { nonce: [u8; 32] },
    PairReveal { nonce: [u8; 32] },
    PairResult { id: DeviceId, outcome: PairOutcome },
    /// The phone compared the code and commits (or refuses) before the
    /// desktop persists trust.
    PairConfirm { id: DeviceId, accepted: bool },
    GetOwnership {},
    Acquire { expected_generation: Option<u64> },
    Release {},
    Ownership {
        generation: u64,
        #[serde(deserialize_with = "bounds::optional_text::<_, 64>")] owner: Option<String>,
        owned: bool,
    },
}
```
Note: there are **no standalone `Status`/`Ownership` types in core** — they are `Message` variants above. Constants `protocol.rs:7-14`: `VERSION=2, ALPN=b"omamic/2", PORT=47165, HEADER=20, MAX_DATAGRAM=1100, MAX_CONTROL=65536, FRAME=480, APPROVAL_WINDOW=60s`.

**`protocol.rs:282-304` `DesktopRoutes`:** fields `voice_runtime: Option<VoiceRuntime>` (default), `mic_available: Option<bool>` (default), `platform: String` (text≤32, required), `name: String` (≤256, required), `endpoints: Vec<Endpoint>` (`at_most::<_,_,MAX_ENDPOINTS=32>`, required), `effective: Option<Route>` (required), `resolved: Option<String>` (default, ≤256), `revision: u64` (required), `voice: VoiceSettings` (default), `suppression_algorithms: Vec<Suppression>` (default, `at_most<_,_,8>`). `VoiceSettings` (`:323-340`): `{ suppression: Suppression, level: SuppressionLevel, voice_chain: VoiceChainConfig, eq_db: [i8;3] }`; `Suppression { None(default), Rnnoise, DeepFilterNet, DpdfNet }` `:379-386`; `SuppressionLevel { Light, Balanced(default), Max, CustomDb(u8) }`; `VoiceChainConfig { high_pass=true, voice_gate_expander=true, auto_leveling=true }`.

**`session.rs:45-125` — `Trust`, `SavedPeer`, `Session`:**
```rust
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trust {
    pub phones: Vec<SavedPeer>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPeer {
    pub certificate: Vec<u8>,
    pub name: String,
    /// Unix seconds.
    #[serde(default)]
    pub last_seen: u64,
}
/// Per-connection stream bookkeeping. Epochs only move forward so a stale
/// Start from before a reconnect cannot resurrect an old stream.
#[derive(Debug, Default)]
pub struct Session {
    pub running: [Option<Config>; 2],
    pub revision: u64,
    epochs: [Option<NonZeroU32>; 2],
}
```
Key methods: `Trust::contains(&[u8]) -> bool` `:58`, `least_recent()` `:62`, `approve(cert, name, now: u64, replace: Option<&[u8]>) -> Result<Self, Code>` `:70`, `forget(cert) -> Self` `:96`, `touched(cert, now: u64) -> Option<Self>` `:107`; `Session::new(revision)` `:128`, `validate_start(Config)`, `start(Config)`, `stop(Stream)`.

### 1.3 Phone Rust (`crates/phone/src/engine.rs`)

```rust
enum Command {
    Status, Connect, RefreshRoutes, Forget,
    Address { endpoint: SocketAddr },
    Route { expected_revision: u64, route: Route },
    Voice { expected_revision: u64, voice: VoiceSettings },
    Set { settings: Settings },
    Stop, Disconnect,
}
struct Request { command: Command, reply: mpsc::SyncSender<StatusUpdate> }

#[derive(Clone, Copy, Debug, PartialEq, uniffi::Enum)]
pub enum SessionState { Idle, Authenticated, Streaming, Reconnecting }

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Direction { pub running: bool, pub error: Option<Failure> }

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Status {
    pub state: SessionState,
    pub reconnect_allowed: bool,
    pub revoked: bool,
    pub enrolled: bool,
    pub desktop: SocketAddr,
    pub connected_endpoint: Option<SocketAddr>,
    pub desired: Settings,
    pub microphone: Direction,
    pub listening: Direction,
    pub owner: Option<String>,
    pub ownership_generation: Option<u64>,
    pub owned: bool,
    pub desktop_routes: Option<DesktopRoutes>,
    pub error: Option<Failure>,
    pub audio: Option<AudioInfo>,
    pub callback_frames: Option<u64>,
    pub rtt_ms: Option<f64>,
    pub listening_stats: Option<ListeningStats>,
    pub transport_drops: Option<u64>,
}
#[derive(Clone, Debug, uniffi::Record)]
pub struct StatusUpdate { pub version: u64, pub status: Status }

struct Published {
    latest: Mutex<Latest>,
    changed: Condvar,
    level: Arc<AtomicU32>,
    capture_drops: Arc<AtomicU64>,
}
#[derive(Default)]
struct Latest { version: u64, status: Option<Status>, closed: bool }

pub struct Engine {
    tx: std::sync::Mutex<Option<tokio::sync::mpsc::Sender<Request>>>,
    worker: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
    worker_thread: std::thread::ThreadId,
    cancel_notify: Arc<tokio::sync::Notify>,
    cancelled: Arc<AtomicBool>,
    /// A request is between send and reply: `stop()` preempts only then.
    in_flight: Arc<AtomicBool>,
    published: Arc<Published>,
}
```
```rust
struct Media {
    connection: quinn::Connection,
    audio: Option<Audio>,
    listening: Option<Config>,
    encoder: Option<Encoder>,
    outbox: Outbox,
    settings: Settings,
    captured: [f32; FRAME],
    rms: Arc<AtomicU32>,
    last_capture_at: Instant,
    captured_len: usize,
    capture_block: Option<crate::audio::Captured>,
    capture_offset: usize,
    microphone_level: GainLimiter,
    dropped_datagrams: u64,
    media_errors: MediaErrorTracker,
}
struct Connected {
    _endpoint: quinn::Endpoint,
    control: Control,
    media: Box<Media>,
    request: u32,
    /// Requests that timed out. The computer answers in order, so their late
    /// replies come before any newer one and are dropped.
    unanswered: u32,
    epoch: u32,
    revision: u64,
    running: [Option<Config>; 2],
    direction_errors: [Option<Failure>; 2],
    desktop: Option<DesktopRoutes>,
    owner: Option<String>,
    generation: u64,
    owned: bool,
    capture_lost: bool,
    /// The computer says the virtual microphone is gone while we are
    /// sending ours; handled once this event loop pass ends.
    mic_lost: bool,
}
struct Supervisor {
    identity: Identity,
    rms: Arc<AtomicU32>,
    /// One-shot stop/disconnect signal (see `Engine::cancel`): handed_off /
    /// in-place recovery must not start audio once it is set.
    cancelled: Arc<AtomicBool>,
    desired: Settings,
    connected: Option<Box<Connected>>,
    handoff: Option<(std::net::SocketAddr, Handoff)>,
    error: Option<Failure>,
    recovery: Recovery,
    retry: Option<tokio::time::Instant>,
    attempt: u32,
    retry_auto_route: bool,
    audio_recoveries: u32,
    last_recovery: Instant,
    buffer_min_ms: f64, buffer_sum_ms: f64, buffer_samples: u64, buffer_max_ms: f64,
    rtt_min_ms: f64, rtt_sum_ms: f64, rtt_samples: u64, rtt_max_ms: f64,
}
```
Phone `Settings` (UniFFI record, `engine.rs:18-38`): `{ mic: bool=false, playback: bool=false, muted: bool=false, playback_gain: f32=1.0, input: i32=0, source: i32=0, output: i32=0, reconnect: bool=true, takeover: Option<u64>=None, raw_supported: bool=false }`.

**UniFFI exports — `engine.rs`** (`#[uniffi::export] impl Engine` `:286+`): `new(identity: Identity) -> Result<Arc<Self>, Failure>` `:289`, `cancel()` `:296`, `status() -> Result<StatusUpdate, Failure>` `:301`, `changes(seen: u64)` `:306`, `microphone_level() -> f32` `:325`, `shutdown()` `:330`, `status_snapshot()` `:344`, `apply_settings(settings) -> …` `:348`, `set_route(expected_revision: u64, route: Route)` `:352`, `set_voice(expected_revision: u64, voice: VoiceSettings)` `:360`, `disconnect()` `:368`, `capture_drops() -> u64` `:375`, `connect()` `:379`, `refresh_routes()` `:383`, `forget()` `:387`, `address(endpoint: SocketAddr)` `:391`, `route(expected_revision, route)` `:395`, `voice(expected_revision, voice)` `:406`, `set(settings)` `:417`, `stop()` `:421`; free fns `is_capture_source(source: i32) -> bool` `:59`, `changes_audio_path(current, next: Settings) -> bool` `:66`. Aliases: `apply_settings→set`, `set_route→route`, `set_voice→voice` (set_* are the Kotlin-facing names).

**UniFFI exports — `lib.rs`:** `protocol_version() -> u8` `:53`, `default_port() -> u16` `:59`, `mdns_host(fingerprint: String) -> Option<String>` `:65`; remote (Rust-owned) types re-exported to UniFFI `:81-153`: `Code {Busy, Unauthorized, Unsupported, Invalid, RevisionConflict, RouteConflict}`, `Route::Mirror{name: Option<String>}`, `Suppression {None, Rnnoise, DeepFilterNet, DpdfNet}`, `SuppressionLevel {Light, Balanced, Max, CustomDb(u8)}`, `VoiceChainConfig {high_pass, voice_gate_expander, auto_leveling}`, `VoiceRuntime {Off, Active, Bypassed, Recovering}`, `VoiceSettings {suppression, level, voice_chain, eq_db}`, `Endpoint {name, label}`, `DesktopRoutes {voice_runtime, mic_available, platform, name, endpoints, effective, resolved, revision, voice, suppression_algorithms}`.

**UniFFI exports — `identity.rs`:**
```rust
#[derive(Clone, uniffi::Record)]
pub struct Identity { pub desktop: Vec<u8>, pub certificate: Vec<u8>, pub private_key: Vec<u8>, pub endpoint: SocketAddr }
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct SavedComputer { pub name: String, pub fingerprint: String, pub endpoint: SocketAddr }
#[derive(Serialize, Deserialize)] #[serde(deny_unknown_fields)]
struct Registry { registry_version: u8, certificate: Vec<u8>, private_key: Vec<u8>, desktop: Vec<u8>, endpoint: SocketAddr, known_desktops: Vec<Computer> }
#[uniffi::export] pub fn registry_create() -> Result<Vec<u8>, Failure>                                   // :102
#[uniffi::export] pub fn registry_phone(stored: Vec<u8>) -> Result<Identity, Failure>                    // :117
#[uniffi::export] pub fn registry_saved(stored: Vec<u8>) -> Result<Vec<SavedComputer>, Failure>          // :128
#[uniffi::export] pub fn registry_selected(stored: Vec<u8>) -> Result<Option<String>, Failure>           // :142
#[uniffi::export] pub fn registry_remember(stored: Vec<u8>, name: String, certificate: Vec<u8>, endpoint: SocketAddr) -> Result<Vec<u8>, Failure> // :148
#[uniffi::export] pub fn registry_select(stored: Vec<u8>, fingerprint: String) -> Result<Vec<u8>, Failure> // :172
#[uniffi::export] pub fn registry_forget(stored: Vec<u8>, fingerprint: String) -> Result<Vec<u8>, Failure> // :185
#[uniffi::export] pub fn registry_update_address(stored: Vec<u8>, fingerprint: String, endpoint: SocketAddr) -> Result<Option<Vec<u8>>, Failure> // :198
```
All registry fns are pure blob→blob transforms (`Result<Vec<u8>, Failure>`); Kotlin persists the blob.

### 1.4 Android Kotlin

**`SessionController.kt:110-170` — fields:**
```kotlin
class SessionController(private val app: Application) {
    private val identityStore = IdentityStore(app)
    private val preferences = Preferences(app)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val _view = MutableStateFlow(UiState.empty())
    internal val view: StateFlow<UiState> = _view.asStateFlow()
    internal var engine: Engine? = null
    internal var engineFingerprint: String? = null
    private var statusLoopJob: Job? = null
    internal var lastAppliedVersion: ULong = 0uL
    private val engineLock = Mutex()
    private val engineDispatcher = Dispatchers.IO
    private val commandMutex = Mutex()
    private var confirmedAudioActive: Boolean = false
    private var pendingGainsJob: Job? = null
    private var pairing: Pairing? = null
    internal var storedIdentity: ByteArray? = null
    private var trustedMode: Boolean = false
    private var service: SessionService? = null
    private var visible = false
    private var headphonesConnected = false
    private val nsdThread = HandlerThread("omamic-nsd").apply { start() }
    private val nsdHandler = Handler(nsdThread.looper)
    private val screensDiscovery = NearbyDiscovery(app, nsdHandler, failed = { … }) { scope.launch { onDiscoveryResults(it) } }
    private val reconnectDiscovery = NearbyDiscovery(app, nsdHandler) { … onDiscovered(it.fingerprint, it.endpoint) }
    private val usbScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val usbChecks = Channel<Unit>(Channel.CONFLATED)
    private var watchUsbWhenIdle = false   // declared :169, zero other refs
}
```
Public/internal methods: `onServiceStarted(settings)` `:193`, `onServiceStartedFailed(settings)` `:197`, `onServiceMute()` `:201`, `onAudioDevicesChanged()` `:212`, `onUiDetached()` `:257`, `attachService(s)` `:262`, `detachServiceIf(s)` `:267`, `visible(Boolean)` `:330`, `startDiscovery()` `:336`, `refreshDiscovery()` `:341`, `handlePairingUri(rawUri, fromCamera=false)` `:351`, `pair(computer)` `:368`, `pair(computer, trusted, token)` `:370`, `confirmPair()` `:465`, `cancelPair()` `:469`, `select(computer: SavedComputer)` `:471`, `connect()` `:495`, `refreshRoutes()` `:499`, `route(revision: ULong, route: Route)` `:503`, `setTrusted(Boolean)` `:507`, `voiceEdit(edit: VoiceEdit)` `:565`, `edit(settings: Settings)` `:583`, `applyGains()` `:588`, `stop()` `:600`, `forceStopEngine()` `:631`, `suspend forceStopEngineSuspend()` `:639`, `authorize(settings?)`, `forget()`, `refreshReadings()`, `microphoneLevel(): Float?` — full delegate list at `SessionViewModel.kt:24-51`.

**`SessionService.kt:36-48` — fields:**
```kotlin
class SessionService : Service() {
    private val controller get() = application.sessionController()
    private lateinit var audio: AudioManager
    private lateinit var wake: PowerManager.WakeLock
    private lateinit var wifiLocks: List<WifiManager.WifiLock>
    private var foreground = false
    private val mainHandler = Handler(Looper.getMainLooper())
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var stopGeneration: Long = 0
    private var stopFallback: Runnable? = null
    private var foregroundTypes = 0
    private var desktop = ""
```
Methods: `onCreate` `:61`, `onStartCommand` `:103` (START→`controller.onServiceStarted` `:122`; MUTE action→`onServiceMute` `:148`; STOP→`controller.stop()` `:152` + 2 s fallback `forceStopEngineSuspend` `:168`), `onBind=null` `:181`, `onDestroy` `:183`, `promote(s: Settings)` `:204`, `holdLocks()` `:232`, `releaseLocks()` `:237`, `stopIfForeground()` `:243`, `removeForeground()` `:251`, `notify(state, micRunning, muted, listeningRunning, desktop)` `:258`.

**`IdentityStore.kt:29-128`:** `internal class IdentityStore(context: Context, private val keyProvider: () -> SecretKey = ::identityKey)`; `private val file = AtomicFile(File(context.noBackupFilesDir, "identity.gcm"))`; companion `monitor`. Methods: `readRaw(): ByteArray?` `:90`, `writeRaw(bytes)` `:93`, `remember(name, certificate, endpoint)` `:96`, `select(fingerprint)` `:102`, `saved(): List<SavedComputer>` `:105`, `phone(): Identity` `:110`, `computers(): StoredComputers` `:113`, `readSelected(): Identity?` `:117`, `forget(fingerprint)` `:120`, `updateAddress(fingerprint, endpoint): Boolean` `:124`. `data class StoredComputers(val phone: Identity, val saved: List<SavedComputer>, val selected: String?)`.

**`SessionUi.kt` — UI model (verbatim core):**
```kotlin
internal class Snapshot(private val ui: UiState) {
    val status: Status? = ui.status; val state: SessionState = ui.state
    val connected: Boolean = ui.connected; val endpoint: String? = ui.endpoint
    val reconnectAllowed: Boolean = ui.reconnectAllowed; val revoked: Boolean = ui.revoked
    val owner: String? = ui.owner; val generation: ULong = ui.generation
    val owned: Boolean = ui.owned; val inUse: Boolean = ui.inUse
    val routes: DesktopRoutes? = ui.status?.desktopRoutes
    val audio: AudioInfo? = ui.status?.audio
    fun running(index: Int): Boolean = if (index == 0) ui.microphoneRunning else ui.listeningRunning
    fun error(index: Int): FailureSurface? = …
    fun errorDetail(index: Int): String? = …
}
internal data class UiState(
    val version: ULong = 0uL, val ready: Boolean = false,
    val settings: Settings = Settings(), val status: Status? = null,
    val state: SessionState = SessionState.IDLE,
    val connected: Boolean = false, val pending: Boolean = false, val audioPending: Boolean = false,
    val error: Failure? = null, val microphoneError: Failure? = null, val listeningError: Failure? = null,
    val microphoneRunning: Boolean = false, val listeningRunning: Boolean = false,
    val revoked: Boolean = false, val reconnectAllowed: Boolean = true,
    val inUse: Boolean = false, val owner: String? = null, val generation: ULong = 0uL,
    val owned: Boolean = false, val endpoint: String? = null, val paired: Boolean = false,
    val desktop: String? = null, val saved: List<SavedComputer> = emptyList(),
    val selected: String? = null, val nearby: List<Computer> = emptyList(),
    val incompatible: List<Computer> = emptyList(), val pairing: PairingView? = null,
    val trusted: Boolean = false, val discovering: Boolean = false, val quiet: Boolean = false,
    val usb: UsbView = UsbView(), val link: Link = Link.NONE,
    val voiceDraft: VoiceDraft? = null, val voicePending: List<VoiceField> = emptyList(),
    val message: UiText? = null, val messageKind: NoteKind? = null,
) { val session = SessionStatus(this); … }
internal enum class ServiceState { IDLE, CONNECTED, STREAMING, RECONNECTING }
internal data class PairingView(val name: String, val code: String?, val confirm: Boolean)
internal data class VoiceDraft(val suppression: Suppression, val levelDb: Int, val highPass: Boolean,
    val voiceGate: Boolean, val autoLeveling: Boolean, val eq: List<Int>)
internal enum class VoiceField { Suppression, Level, HighPass, VoiceGate, AutoLeveling, EqLow, EqMid, EqHigh }
internal data class UsbView(val subnets: List<Subnet>? = null, val endpoint: UsbEndpoint? = null)
internal data class UsbEndpoint(val fingerprint: String, val endpoint: String)
internal enum class NoteKind { PAIRED_WITH, PAIRING_CANCELLED, PAIRING_FAILED, COMPUTER_FORGOTTEN, COMPUTER_FORGET_FAILED, COMPUTER_SELECT_FAILED, SERVICE_STOPPED, DEVICE_DISCONNECTED, DIRECTIONS_STOPPED, PERMISSION_DENIED, LOCAL_NETWORK_NEEDED, MESSAGE_PAIR_FIRST, DISCOVERY_UNAVAILABLE, DISCOVERY_FAILED, ADDRESS_TIMED_OUT, ADDRESS_FAILED, ADDRESS_UNAVAILABLE, ADDRESS_UNAVAILABLE_CODE, ERROR_TEXT }
```

---

## 2. UI & CLI consumers of engine state

**Desktop `UiState` writers:** `server.rs:162` `set_paired_empty(trust.phones.is_empty())` at startup claim; `:374-375` `set_connected(Some(who))` + `set_rtt_ms(conn.rtt)` (under `Ports` lock); `:379` `set_connected(None)` unconditional; `:634-635` `set_paired_empty(false)` + `set_just_paired_phone(Some(name))` on pair commit; `:659` `set_pairing_info(uri, endpoint)` on refresh; `stream.rs:1244-1249` `is_muted()` gate + `set_mic_level(peak|0.0)` per fill; `windows/tray.rs:113` `set_update_version`; `windows/pairing_window.rs:77-78,157,387` clear just-paired + activate/deactivate QR. **Readers (Windows-only UI):** `tray.rs:46-52` tooltip formats `mic_available/connected_phone/is_muted/rtt_ms`; `:268-269` context menu connected + mute label; `:303` update menu item; `:437` menu → `toggle_muted()`; `:466-468` `PBT_APMSUSPEND/RESUME` → `send_power_event(Suspend|Resume)`; `:98` `set_refresh_callback` posts tray refresh. `pairing_window.rs:223,331,551` `just_paired_phone()` drives QR-vs-success page + meter liveness; `:576` `mic_level()` meter; `:653,714` `pairing_uri()/pairing_endpoint()` QR render. WASAPI starts tray at `wasapi/mod.rs:577` with `paired_empty` + update-check callback. Linux has no `UiState` reader except server/stream writers above (header comment `ui_state.rs:1-4`).

**Daemon socket (`devices.rs`):** Unix socket `$XDG_RUNTIME_DIR/omamic/omamic.sock` (fallback identity dir, `:224-233`); newline JSON, 4096-byte read cap, 5 s handler timeout (`:216-222`). Wire types verbatim:
```rust
enum Request { Devices, Forget(String), ForgetAll }
enum Response { Devices(Vec<Device>), Forgot(String), ForgotAll(Vec<String>), Error(String) }
struct Device { id: String, name: String, last_seen: u64 }  // From<&SavedPeer>: id = phone_id(cert)8
```
Server side `handle()` `:184-214` → `hub.trust()/forget/forget_all`. CLI client `ask()` `:172-183` (None = daemon down → `saved()`/`change_saved()` edit `identity.json` directly under agent lock `:128-170`). `main.rs` itself never touches `UiState` (only `cli::parse` → `devices::list/forget/forget_all`).

**Android Compose consumption:** `MainActivity.kt:55` `vm.view.collectAsStateWithLifecycle()` → `DevicesApp(view, …)` (`DevicesApp.kt:62-85`); `Snapshot(view)` `:96` derives `running/error/routes/audio` from `UiState` (`SessionUi.kt:25-44`). All actions funnel through `SessionViewModel.kt:24-51` one-line delegates to `SessionController`. Specifically:
- **Computer switching:** `ComputersScreen.kt:113ff` lists `ui.saved`/`ui.nearby`; tap → `select(SavedComputer)` (`SessionController.kt:471`, registry select via stale snapshot `:477-488` + engine shutdown/recreate `:727-745,771-785`); `LaunchedEffect(ui.selected)` returns Home (`DevicesApp.kt:90-95`).
- **Takeover from another phone:** `MicHero.kt:76` / `ListenCard.kt:63` `takeover = status.generation.takeIf { status.inUse }`; orb tap while in-use opens confirm dialog (`MicHero.kt:136-175`) → `start(settings.copy(…, takeover = takeover))`; failure-banner `FailureAction.TAKE_OVER` does same (`DevicesApp.kt:166-175`). Engine retry that nullifies CAS: §3.
- **Mute toggle:** orb tap while LIVE/MUTED → `start(settings.copy(muted = !settings.muted))` (`MicHero.kt:117-124`) → `controller.authorize` → `engineCommand("applySettings")`; notification MUTE action → `SessionService.kt:148` → `controller.onServiceMute()` (`SessionController.kt:201-207`, un-routed — report PH-F6).
- **Route settings:** `SettingsScreen.kt:103-118` reads `status.routes` (null ⇒ screen returns early `:104`); route picker → `vm.route(revision, route)` (`MainActivity.kt:85`) → `controller.route` (`:503`) → engine `route()` RPC with `routes.revision`. **Voice settings:** `VoiceControls.kt:46-47` `draft = view.voiceDraft`, `routes = view.status?.desktopRoutes`; every control calls `voiceEdit(VoiceEdit.…)` (`:103,112,121,139,174,205,239`) → `controller.voiceEdit` rebases draft against `routes.voice`+pending fields, sends `setVoice(routes.revision, settings)` (`SessionController.kt:565-581`).
- **Pairing confirmation:** `ComputersScreen.kt:123,186-234` `PairingCard(ui, confirmPair, cancelPair)` shows `ui.pairingName/pairingCode` (derived in `SessionUi.kt`), Confirm button → `vm.confirmPair` → `controller.confirmPair` (`:465` → native `Pairing.confirm()`).
- **Error banners:** `DevicesApp.kt:118-140` — banner failure = `directionErrors[0]` (mic) preferred over generic `session.error`, hidden when `ui.quiet && !connected`; `FailureKind.TOAST` → snackbar once (`LaunchedEffect(toastText)`), `DIALOG` → `dialogFailure` alert; `FailureAction` dispatch (`act()` `:152-180`): RETRY→connect, UNPAIR/REPAIR→forget, TAKE_OVER→start(takeover), SWITCH→refreshRoutes, COPY_LOGS→clipboard diagnostics, DISMISS→clear. Notes: `ui.message/messageKind` rendered `:236-237` (PAIRED_WITH as transient snackbar `:134-140`); onboarding gate on `LOCAL_NETWORK_NEEDED` `:105`.

---

## 3. Critical control-flow slices

**`server.rs:336-384` `serve_connection` (and tail):**
```rust
async fn serve_connection(c: &quinn::Connection, hub: &Arc<Hub>, ports: &tokio::sync::Mutex<Ports>) -> transport::Result<()> {
    let mut control = Control::new(tokio::time::timeout(Duration::from_secs(5), c.accept_bi()).await??);
    let first = tokio::time::timeout(Duration::from_secs(5), control.read()).await??;
    let cert = transport::peer_certificate(c)?;
    if matches!(first.message, Message::PairRequest { .. }) {
        let ui = ports.lock().await.ui.clone();
        return pair(c, &mut control, hub, &ui, first, cert).await;
    }
    if !matches!(first.message, Message::GetState {}) || !hub.trusted(&cert) {
        // … info! refused …
        control.write(&Record::new(first.request_id, Message::Error { code: Code::Unauthorized })).await?;
        control.send.finish()?;
        let _ = tokio::time::timeout(Duration::from_secs(2), control.send.stopped()).await;
        return Err("pair again".into());
    }
    if let Err(error) = hub.touch(&cert).await { warning!("could not record phone activity: {error}"); }
    let who = hub.describe(&cert);
    info!("{who} connected from {}", c.remote_address().ip());
    {
        let ui = &ports.lock().await.ui;
        ui.set_connected(Some(who.clone()));
        ui.set_rtt_ms(u32::try_from(c.rtt().as_millis()).ok());
    }
    let since = Instant::now();
    let result = serve_phone(c, &mut control, hub, ports, &cert, first.request_id).await;
    ports.lock().await.ui.set_connected(None);
    info!("{who} disconnected after {}: {}", elapsed(since.elapsed()), ended(c, &result));
    result
}
```
**`server.rs:413-470` `serve_phone`** — pre-owner loop: writes fabricated idle `Status{revision:0, running:[None;2]}` for the first request (`:421-425`); per-request `if !hub.trusted(cert) { return Err("forgotten; pair again") }` (`:428-430`); match: `GetOwnership|Release → hub.status(c)`, `GetState → idle()`, `Capabilities → ports.try_lock().map(desktop_routes).transpose()` else `desktop:None` (`:434-440`), `Unpair → hub.forget(cert).await?; return Ok(())`, `Acquire{expected} → hub.acquire(...)` then if `owned` → `own_audio(...)` match `Exit::Released(id) → write hub.status(c); continue` / `Exit::Unpaired → return Ok(())`, else lease reply; `_ → Error{Unsupported}`; loop-tail `control.write(Record::new(request.request_id, message)).await?` (`:466-468`, no timeout).

**`server.rs:473-497` `own_audio` (verbatim core):**
```rust
async fn own_audio(c: &quinn::Connection, control: &mut Control, hub: &Arc<Hub>,
                   ports: &tokio::sync::Mutex<Ports>, request_id: u32, lease: Message) -> transport::Result<Exit> {
    let cancelled = || -> transport::Result<Exit> { Err("cancelled acquisition".into()) };
    let mut audio = tokio::select! {
        audio = ports.lock() => audio,
        _ = c.closed() => return cancelled(),
    };
    if c.close_reason().is_some() { return cancelled(); }
    control.write(&Record::new(request_id, lease)).await?;
    let result = crate::stream::run(c, control, &mut audio, hub).await;
    audio.reset.store(true, Ordering::Release);
    if audio.capture.is_some() { let _ = capture_active(&audio, false).await; }
    hub.release(c);
    result
}
```
(`audio` guard = `MutexGuard<Ports>` held across `stream::run` — report S1.)

**`stream.rs:243-301` main `select!` in `Streaming::serve` (verbatim skeleton):**
```rust
loop {
    tokio::select! {
        biased;
        prepared = optional(self.mic_start.as_mut().map(|start| &mut start.worker)) => {
            self.mic_ready(prepared).await?;
        }
        changed = async { self.ports.outputs.changed().await }, if self.route_work.is_none() => {
            changed.map_err(|_| "audio loop closed")?;
            self.list_outputs(0, true);
        }
        step = optional(self.voice_change.as_mut().map(next_step)) => {
            self.voice_step(step).await?;
        }
        done = optional(self.route_work.as_mut().map(route_done)) => {
            self.route_finished(done).await?;
            self.recover_capture();
        }
        moved = optional(self.ports.capture.as_mut().map(|c| c.resolved.changed())),
            if self.route_work.is_none() => {
                if moved.is_ok() { self.list_outputs(0, false); } else { self.lose_capture(); }
            }
        request = self.control.read(), if self.route_work.is_none() => {
            if let Some(exit) = self.request(request?).await? { return Ok(exit); }
        }
        datagram = self.c.read_datagram() => self.datagram(&datagram?)?,
        ready = wake.wait() => { ready?; self.audio_ready().await?; }
        _ = telemetry.tick() => { self.telemetry_summary(false); }
    }
    self.sample_buffer();
    self.publish_voice_runtime().await?;
}
```
Note the asymmetry: `mic_start`/`voice_change` branches have **no guard**; `request`/`changed`/`moved` gate only on `route_work.is_none()` (report P-F1).

**`stream.rs:339-361` `mic_ready` (verbatim):**
```rust
async fn mic_ready(&mut self, prepared: std::result::Result<std::result::Result<(Worker, Receiver), String>, JoinError>) -> Result<()> {
    let MicStart { request_id, config, .. } = self.mic_start.take().ok_or("missing microphone start")?;
    let (next, receiver) = match prepared.map_err(|e| e.to_string()).and_then(|r| r) {
        Ok(prepared) => prepared,
        Err(error) => {
            warning!("microphone voice preparation failed: {error}");
            return self.error(request_id, Code::Invalid).await;
        }
    };
    retire(self.voice.replace(next));
    self.receiver = Some(receiver);
    self.mic.clear();
    self.ports.reset.store(true, Ordering::Release);
    self.session.start(config).map_err(|_| "start")?;
    info!("microphone on");
    self.reply(request_id, self.status()).await
}
```
**Voice commit+persist (`stream.rs:384-456`):** `voice_step` `Committing` arm rechecks `session.revision != expected → RevisionConflict` *after* persist (`:405-407`); `voice_prepared` (`:427-456`): `routing = matches!(route_work, Some(Apply{..}))`; accept only `session.revision == expected && !routing`; builds `Settings{revision: next_revision()?, route: Some(ports.route.clone()), label, voice: settings, trusted: ports.trusted, ..Default::default()}` wrapped in `preserve_saved_trusted(…, settings::load().is_ok_and(|d| d.trusted))`, then `spawn_blocking(move || settings::save(&saved))` → `VoiceChange::Committing`. **Route persist (`stream.rs:845-886`):** `apply_settings` rejects `expected != session.revision`, `voice Committing → Busy`, `running[1].is_some() → RouteConflict`; builds saved Settings the same way (`ports.revision.checked_add(1)`, `..Default::default()`), then `RouteWork::Apply { task: async { open_capture().await?; spawn_blocking(save(&saved)).await?; Ok(Some((next, persisted))) } }` — persist inside the task after open, commit check in `route_finished` (report S4).

**`fill_mic` 40 ms wrap (`stream.rs:1060-1085`, in `audio_ready`) + `voice.process` (`:1232`):**
```rust
let filled = tokio::time::timeout(Duration::from_millis(40), self.fill_mic(demand.frames, now.as_secs_f64())).await;
match filled {
    Ok(result) => result?,
    Err(_elapsed) => {  // drop this demand's partial audio, count, underrun cleanly
        self.fill_mic_timeouts += 1;
        self.mic.clear();
        /* rate-limited warning!("fill_mic timed out; dropped demand ({} total)") */
    }
}
// … inside fill_mic:
if let Some(voice) = self.voice.as_mut() {
    if receiver.generation() != generation { voice.reset()?; }
    let samples = &mut self.mic.samples;
    voice.process(samples).await?;   // cancelled mid-frame by the 40 ms timeout above
}
```

**Phone `engine.rs:2095-2165` supervisor run loop:** `supervisor.next(&mut requests, &cancel, &mut observe, &mut telemetry).await` match — `Event::Cancelled → supervisor.cancel(); cancelled.store(false)`; `Event::Request(None) → break`; `Event::Request(Some(req))` → if `Set && cancelled` → `shut_down()` else `tokio::select!{ _ = cancel.notified() => shut_down(), _ = supervisor.command(cmd, &cancel) => {} }`, then reset flag, `published.offer(status)`, reply; `Event::HandedOff(result) → supervisor.handed_off(result).await` (**no cancel select**); `Event::Connection(Err) → connection_failed().await` (same); `Event::Retry → reconnect(&cancel).await`; loop tail: `capture_lost → stop_listening`, `mic_lost → stop_microphone`, `check_audio_devices().await`, `published.offer(status())` every iteration (report PH-F2).

**Phone `acquire` takeover retry (`engine.rs:1090-1114`, verbatim):**
```rust
async fn acquire(&mut self, expected: Option<u64>) -> Result<()> {
    if !self.owned {
        self.rpc(Message::Acquire { expected_generation: expected }).await?;
        if !self.owned && expected.is_some_and(|g| g != self.generation) {
            self.rpc(Message::Acquire { expected_generation: Some(self.generation) }).await?;
        }
        if !self.owned {
            return Err(Failure::InUse { owner: self.owner.clone() }.into());
        }
        self.refresh_routes().await?;
    }
    Ok(())
}
```

**`transport.rs:573-612` `MediaSender::send` slot recycle — panic-lead verdict:**
```rust
pub async fn send(&mut self, connection: &quinn::Connection, packet: &[u8]) -> Result<bool> {
    if packet.len() > connection.max_datagram_size().unwrap_or(0).min(MAX_DATAGRAM) {
        self.dropped = self.dropped.saturating_add(1);
        self.oversized = self.oversized.saturating_add(1);
        return Ok(false);
    }
    if self.slots.iter().all(|slot| Arc::strong_count(&slot.buffer) != 1) {
        tokio::task::yield_now().await;
    }
    let Some(slot) = self.slots.iter_mut().find(|slot| Arc::strong_count(&slot.buffer) == 1) else {
        self.dropped = self.dropped.saturating_add(1);
        return Ok(false);
    };
    let buffer = Arc::get_mut(&mut slot.buffer).expect("slot has no outstanding views");
    buffer[..packet.len()].copy_from_slice(packet);
    let bytes = bytes::Bytes::from_owner(SlotBuffer(slot.buffer.clone())).slice(..packet.len());
    connection.send_datagram(bytes)?;
    Ok(true)
}
```
**Verdict: not reachable as written.** Between `find(strong_count==1)` and `Arc::get_mut` there is no `.await`/yield; `send(&mut self)` excludes concurrent senders; the only other strong refs are `Bytes` views from earlier sends, which make `strong_count>1` and exclude the slot. The `expect` is an invariant assertion — brittle only under a future refactor that clones `slot.buffer` before `get_mut`. (`MediaSender` def `:534-553`: fixed `[MediaSlot; MEDIA_SLOTS]`, each `Arc<BytesMut>` preallocated `MAX_DATAGRAM`.)

**Shared backend interface (`audio/mod.rs` + `mic.rs`):** there is **no trait**; the contract is (a) enum-dispatched command sender, (b) `CaptureCommand=(CaptureOperation, OwnedSemaphorePermit)` (`server.rs:48`), (c) `Captured` frames + ring, (d) Linux-only `mic::render`:
```rust
#[cfg(target_os = "linux")]
#[derive(Clone)]
pub enum CommandSender {
    PipeWire(::pipewire::channel::Sender<crate::server::CaptureCommand>),
    Pulse(pulse::CommandSender),
}
#[cfg(windows)]
pub type CommandSender = wasapi::CommandSender;

pub fn run(tone: bool, route: Option<Route>, trusted: Option<bool>) -> Result<(), Box<dyn std::error::Error>> {
    let claim = crate::server::claim()?;
    #[cfg(target_os = "linux")]
    {
        if !tone && pulse::serves_audio() { crate::log::info!("using PulseAudio"); return pulse::run(&claim, route.as_ref(), trusted); }
        crate::log::info!("using PipeWire");
        pipewire::run(&claim, tone, route.as_ref(), trusted)
    }
    #[cfg(windows)]
    wasapi::run(&claim, tone, route, trusted)
}
pub const CAPACITY: usize = 2048;
#[derive(Clone)]
pub struct Captured { pub samples: [f32; 2], pub at: std::time::Instant, pub gap: Arc<AtomicBool> }
impl Captured { pub fn new(samples: [f32;2], at: Instant, gap: Arc<AtomicBool>) -> Self { /* non-finite→0.0 */ } }
pub fn stereo(bytes: &[u8]) -> impl Iterator<Item = [f32; 2]> + '_
```
`mic.rs` (Linux only, `#[cfg(target_os="linux")] mod mic`): `pub struct Control { format_ready: AtomicBool, reset: Arc<AtomicBool>, callbacks/frames/silence: AtomicU64 }`; `pub fn render(consumer: &mut PcmConsumer, control: &Control, bytes: &mut [u8], requested: u64) -> usize` — swap-reset→clear, `frames = requested==0 ? capacity : min(capacity, requested)`, silence-fill when `!format_ready`, counters bumped. WASAPI implements its own render/write path (`wasapi/mod.rs`), so `mic.rs` is a Linux-shared contract, not universal.

---

## 4. Seams, harnesses, dependencies

**Trait seams: none.** Grep for `trait` definitions across `crates/` returns zero; Kotlin has no interfaces for these either. Seams that exist are parameter/closure injection:
- *Clock:* `Trust::approve/touched(…, now: u64)` (`session.rs:70,107`), `Receiver::push(packet, arrival: f64)` / `render(now: f64, …)` (`receiver.rs:219,478`), `should_check_now(stamp, now_secs)` (`update_check.rs`). Hardcoded elsewhere: Hub `now()` = `SystemTime::now()` (`pairing.rs:39-42`), codec `adapted_at: Instant::now()` internal (`codec.rs:83,90,98`), all `tokio::time::{sleep,timeout,interval,Instant::now}` (no `test-util`/paused time anywhere).
- *Persistence:* concrete fns `platform::{directory,read_limited,write_atomic,protect,unprotect,sync_parent}` (`platform.rs:7,82,141,187-199`); one injected seam `identity::save_with_sync(path, identity, sync: impl FnOnce(&Path)->io::Result<()>)` (`identity.rs:48`); Kotlin `IdentityStore(keyProvider: () -> SecretKey)` ctor param, default `::identityKey` (`IdentityStore.kt:32`). Paths derived from env (`XDG_DATA_HOME`, `OMAMIC_DATA_DIR`, `current_exe`) inside `settings::load/save`, `identity::directory()`, `suppression::model_file`.
- *Audio backends:* no trait; enum `CommandSender` dispatch (`audio/mod.rs:15-32`) + per-backend `run(&claim, route, trusted)`; closure seams `on_streaming: impl Fn(bool)` (PW), `failed: impl FnOnce()` (`pipewire/mod.rs:179`, `server.rs:158`), `answer: impl Fn(CaptureOperation)` (test helpers `stream.rs:1303,1319`).
- *Transport:* concrete `quinn::Connection/Endpoint` everywhere; `transport::Error = Box<dyn Error+Send+Sync>` (`transport.rs:10`) is the only dyn. Test seam = real QUIC on loopback (below).
- *Phone platform:* `crate::platform` = `android` (Oboe FFI) on Android, `host` stub otherwise (`lib.rs:13-20`); `Engine` worker is a real thread + current-thread runtime (`engine.rs:432+`).

**Harness anatomy:**
- `computer()` (`phone/src/engine.rs:2220-2246`): two `rcgen` identities, two loopback `transport::server_endpoint`s, each spawning `answer(incoming)` loop. `answer()` (`:2248-2285`): `GetState→Status{0,[None,None]}`, `GetOwnership→Ownership{generation:0,owner:None,owned:false}`, `Capabilities→sleep(50ms)→Capabilities{desktop:None}` (the race-relevant delay), `Stop→` writes pushed `Record{0, Error(RouteConflict)}` then Status reply, `_ → Err("unexpected request")`. Tests drive a real `Supervisor` directly (`an_idle_connection_keeps_its_route_until_the_new_one_answers` `:2295` etc.), no engine thread.
- **Hub tests** (`desktop/src/pairing.rs:345+`): `id()` rcgen helper; `accepted(server, client)` joins connect/accept; `lease(Message)` extractor; `Store` fixture = temp dir `omamic-lease-<rand16>` + on-disk `identity.json` via `platform::unprotect`, `Hub::new(identity, path, false)`, removed on drop. Real QUIC pairs, sequential scenarios (acquire/stale/steal/forget), no concurrency — generation CAS pinned single-threaded.
- **`crates/core/tests/secure_peers.rs`** (6 `#[tokio::test(flavor="current_thread")]`): `identity()` rcgen; clock-drift test mints cert `not_before=now+2h` `:24-41`; expired-pinned `not_after=now-1h` `:43-62`; `round_trip` datagram echo `:64-95`; `callback_burst_yields…` `:97`; `control_pair/control_read_with_timeout_caps_after_first_byte/control_poisoned_after_bad_length` `:150-217`; `secure_duplex_pairing_pinning_and_busy` `:218` → `duplex()` sends tone frames both ways, asserts energy/count at end only.
- **`crates/desktop/tests/routes.rs`** (`#![cfg(target_os="linux")]`, header: "Real agent + private sound server, no hardware"): `Fixture` spawns real daemon binary + private PipeWire/Pulse server in temp dir, kills children + cleans files on drop (`:17-45`); `enroll()` drives real pairing incl. stdin `y\n` approval (`:70-120`); `rpc()` helper skips pushed `Capabilities{request_id:0}`. **Ignored tests (10) prerequisites verbatim:** `:515,587,616,684,1047` `#[ignore = "requires pipewire executable; run in nix develop"]`; `:775` `requires pipewire and wireplumber executables`; `:869,932,990,1028` `requires the pulseaudio executable`. No skip-if-missing: absent binary = panic/fail, not skip.
- **Android:** `NearbyDiscoveryTest.kt:24` Robolectric + `ShadowNsdManager` (`:27`), `shadowOf(mainLooper).idle()/idleFor(5s)` to advance Handler clock deterministically (`:35,95`); tests: refresh-recovery/late-result `:54`, wrong-version `:74`, timeout-queue `:87`, lost-service discards `:109`. `SessionControllerRegressionTest.kt:28`: `freshController()` `:32` (real controller, engine null unless test stubs `internal var engine`), `await(cond)` poll loop `Thread.sleep(25)` + 15 s bound `:38-46`, `status(mic)` fake native `Status` builder `:48`; tests: stale-version resurrection `:72`, gains-keeps-AEC `:86`, engine-switch-replaces `:105` (idle engines only).

**Dependencies (verbatim essentials).** Workspace (`Cargo.toml`): members `crates/*`, default `core,desktop`, edition 2024, rust 1.99, clippy deny `undocumented_unsafe_blocks, multiple_unsafe_ops_per_block`; pinned: `pipewire=0.10.1(v1_0_0), rtrb==0.4.1, quinn==0.11.12(runtime-tokio,rustls-ring), rustls==0.23.46(std,ring), tokio==1.54.1(rt,macros,time,io-util,sync,net) [no test-util], serde==1.0.229(derive), serde_json==1.0.154, rcgen==0.14.10, sha2==0.11.1, socket2==0.6.5, getrandom==0.4.3, bytes==1.12.2, opusic-c==1.6.1(dred), rubato==5.1.0, uniffi==0.32.2`; dev profile `opt-level=2` all packages, `tract-core debug-assertions=false`.
- `crates/core/Cargo.toml`: deps `rtrb, quinn, rustls, tokio, serde, serde_json, bytes, opusic-c, rubato, audioadapter-buffers==5.2.0, sha2, socket2` (workspace), linux/android `libc==0.2.191`; **dev:** `rcgen, time==0.3.47(std,parsing), proptest==1.12.0`.
- `crates/phone/Cargo.toml`: `lib crate-type=[staticlib,rlib]`; deps `omamic-core(path), tokio, quinn, rcgen, getrandom, rtrb, serde, serde_json, uniffi`; android `libc`. **No dev-dependencies.**
- `crates/desktop/Cargo.toml`: feature `test-tone=[]`; deps `omamic-core(path), quinn, tokio, serde, serde_json, rcgen, getrandom, rtrb, sha2, nnnoiseless==0.5.2, ndarray==0.15.6, deep_filter(git Rikorose/DeepFilterNet rev d375b2d8…, tract), tract-onnx==0.21.4, rustfft==6.4.1, mdns-sd==0.22.0`; linux `pipewire, libpulse-binding==2.30.1, libc, zbus==6.3.0(tokio,proxy), futures-lite==2.6.1`; windows `wasapi==0.27.0, qrcode==0.15.0, windows-sys==0.61.2` (22 Win32 features), `windows-core==0.62.2`, `windows==0.62.2` (17 features: Data_Xml_Dom, Foundation, UI_Notifications, Win32_Media_Audio, Win32_UI_Shell, …). **No dev-dependencies.**
- `crates/uniffi-bindgen/Cargo.toml`: `uniffi(cli, cargo-metadata)`.
- **Android test deps** (`android/app/build.gradle.kts`, `dependencies{}`): `testImplementation junit:junit:4.13.2, net.java.dev.jna:jna:5.19.1, org.robolectric:robolectric:4.16.1, androidx.compose.ui:ui-test-junit4`; `debugImplementation ui-test-manifest`. Root `android/build.gradle.kts`: AGP 9.4.1, Kotlin/Compose 2.3.21, ktfmt 0.59 format tasks. App: compileSdk/targetSdk 37, minSdk env `OMAMIC_ANDROID_MIN_API` default 23, flavors foss/play, `unitTests.isIncludeAndroidResources=true`, dependency locking on.

---

## 5. Baseline verification (run 2026-12-14, this machine)

- **Git:** `## main...forgejo/main [ahead 3]`, HEAD `1a05fd6`. Working tree at inspection: 9 deleted files under `docs/` (pre-existing, unstaged) + untracked `CORE-ENGINE-REPORT.md`, this dossier, `docs/vision.md`, posters, `video/`.
- **`cargo test --workspace --locked`: PASS, exit 0, 22.4 s.** Totals: **191 passed, 0 failed, 12 ignored** (203 run). Suites: desktop lib 82 passed/2 ignored (0.70 s), devices 2, routes 0 passed/**10 ignored**, core lib 58 (4.13 s), secure_peers 6 (2.21 s), phone lib 43 (15.01 s), doc-tests 0×3.
- **`./gradlew testFossDebugUnitTest`** (in `android/`): bare run **fails in 0.35 s** — `SDK location not found` (`ANDROID_HOME` unset in shell; SDK exists at `~/Android/Sdk`). With `ANDROID_HOME=$HOME/Android/Sdk` + `:app:cleanTestFossDebugUnitTest :app:testFossDebugUnitTest` (forced rerun, daemon-warm): **BUILD SUCCESSFUL, 46 tests, 0 failures/errors/skipped** (JUnit XML), ~0.55 s wall for the incremental rerun (compile tasks UP-TO-DATE).
- **ONNX/suppression models:** lookup order in `model_file()` (`suppression.rs:20-38`): `$OMAMIC_DATA_DIR` → `<exe_dir>/../share/omamic` → `<exe_dir>` → `$XDG_DATA_HOME/omamic` or `~/.local/share/omamic`; names `DeepFilterNet3_onnx.tar.gz` `:9`, `dpdfnet_baseline.onnx` `:10`. **Present on this machine:** `~/.local/share/omamic/DeepFilterNet3_onnx.tar.gz` (so DFN3 was available locally — but tests still early-return-pass when absent elsewhere, report A-F16). In-repo copies under `dist/build/model/`, `dist/pacman/src/…/share/omamic/`, `dist/pacman/pkg/…/usr/share/omamic/` (packaging artifacts, not source). **`dpdfnet_baseline.onnx`: not found in repo or user cache** (consistent with parked status, `suppression.rs:75-79`).

*Skipped/risk:* Windows-only paths and on-device behavior were read, not run; gradle timing is daemon-warm incremental, not cold CI. Findings and fix sequencing: see `CORE-ENGINE-REPORT.md` §6–§9.