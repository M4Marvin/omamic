# Omamic v3 Architecture & Layer 4/5 Context

> Read-only reconnaissance reference for the architect designing Layer 4 (unified desktop audio supervisor, backend hardening, click-free live voice reconfiguration, off-thread Windows readiness) and Layer 5 (v2 cleanup, CI, v0.1 release). Every claim below was checked against files on disk at the recorded HEAD; no tracked file was modified.

| Metadata | Verified value |
|---|---|
| Date | 2026-12-15 |
| Git | branch `main`, HEAD `3a8f1d719f455afd8e3342c70bbb8e360ee7683d`; tracked tree clean; untracked at start: `AUDIT-FIX-PACKETS.md`, `AUDIT-REMEDIATION-PLAN.md` |
| Workspace version | `0.7.0` (`Cargo.toml:7`; Android `versionName 0.7.0`/`versionCode 7`; Arch/AUR `pkgver=0.7.0`; Inno default `AppVersion "0.7.0"`) |
| Toolchain | Rust `1.99.0` (`rust-toolchain.toml:1-4`), edition `2024`, `rust-version = "1.99"` (`Cargo.toml:8-9`) |
| Plan-vs-disk corrections | `pairing_window.rs` is `crates/desktop/src/windows/pairing_window.rs`; `crates/core/src/pairing_uri.rs` does not exist — actual is `crates/state/src/pairing_uri.rs`; only `crates/state/clippy.toml` exists (no root `clippy.toml`); no `justfile` exists; CI is `.forgejo/workflows/` (`.github/workflows/` absent); no `omamic-vad` exists; Windows virtual audio is VB-CABLE only; no type named `MediaPump` exists (module `media_pump`, task struct `Pump`). |

## 1. Workspace Map & Engineering Gates

### 1.1 Crates

| Directory | Package / crate | Purpose | Key dependencies / outputs |
|---|---|---|---|
| `crates/state` | `omamic-state` / `omamic_state` | Pure sans-IO v3 domain: wire, bounded types, trust/registry, pairing URI, SAS, desktop/phone cores, `StreamSession` | `serde`, `serde_json`, `sha2`; dev `proptest` (`crates/state/Cargo.toml:9-15`). `#![forbid(unsafe_code)]` + denies `clippy::disallowed_types/methods` (`crates/state/src/lib.rs:8-9`). Modules: `desktop`, `pairing_uri`, `phone`, `registry`, `sas`, `session`, `trust`, `types`, `wire` (`lib.rs:11-19`). |
| `crates/core` | `omamic-core` / `omamic_core` | Shared protocol/transport/media/PCM/wake primitives; still carries legacy v2-shaped record protocol and session/trust types (see §7) | `rtrb`, `quinn`, `rustls`, `tokio`, `serde`, `serde_json`, `bytes`, `opusic-c` (`dred`), `rubato`, `audioadapter-buffers`, `sha2`, `socket2`, `omamic-state`; Linux/Android `libc` (`crates/core/Cargo.toml:9-33`). Modules: `media`, `pcm`, `protocol`, `session`, `transport`, `wake` (`lib.rs:1-6`). |
| `crates/desktop` | `omamic` / `omamic` | Desktop daemon, CLI, QUIC v3 server/coordinator, live runtime, persistence, discovery, doctor, platform audio, voice suppression | `omamic-core`, `omamic-state`, `quinn`, `tokio`, `serde`, `rcgen`, `getrandom`, `rtrb`, `sha2`, `nnnoiseless`, `ndarray`, `deep_filter` pinned git rev, `tract-onnx`, `rustfft`, `mdns-sd`; Linux `pipewire`, `libpulse-binding`, `libc`, `zbus`, `futures-lite`; Windows `wasapi`, `qrcode`, `windows-sys`, `windows-core`, `windows` (`crates/desktop/Cargo.toml:12-80`). Feature `test-tone = []` (`:9-10`). Binaries: `omamic` (`src/main.rs`), `omamicw` (`src/bin/omamicw.rs`). |
| `crates/phone` | `omamic-phone` / `omamic_phone` | Phone engine over `PhoneCore`, UniFFI API, Oboe actor/audio bridge, Android/host shim | `omamic-core`, `omamic-state`, `tokio`, `quinn`, `rcgen`, `getrandom`, `rtrb`, `serde`, `serde_json`, `uniffi`; Android `libc` (`crates/phone/Cargo.toml:9-25`). Lib crate types `staticlib`, `rlib`. |
| `crates/uniffi-bindgen` | `uniffi-bindgen` | UniFFI bindgen CLI | `uniffi` features `cli`, `cargo-metadata` (`crates/uniffi-bindgen/Cargo.toml:9-10`). |
| `video/` | `omamic-launch` `0.1.0` | Separate fframes demo project; **not** a root workspace member (`workspace = ["crates/*"]`, `Cargo.toml:1-4`; `video/Cargo.toml:1-33`) | independent workspace/profile. |

### 1.2 `crates/desktop` module map

Declared by `crates/desktop/src/main.rs:1-21`: `main.rs` (CLI; Windows `-ToastActivated` short-circuit `:41-46`), `bin/omamicw.rs` (Windows-subsystem launcher), `cli`, `approval`, `coordinator`, `server`, `media_pump`, `devices`, `discovery`, `identity`, `persistence`, `platform`, `log`, `ui_state`, `update_check`, Linux-only `notification`/`power`, `doctor/{mod,common,linux,windows}.rs`, Windows-only `windows/{mod,pairing_window,tray}.rs`, `audio/{mod,backoff,mic,tone,voice, voice/{suppression,worker,audit}, pipewire/{mod,capture}, pulse/{mod,capture}, wasapi/{mod,capture}}.rs`. Tests: `crates/desktop/tests/{devices,routes}.rs`, fixtures `tests/fixtures/speech.pcm`.

### 1.3 Gates, lints, toolchain, packaging

- Workspace clippy lints: `undocumented_unsafe_blocks = "deny"`, `multiple_unsafe_ops_per_block = "deny"` (`Cargo.toml:12-14`), inherited by all workspace crates via `[lints] workspace = true`. Only `crates/state/clippy.toml` exists: bans ambient clocks, locks, threads, UDP/TCP, std maps/sets, filesystem/process/stdio types and methods (`crates/state/clippy.toml:5-33`).
- Profiles: `dist` inherits release, thin LTO, codegen-units 1 (`Cargo.toml:34-37`); dev dependencies + all packages `opt-level = 2`, `debug = "line-tables-only"` (`:40-42`); `tract-core` dev `debug-assertions = false` (`:44-49`). Most deps version-pinned exact in `Cargo.toml:16-32`.
- `mise.toml:1-3` only installs Rust `1.99.0` (with `mr_boxington`); no tasks/env. No `justfile`/`Justfile` anywhere. `.envrc:1` uses default Nix devShell.
- CI (`.forgejo/workflows/ci.yml`): `rust` job on `beast`: `cargo fmt --check` (`:14-15`), `cargo clippy --workspace --all-targets --locked` (`:16-17`), `cargo test --workspace --locked` (`:18-19`); `android` job: `./gradlew testFossDebugUnitTest --no-daemon` in `android` (`:21-27`). No Windows compile/test, no `--all-features` (`test-tone`), no `--ignored` audio tests, no deny/license/contrast gate.
- Android build (`android/app/build.gradle.kts`): AGP 9.4.1/Kotlin 2.3.21/Compose (`android/build.gradle.kts:1-5`); Gradle wrapper 9.6.0; compile/targetSdk 37, NDK `28.2.13676358`, minSdk 23, flavors `foss`/`play`, versionCode 7 / versionName `0.7.0` (`android/app/build.gradle.kts:23-67`); builds Rust via `cargo ndk -p omamic-phone` for arm64-v8a/x86_64 (`:162-196`). Android JVM tests depend on host `cargo rustc --crate-type cdylib -p omamic-phone` (`:289-320`). Nix `.#android` supplies JDK 17, cargo-ndk, SDK/NDK (`flake.nix:112-131`).
- Release (`.forgejo/workflows/release.yml`): tag `v*` must match `Cargo.toml` version (`:23-28`), fmt (`:30-31`), brand grep (`:33-43`), Linux `cargo build --locked --profile dist -p omamic`, model fetch, CMake/CPack tar+deb+rpm (`:45-61`), Android `assembleFossRelease` + APK sign (`:63-84`), checksums/Forgejo release/GitHub mirror (`:86-135`). No Windows, aarch64 Linux, clippy, tests, or Gradle lint.
- Packaging: `packaging/linux/CMakeLists.txt` (default `OMAMIC_VERSION "0.5.0"`, overridden by workflow `:6`), `packaging/linux/omamic.service.in`, `nix/module.nix`, Arch/AUR identical `PKGBUILD` (`omamic-bin`, 0.7.0, GitHub URLs), Windows `packaging/windows/omamic.iss` (Inno Setup 6, MSVC build, UDP 47165 firewall, HKCU Run, `--first-run`), `packaging/{fetch-model.sh,install.sh,licenses.sh,release-notes.sh,site.sh}`. No flatpak/winget/Homebrew/Snap/macOS packaging.
- Nix (`flake.nix`): `packages.x86_64-linux.omamic` reads workspace version, pins DeepFilterNet rev/hash, bundles model and user unit (`:52-81`); devShells `default` (pipewire/wireplumber/pulseaudio/cargo-deny), `android`, `windows` (rustup + mingw cross compiler + linker env, `:84-96`, Linux-host GNU shell only; no CI/test automation). `.cargo/config.toml:1-8`: MSVC static CRT rustflag + CMake toolchain setting `OPUS_STATIC_RUNTIME ON` (`.cargo/static-crt.cmake:1`).

## 2. Desktop Threading, Ownership & State-Core Boundary

### 2.1 `omamic-state` audio/route/voice/fault types (verbatim fields/variants, comments/whitespace trimmed)

```rust
// crates/state/src/types.rs:430-433, 442-450, 475-509
pub enum Stream { Mic, Playback }
pub enum Code { Busy, Unauthorized, Unsupported, Invalid, RevisionConflict, RouteConflict }
pub enum Failure {
    InUse { owner: Option<DisplayName>, generation: Generation }, Revoked, ConnectTimeout,
    ControlTimeout, IdentityChanged, ProtocolMismatch, ComputerRefused { code: Code },
    UnexpectedReply, Cancelled, NoDesktopSelected, AudioUnavailable, PairingRejected,
    PairingTimedOut, DesktopUnavailable, PairingFailed { outcome: crate::wire::PairFinalOutcome },
    AudioFault { stream: Stream }, DesktopStorageFailed, LocalStorageFailed, EpochExhausted,
}

// crates/state/src/types.rs:514-523, 681-763
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedSettings {
    pub revision: Revision, pub route: Route, pub label: Option<EndpointText>,
    pub voice: VoiceSettings, pub saved_trusted: bool, pub check_updates: bool,
}
pub enum VoiceRuntime { Off, Active, Bypassed, Recovering }
pub enum Suppression { #[default] None, Rnnoise, DeepFilterNet }
pub enum SuppressionLevel { Light, #[default] Balanced, Max, CustomDb(CustomSuppressionDb) }
impl SuppressionLevel {
    pub fn is_balanced(&self) -> bool;
    pub fn atten_lim_db(self) -> f32; // 9.0 / 18.0 / 100.0 / db.get()
}
pub struct VoiceChainConfig { pub high_pass: bool, pub voice_gate_expander: bool, pub auto_leveling: bool }
pub struct VoiceSettings {
    pub suppression: Suppression, pub level: SuppressionLevel,
    pub voice_chain: VoiceChainConfig, pub eq_db: [GainDb; 3],
}
impl VoiceSettings { pub fn enabled(&self) -> bool; }

// crates/state/src/types.rs:765-792, 848-862
pub enum Route { Mirror { name: Option<EndpointText> } }
impl Route { pub fn output(&self) -> Option<&EndpointText>; }
pub struct DesktopRoutes {
    pub voice_runtime: Option<VoiceRuntime>, pub mic_available: Option<bool>,
    pub platform: PlatformText, pub name: EndpointText, pub endpoints: EndpointList,
    pub effective: Option<Route>, pub resolved: Option<EndpointText>, pub revision: Revision,
    pub voice: VoiceSettings, pub suppression_algorithms: SuppressionList,
}
```

Bounds: `GainDb` −12..=12 (`types.rs:261-277`), `CustomSuppressionDb` 3..=100 (`:309-358`), lists bounded (`EndpointList` ≤32, `SuppressionList` ≤8; `:9-22,347-421,794-846`). Wire v3: `ALPN = b"omamic/3"`, port 47165, `FRAME=480`, `MAX_DATAGRAM=1100`, `MAX_CONTROL=65536` (`crates/state/src/wire.rs:11-18`); `ClientMessage`/`ServerReply`/`ServerPush`/records at `wire.rs:109-216`. `Failure::AudioFault`/`AudioUnavailable` are currently produced/consumed only by phone state (`crates/state/src/phone.rs:879-897,1951-1974`; `crates/phone/src/failure.rs`); desktop never emits them.

```rust
// crates/state/src/desktop.rs:46-57, 90-187, 254-425 (fields/variants verbatim, whitespace compacted)
pub struct DesktopConfig {
    pub desktop_cert: CertDer, pub trusted_mode: bool, pub mic_available: bool,
    pub voice_runtime: VoiceRuntime, pub platform: PlatformText, pub name: EndpointText,
    pub endpoints: EndpointList, pub suppression_algorithms: SuppressionList,
    pub persisted: PersistedSettings,
}
pub enum MicSessionState {
    Stopped,
    Starting { op: OpId, req: ReqId, epoch: Epoch, voice_snapshot: VoiceSettings },
    Running { epoch: Epoch },
}
pub enum PlaybackSessionState {
    Stopped, Reopening { op: OpId, pending_start: Option<(ReqId, Epoch)> },
    Running { epoch: Epoch },
}
pub enum PersistCommitPhase { WaitingWorker, WaitingPersist, BothReady }
pub enum PendingSettingsOp {
    PreparingVoice { op: OpId, req: ReqId, expected: Revision, voice: VoiceSettings },
    PersistingVoice { op: OpId, req: ReqId, expected: Revision, voice: VoiceSettings,
                      next_rev: Revision, phase: PersistCommitPhase },
    ApplyingRoute { op: OpId, req: ReqId, expected: Revision, route: Route, next_rev: Revision },
    OpeningRoute { op: OpId, req: ReqId, route: Route, next_rev: Revision },
    RollingBackRoute { op: OpId, req: ReqId },
}
pub struct ActiveSession {
    pub conn: ConnId, pub cert: CertDer, pub fingerprint: Fingerprint, pub name: DisplayName,
    pub session_op: OpId, pub session: StreamSession, pub mic: MicSessionState,
    pub mic_worker: Option<OpId>, pub playback: PlaybackSessionState,
    pub settings_op: Option<PendingSettingsOp>,
}
pub enum LeaseState {
    Free, Owned(ActiveSession),
    HandingOver { departing: ConnId, departing_op: OpId, departing_name: Option<DisplayName>,
                  pending_grant: Option<PendingGrant>, deadline: MonoMs },
    Resetting { departing_op: OpId },
}
pub enum DesktopEvent {
    ConnectionOpened { conn: ConnId, cert: CertDer, source: PeerSourceId },
    ConnectionAuthenticated { conn: ConnId }, WireIn { conn: ConnId, record: ClientRecord },
    Disconnected { conn: ConnId }, AudioHardwareReleased { session_op: OpId },
    MicWorkerReady { op: OpId }, MicWorkerFailed { op: OpId },
    SettingsPersisted { op: OpId, result: Result<(), Code> },
    RouteOpened { op: OpId, result: Result<(), Code> },
    TrustPersisted { op: OpId, result: Result<(), Code> },
    TrustTouchPersisted { op: OpId, fingerprint: Fingerprint, unix_secs: UnixSecs },
    ServerNonceGenerated { op: OpId, nonce: [u8; 32] },
    OutputsChanged { endpoints: EndpointList, resolved: Option<EndpointText> },
    MicAvailabilityChanged(bool), VoiceRuntimeChanged(VoiceRuntime), CaptureFaulted,
    PowerSuspended, PowerResumed, HumanApproved { op: OpId }, HumanDeclined { op: OpId },
    ForgetPhone { cert: CertDer }, ForgetAllPhones,
    QrTokenSet { token: PairToken, expires_at: MonoMs }, QrTokenCleared,
    ActivateQr { token: PairToken, expires_at: MonoMs }, DeactivateQr,
    SetMuted(bool), ToggleMute, RttUpdated { conn: ConnId, rtt_ms: u32 },
    StorageDurabilityUncertain, DeadlineReached,
}
pub enum DesktopEffect {
    Send { conn: ConnId, record: ServerRecord },
    CloseConnection { conn: ConnId, code: CloseCode },
    RequestHumanApproval { op: OpId, conn: ConnId, code: String, name: DisplayName,
                           replaces: Option<Fingerprint> },
    CancelHumanApproval { op: OpId }, PersistTrust { op: OpId, trust: TrustStore },
    PersistSettings { op: OpId, settings: PersistedSettings },
    OpenRoute { op: OpId, route: Route },
    SpawnVoiceWorker { op: OpId, voice: VoiceSettings, epoch: Epoch },
    PrepareVoiceWorker { op: OpId, voice: VoiceSettings },
    GenerateServerNonce { op: OpId }, ForceResetAudioHardware { session_op: OpId },
    RetireVoiceWorker { op: OpId }, SwapVoiceWorker { op: OpId },
    AcquireAudioHardware { session_op: OpId }, ReleaseAudioHardware { session_op: OpId },
    StartMicStream { epoch: Epoch }, StopMicStream,
    StartPlaybackStream { epoch: Epoch }, StopPlaybackStream, ResumeNetworkAndAudio,
}
pub struct DesktopSnapshot {
    pub peers: Vec<(ConnId, ConnectedPhone)>, pub lease_owner: Option<ConnId>,
    pub generation: Generation, pub running: RunningStreams, pub revision: Revision,
    pub voice: VoiceSettings, pub route: Route, pub persisted: PersistedSettings,
    pub failed: bool, pub pairing_active: bool, pub trusted_fingerprints: Vec<Fingerprint>,
    pub muted: bool, pub qr_token: Option<PairToken>,
}
pub fn handle(&mut self, now: MonoMs, wall: UnixSecs, event: DesktopEvent) -> Vec<DesktopEffect>; // :517-522
```

### 2.2 Thread, task, ownership and channel topology

| Owner / thread / task | Role and primitives |
|---|---|
| Main/backend thread | Runs `audio::run` (`crates/desktop/src/main.rs:59-63` → `audio/mod.rs:34-51`): PipeWire/Pulse mainloop on Linux or WASAPI audio loop on Windows. Owns backend streams/modules/COM-listeners, `PcmConsumer`/`PcmProducer` ends, capture callback rings; signals `Wake` and pushes `Demand`. |
| `omamic-engine` OS thread | Spawned by `server::start` (`server.rs:898-923`), runs a **single-thread Tokio runtime** (`Builder::new_current_thread().enable_all().block_on(listen)`, shutdown timeout 5 s). Only this thread mutates `DesktopCore` via coordinator. Hosts coordinator task, per-connection QUIC tasks, `MediaPump` task, persistence actor, `devices` IPC, outputs/mic/accept watcher tasks, Linux logind/notification, and `spawn_blocking` pool for worker build/drop, Receiver/Encoder creation, persistence writes, Worker recovery. |
| `omamic-voice` OS threads | One per background `Worker` (DeepFilterNet/DpdfNet) (`worker.rs:707-769`); owns thread-local Tract pipeline, builds a current-thread Tokio runtime only for `WakeListener`; crosses via two 8-slot `rtrb` rings (`Job`/`Reply`) + separate `job_wake`/`reply_wake`. |
| `omamic-devices` OS thread (Windows) | `serve_devices` (`wasapi/mod.rs:363-477,587-603`), COM MTA; owns device enumerator/notification callbacks; talks to audio thread via `std::sync::mpsc<DeviceWork>` and `sync_channel::<Ready>(4)` + Win32 auto-reset `Signal` event. |
| `omamic-tray` OS thread (Windows) | Tray hidden HWND + pairing window message loop and both HWNDs (`tray.rs:119-221`); registration callback posts messages. |
| Other OS threads | `omamic-stdin` lazily on Linux terminal approval (`approval.rs:76-93`), `omamic-update` WinHTTP check thread (`tray.rs:107-116`). |

Shared state / channels:
- Coordinator: `input_tx: mpsc::UnboundedSender<CoordinatorInput>` (`Desktop` events, connections, outputs, mic availability, capture/pump faults, forgotten-peer searches, approvals completions); `shutdown_tx: Arc<watch::Sender<bool>>` (`coordinator.rs:35-56,164-169,246-280`). Loop `select!` on shutdown, UI command rx, deadline timer, input rx (`:731-777`).
- Per connection: outbound `mpsc::channel::<ServerRecord>(33)`, `preempt_tx: oneshot::Sender<CloseCode>`, task `JoinHandle`, `DisconnectGuard` on Drop (`coordinator.rs:282-303,621-640,781-794`). `DesktopEffect::Send` uses `try_send`; stalled non-terminal queue closes connection with `Failed` (`:375-395`).
- `UiState`: one `Mutex<UiSnapshot>` (`connected_phones`, `rtt_ms`, `muted`, `mic_level`, `mic_available`, `paired_empty`, `just_paired_phone`, `pairing_uri`, `pairing_endpoint`, `update_version`, `suspended`), unbounded `mpsc::UnboundedSender<UiCommand>`, `command_rx` taken once by coordinator, `refresh_cb: Mutex<Option<Arc<dyn Fn()+Send+Sync>>>` (`ui_state.rs:34-56`). `notify_ui` clones callback under lock and invokes it outside (`:86-93`).
- Persistence actor: unbounded `PersistCommand` channel (`SaveSettings`, `SaveTrust`, `Flush(oneshot)`), FIFO, writes in `spawn_blocking`, returns `SettingsPersisted`/`TrustPersisted` events; `SyncUncertain` emits `Err(Code::Busy)` then `StorageDurabilityUncertain` (`persistence.rs:199-319`).
- `LiveCoordinatorRuntime` (`server.rs:265-289`): `Arc<Mutex<...>>` around idle `rig: Option<SessionAudioRig>`, active `pump: Option<MediaPumpHandle>`, `rig_return_rx`, `pending_workers: HashMap<OpId, Worker>`, `installed_worker: Option<OpId>`, `resolved_watch`; `AtomicBool playback_active`; `watch::Sender<u64>` for `fatal`, `resume`, `discovery`; `approvals` map; `commands: Arc<CommandSender>`; `command_slots: Arc<Semaphore>` (capacity **1**); `active_release: {session_op, force_tx}`. Guards documented as dropped before `await`; visible nested lock orders are `pump→installed` (`:302-311`), `pump→rig` (`:716-729`); attach/release take locks sequentially.
- `SessionAudioRig` is move-owned into pump and returned on shutdown (`media_pump.rs:53-73,196-207,290-298`); `MediaPumpHandle` owns unbounded cmd sender + task (`:109-132`). Rings: capture `rtrb::RingBuffer<Captured>(2048)` (42.7 ms stereo), demand `RingBuffer<Demand>(8)`, virtual mic `pcm::channel()` `RingBuffer<f32>(4096)` mono (85.3 ms), `RATE=48_000` (`audio/mod.rs:59`; `server.rs:60-96`; `core/src/pcm.rs:3-12`). `Wake`: Linux/Android nonblocking `eventfd` + `AsyncFd`; other OS `tokio::sync::Notify` (`wake.rs:11-115`). `CaptureCommand = (CaptureOperation, OwnedSemaphorePermit)` (`server.rs:67-81`).
- Linux pipes: PipeWire `pw::channel` for `CaptureCommand` + failure `()` channel, `watch::channel` outputs/resolved (`pipewire/mod.rs:93-129`; `capture.rs:132,301`); Pulse `std::sync::mpsc<CaptureCommand>` + `Wake` IO event, `watch` outputs/resolved, process-wide SIGTERM/SIGINT `STOPPED` + `STOP_WAKE` eventfd (`pulse/mod.rs:342-425,447-473,504-522`). Windows pipes: `CommandSender(Arc<Commands>)` mpsc `DeviceWork` + `Ready` sync channel/event (`wasapi/mod.rs:308-358,582-586`).

Completion boundary: `CoordinatorInput`/`CoordinatorRuntime` are the sole runtime seam (`crates/desktop/src/coordinator.rs:35-56,63-162`):

```rust
pub enum CoordinatorInput {
    Desktop(DesktopEvent),
    NewConnection { conn: quinn::Connection, source: PeerSourceId },
    ForgetPeer { query: String, reply: oneshot::Sender<Result<String, String>> },
    ForgetAll { reply: oneshot::Sender<Result<Vec<String>, String>> },
    OutputsChanged { endpoints: EndpointList, resolved: Option<EndpointText> },
    MicAvailabilityChanged(bool), CaptureFaulted,
    PumpFault(crate::media_pump::PumpFault),
    ListTrusted(oneshot::Sender<Vec<SavedPeer>>),
}
pub trait CoordinatorRuntime: Send + Sync {
    fn spawn_voice_worker(&self, tx: &mpsc::UnboundedSender<CoordinatorInput>, op: OpId, voice: VoiceSettings, epoch: Epoch);
    fn start_mic_stream(&self, epoch: Epoch);
    fn stop_mic_stream(&self);
    fn start_playback_stream(&self, epoch: Epoch);
    fn stop_playback_stream(&self);
    fn prepare_voice_worker(&self, tx: &mpsc::UnboundedSender<CoordinatorInput>, op: OpId, voice: VoiceSettings);
    fn retire_voice_worker(&self, op: OpId);
    fn swap_voice_worker(&self, op: OpId);
    fn open_route(&self, tx: &mpsc::UnboundedSender<CoordinatorInput>, op: OpId, route: Route);
    fn attach_session_hardware(&self, tx: &mpsc::UnboundedSender<CoordinatorInput>, conn: ConnId, session_op: OpId, quinn_conn: quinn::Connection);
    fn release_session_hardware(&self, tx: &mpsc::UnboundedSender<CoordinatorInput>, session_op: OpId, force: bool);
    fn request_human_approval(&self, tx: &mpsc::UnboundedSender<CoordinatorInput>, op: OpId, code: String, name: DisplayName, replaces: Option<(String, u64)>);
    fn cancel_human_approval(&self, op: OpId);
    fn force_reset_audio_hardware(&self, tx: &mpsc::UnboundedSender<CoordinatorInput>, session_op: OpId);
    fn generate_nonce(&self) -> Result<[u8; 32], String>;
    fn refresh_discovery(&self, pairing_uri: Option<String>);
    fn on_power_resume(&self);
}
```

Effect completion audit: `PersistSettings` → `SettingsPersisted{op}` (only if persistence actor alive); `OpenRoute` → `RouteOpened{op}`; `SpawnVoiceWorker`/`PrepareVoiceWorker` → `MicWorkerReady|Failed{op}` (plus unkeyed `VoiceRuntimeChanged`); `AcquireAudioHardware`/`ReleaseAudioHardware` → `AudioHardwareReleased{session_op}` (release may never emit if rig lost → fatal); `StartMicStream`/`StopMicStream`/`StartPlaybackStream`/`StopPlaybackStream` have **no** completion/failure event. `CoordinatorRuntime` default `request_human_approval_from` passes socket address; all other methods are implemented by `LiveCoordinatorRuntime` (`server.rs:586-894`).

### 2.3 Effect call flows and feedback paths

- **Acquire/hardware attach**: `AudioHardwareReleased` grants new lease and emits `AcquireAudioHardware` (`desktop.rs:1324-1363`). Coordinator dispatch sets `active_session` and calls `runtime.attach_session_hardware` (`coordinator.rs:500-511`): takes idle rig; if missing logs and bumps `fatal_tx`; else creates `rig_return` channel, spawns `MediaPumpHandle::spawn(MediaPumpArgs{conn, rig, rig_return, ui, events})`, stores in `pump` (`server.rs:755-781`).
- **StartMic**: `start_stream` validates owner/epoch/`mic_available`, rejects `Busy` if `Starting` or voice settings op, snapshots `settings.voice`, sets `MicSessionState::Starting`, emits `SpawnVoiceWorker` (`desktop.rs:2057-2121`). Runtime `spawn_voice_worker` → `spawn_worker_build(..., install=true)` builds `Worker::try_new(core_voice(voice))` in `spawn_blocking`, falls back to `Suppression::None` on failure, installs via `install_worker_on` (pump command `InstallVoiceWorker`, or `pending_workers` if no pump), emits `VoiceRuntimeChanged(runtime)` + `MicWorkerReady{op}` (`server.rs:295-326,531-597`). `mic_worker_ready` calls `StreamSession::start(Mic)`; on Ok sets Running, emits `StartMicStream`, replies `Status` (`desktop.rs:2274-2389`). Coordinator calls `runtime.start_mic_stream(epoch)` → `pump.start_mic` bool ignored (`server.rs:599-603`); pump `StartMic` resets voice, creates `Receiver::try_new` via `spawn_blocking`, clears block, sets reset flag (`media_pump.rs:407-435`). Failure of `Receiver::try_new` sends `PumpFault::MicReceiver`; coordinator only logs it (`coordinator.rs:698-702`).
- **StopMic**: `stop_stream` errors pending start with `Busy`, stops session stream, clears worker state, emits `StopMicStream` if running and `RetireVoiceWorker{old op}`, replies Status (`desktop.rs:2164-2223`). Runtime calls `pump.stop_mic` (ignored bool) and op-aware retire: if installed op matches, sends `RetireVoiceWorker`; else drops pending off-thread (`server.rs:605-609,650-665`). Pump neutralizes receiver/mic block/reset; op-aware retire drops only matching installed worker off-thread (`media_pump.rs:436-441,487-494`).
- **StartPlayback**: `start_stream(Playback)` if `ApplyingRoute` parks in `PlaybackSessionState::Reopening{op,pending_start}`; else `session.start`, sets Running, emits `StartPlaybackStream`, replies Status immediately (`desktop.rs:2122-2160`). Runtime sets `playback_active=true`, calls `pump.start_playback` (ignored), spawns detached task sending `CaptureOperation::Active(true)` and discards bool reply (`server.rs:611-624`). Pump creates `Encoder::try_new` via `spawn_blocking`; failure emits `PumpFault::PlaybackEncoder` → coordinator maps to `CaptureFaulted` (`media_pump.rs:442-469`; `coordinator.rs:692-697`). Stop is symmetric (`desktop.rs:2196-2206`; `server.rs:626-639`; `media_pump.rs:470-473`).
- **Route change**: `apply_route` rejects settings op (`Busy`) and playback Running/Reopening (`RouteConflict`), checks revision, writes full `PersistedSettings` with `next_rev=expected+1` via `PersistSettings` (`desktop.rs:2391-2401,2497-2540`). On `SettingsPersisted Ok` → `OpeningRoute` + `OpenRoute` (`:2604-2635`). Runtime `open_route` spawns task: `capture_command` 3 s timeout around `CaptureOperation::Route`; on `Some(capture)` stores new `resolved_watch`, installs into pump or idle rig, re-sends `Active(true)` if `playback_active` (discarded), sends `RouteOpened{op, Ok}` else `Invalid` (`server.rs:688-753`). Backends install new capture before replying (PipeWire `pipewire/mod.rs:223-232`; Pulse `pulse/mod.rs:570-584`; WASAPI device/audio handoff `wasapi/mod.rs:431-445,618-635`). Core `route_opened` Ok adopts route/revision and completes pending playback reopen; Err rolls back disk to previous route/revision using same `op`, then replies `RouteConflict`; rollback persist result is ignored (`desktop.rs:2686-2760,2636-2644`).
- **Voice settings**: `apply_voice` checks owner/revision/busy/supported suppression, sets `PreparingVoice`, emits `PrepareVoiceWorker` (`desktop.rs:2453-2495`). Runtime `spawn_worker_build(install=false)` builds worker into `pending_workers`, emits `VoiceRuntimeChanged` + `MicWorkerReady` (`server.rs:531-583,641-648`). Core transitions `PreparingVoice`→`PersistingVoice{WaitingPersist}`, emits `PersistSettings` (`desktop.rs:2320-2353`); persistence Ok sets `BothReady`; `try_commit_settings` adopts revision, replies Status, pushes `DesktopRoutes`, emits `SwapVoiceWorker` if mic Running else retire (`:2403-2452`). Runtime swap removes pending and sends `InstallVoiceWorker` to pump; pump replaces worker, dropping old off-thread (stale install only rejected when incoming `op < current`) (`server.rs:667-686`; `media_pump.rs:474-486`).
- **Release/handover**: release/disconnect/takeover stops streams, retires workers, moves lease to `HandingOver` and emits `ReleaseAudioHardware` (`desktop.rs:1254-1280,1292-1322,1365-1407`). Coordinator clears `active_session` immediately and spawns `release_inner`: clears installed worker, `Active(false)` best-effort (3 s timeout), takes pump, shutdown ≤2 s (or force abort), collects rig from ack or `rig_return`, stores idle rig **before** emitting `AudioHardwareReleased`; if rig lost logs, bumps `fatal_tx`, never emits released (`server.rs:382-491,513-519`). Coordinator teardown release uses same path for currently tracked active session; it does not await an in-flight release task (`coordinator.rs:710-728`).
- **Availability/outputs/faults**: outputs watcher performs initial inventory and follows backend `outputs` + `resolved` watches → `OutputsChanged` (`server.rs:999-1160`; `desktop.rs:571-578`). Mic availability is polled by a 250 ms Tokio interval on `Arc<AtomicBool>` → `MicAvailabilityChanged` (`server.rs:1161-1177`); false stops mic/retires worker, errors pending start `Busy`, pushes routes to all (`desktop.rs:579-615`). `CaptureRoute.fault` or closed `resolved` watch makes pump drop `capture`, clear partial Opus frame, send `CaptureFaulted` (`media_pump.rs:396-402,503-510,677-685`); core stops **playback only**, errors pending reopen start `Busy`, pushes routes/status (`desktop.rs:1409-1437`). Power suspend stops both streams/retires mic worker; resume pushes routes/status and emits `ResumeNetworkAndAudio` (`desktop.rs:1439-1484,622-626`; runtime bumps `resume_tx`, Windows also `commands.notify_power_resume`, `server.rs:888-893`). Linux logind watcher translates `PrepareForSleep` and synthesizes Resume if stream dies suspended (`power.rs:24-108`).

## 3. Desktop Audio Backends (PipeWire vs Pulse vs WASAPI)

### 3.1 Shared backend contract types (verbatim fields/variants)

```rust
// crates/desktop/src/audio/mod.rs:13-38,58-95
#[cfg(target_os = "linux")]
pub enum CommandSender {
    PipeWire(::pipewire::channel::Sender<crate::server::CaptureCommand>),
    Pulse(pulse::CommandSender),
}
#[cfg(windows)] pub type CommandSender = wasapi::CommandSender;
pub fn run(tone: bool, route: Option<omamic_core::protocol::Route>,
           trusted: Option<bool>) -> Result<(), Box<dyn std::error::Error>>;
pub const CAPACITY: usize = 2048;
pub struct Captured {
    pub samples: [f32; 2], pub at: std::time::Instant,
    pub gap: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl Captured { pub fn new(samples: [f32; 2], at: Instant, gap: Arc<AtomicBool>) -> Self; }
pub fn stereo(bytes: &[u8]) -> impl Iterator<Item = [f32; 2]> + '_;

// crates/desktop/src/server.rs:60-96
pub struct Demand { pub frames: usize, pub at: Instant, pub reset: bool }
pub enum CaptureOperation {
    Active(bool, oneshot::Sender<bool>),
    Inventory(oneshot::Sender<std::result::Result<Vec<Endpoint>, String>>),
    Route(Route, oneshot::Sender<Option<CaptureRoute>>),
}
pub type Resolved = tokio::sync::watch::Receiver<Option<String>>;
pub struct CaptureRoute {
    pub samples: rtrb::Consumer<crate::audio::Captured>,
    pub fault: Arc<AtomicBool>, pub resolved: Resolved,
}
pub type CaptureCommand = (CaptureOperation, tokio::sync::OwnedSemaphorePermit);
pub struct AudioHardware {
    pub rig: SessionAudioRig, pub mic_available: Arc<AtomicBool>, pub route: StateRoute,
    pub label: Option<String>, pub outputs: tokio::sync::watch::Receiver<()>,
    pub commands: crate::audio::CommandSender, pub command_slots: Arc<tokio::sync::Semaphore>,
    pub trusted_override: Option<bool>, pub ui: Arc<UiState>,
}

// crates/desktop/src/audio/mic.rs:6-33
#[derive(Default)]
pub struct Control {
    pub format_ready: AtomicBool, pub reset: Arc<AtomicBool>, pub callbacks: AtomicU64,
    pub frames: AtomicU64, pub silence: AtomicU64,
}
pub fn render(consumer: &mut PcmConsumer, control: &Control, bytes: &mut [u8], requested: u64) -> usize;
```

Selection: `audio::run` takes `server::claim()` lock, then on Linux selects Pulse only if `!tone && pulse::serves_audio()` (opens a Pulse connection, checks server name lacks `"pipewire"`), else PipeWire; Windows always `wasapi::run` (rejects tone) (`audio/mod.rs:34-51`; `pulse/mod.rs:198-204`). Each backend has its own outer restart loop with jittered `Backoff` 188–8000 ms (`backoff.rs:7-25`); there is no shared trait, no runtime backend switch/fallback, and each restart creates a fresh `UiState` + coordinator from disk (`pipewire/mod.rs:98-150`; `pulse/mod.rs:436-499`; `wasapi/mod.rs:513-574`; `server.rs:898-923`).

### 3.2 Lifecycle / fault / cleanup matrix

| Concern | PipeWire (`audio/pipewire/`) | PulseAudio (`audio/pulse/`) | WASAPI (`audio/wasapi/`) |
|---|---|---|---|
| Startup & acquisition order | `pw::init`, `MainLoopRc`, TERM/INT handlers (`mod.rs:22-44`). `serve`: load settings → `ContextRc`/`connect_rc` → `watch_core` → `Graph::new` (registry + metadata bind + 2 × 1 s roundtrips) → `Wake` → attempt capture open (error swallowed) → `pw::channel` command attach → PCM/Control/demand ring → `AudioHardware`/`UiState` → `server::start` (spawns `omamic-engine`) → `Microphone::open` → `mainloop.run` (`:70-151`; `capture.rs:126-173,241-265`). | `serve`: load settings → `Server::connect` (`Mainloop`, `Proplist`, `Context::new_with_proplist`, connect `NOAUTOSPAWN`, pump 2 s to Ready) → stop-eventfd IO (`mod.rs:407-427,61-87`). `serve_connected`: `remove_stale` (`module-null-sink`/`module-remap-source`) → PCM/Control/Wake/demand → `Microphone::open` (loads both modules, creates/writes stream, waits Ready; explicit unload on internal failure) → subscribe SERVER+SINK → attempt capture open (error swallowed) → command mpsc/Wake IO event → `AudioHardware`/`UiState` → `server::start` → `pump` loop (`:429-500,162-181,215-325`). | `serve`: `initialize_mta` + `Com` guard → `pro_audio_thread` (MMCSS) → load settings → `MicSink::open` (enumerate render, pick VB-CABLE, shared event float/48k/2ch, 200 ms buffer, start) → attempt `Capture::open` (error swallowed) → `Wake`/rig/rings/commands → `UiState` → `server::start` → **tray::start** → create `Signal` + handoff channel → spawn `omamic-devices` (`serve_devices`) → audio loop (`mod.rs:479-605`; `serve_devices` `:363-477`). |
| Early-error cleanup / leaks | RAII listeners/streams; explicit `Drop` disconnects `Microphone`/`Capture` (`mod.rs:244-248`; `capture.rs:272-276`); `Graph` field order listener-before-registry; `Graph::new`/roundtrip errors return before streams. If `Microphone::open` fails after `server::start`, `?` drops `Network` (sends stop + joins) (`mod.rs:133-150`; `server.rs:228-237`). Capture route open errors preserve previous `capture`/watched (only set after successful connect) (`mod.rs:223-232`; `capture.rs:302-307`). **Gap:** capture stream lives in `answer` closure and is dropped only when `serve` locals drop after `network.finish()`, so disconnect can trail network teardown (`mod.rs:138-151`). No module loads. | `Server::Drop` disconnects context before mainloop fields drop (`mod.rs:46-57`). `Microphone::open` unloads sink if remap fails and both if stream fails (`:238-254`); `Capture::open` on error calls `capture.close()` + `server.finish()` (`capture.rs:104-117`). **Leak:** after `Microphone::open`, early `?` in `serve_connected` (`commands_wake` creation `:447` or `server::start` `:482`) returns without `microphone.close(server)`; `Microphone`/`Capture` have **no `Drop`**, so loaded Pulse modules/streams are not unloaded until next `remove_stale`/restart. Normal teardown must explicitly `capture.close` + `microphone.close` (reverse module unload) + `server.finish` (`:483-499`). | RAII: `Com` deinit MTA; `Render`/`Capture` Drop calls `stop_stream`; `Signal` closes HANDLE; `Handoff::drop` sets signal; `Commands::drop` sends `DeviceWork::Closed` (`mod.rs:75-105,293-321`; `capture.rs:168-172`). Early `?` after render/capture opens drops streams and `Com`; after `server::start`, dropping `Network` stops/joins engine (e.g. `Signal::new?` `:581`, thread spawn `?` `:602`). `serve_devices` COM-init failure logs and returns, handoff wakes audio loop which exits with `"the device thread stopped"`. **Gap:** `omamic-devices` `JoinHandle` is never joined, only polled by `is_finished()` in loop condition and detached on return (`:587-603,607,697-703`); teardown can return before its COM cleanup finishes. |
| Capture open failure / `mic_available` / pinned fallback | Capture error logged, `.ok().unzip()` → rig `capture=None` but mic availability hardcoded `AtomicBool::new(true)` (`mod.rs:89-92,109`). Pinned route requires sink name `!ours`; props `target.object`, `stream.capture.sink`, `node.autoconnect`, `node.dont-reconnect`, `node.dont-fallback` (`capture.rs:181-195,335-341`). Pinned sink removal sets `fault=true` + wake, no backend fallback/reopen (`capture.rs:108-113`); follow mode uses WirePlumber default; no auto-reopen after initial failure. `Active` returns false if capture None or `set_active` fails (`mod.rs:213-219`). | Capture error logged, `capture=None`; mic availability hardcoded true (`mod.rs:443-446,466`). Pinned route excludes `omamic.*` sinks, `DONT_MOVE`, resolved=name; missing output/sink → error; no fallback/reopen except stream state fault (`capture.rs:22-79,185-193`). Follow `@DEFAULT_MONITOR@`, no `DONT_MOVE`; relies on Pulse default-monitor semantics; `follow()` mutes if default is own `MIC_SINK`, updates resolved else (`capture.rs:121-209`). `Active` false reply if capture None or cork/uncork rejected (2 s wait) (`mod.rs:561-566`; `capture.rs:211-227`). | `MicSink::open` failure → `render=None`, `mic_available=false`; capture failure logged, capture=None but **follow route still gets a `CaptureRoute`** (`follow || capture.is_some()`, `mod.rs:521-552`). `select` requires pinned device `Active`, Render, not VB-CABLE; follow = default Render device (`capture.rs:34-54`). Pinned drain error stops stream & sets `fault=true` (no reopen; `Reopen` ignored when pinned); follow drain error drops capture/resolved and queues `DeviceWork::Reopen`, which opens on device thread and returns `Ready::Moved` (`mod.rs:402-408,446-467,653-665`; `capture.rs:66-109`). `Active` with `capture=None, follow=true` replies **true** despite no capture (`mod.rs:610-616`). |
| Live stream death / callbacks | Mic stream `state_changed`: non-streaming resets flag, `Error`/`Unconnected` quits mainloop (full serve restart); format change validates/wakes, bad format quits; process callback fills ring, pushes Demand, wakes (`mod.rs:295-377`). Capture has **no `state_changed` listener**; only `param_changed` invalid format sets fault and pinned-sink removal fault; stream disconnect/unconnected not observed elsewhere (`capture.rs:101-114,346-403`). Core listener requires restart except `PW_ID_CORE` ENOENT (`mod.rs:153-165,415-417`). | Mic: no state callback; `pump` polls `microphone.alive()` (stream state `is_good`) each loop; false returns Err → full serve teardown/restart; write callback uses `Weak<RefCell<Stream>>` (`mod.rs:282-329,534-541`). Capture read callback pushes stereo frames (silent when muted), gap on overflow; state callback on `Failed|Terminated` sets `fault=true` + wake; no reopen, media pump reports CaptureFaulted (`capture.rs:121-194`). Context loss detected via `healthy()` each loop (`mod.rs:534-538`). | Render write error → `render=None`, `mic_available=false`, UI false, consumer cleared; recovery only when device thread sees `!mic_available` + `MicSink::open` on `DeviceWork::Changed`, sends `Ready::Render` (`mod.rs:636-675,456-461`). Capture drain error: follow reopens; pinned sets `fault=true` + wake (`:653-665`). Device notification callbacks: default Render+Console → `Reopen`; state/added/removed/property → `Changed`; registration failure falls back to 3 s poll (`:378-421`). No `IAudioSessionEvents` implementation; `WaitForMultipleObjects` return ignored (`:688-690`). |
| Default follow / transient errors | Graph registry updates sinks/default metadata; follow resolved changes via watch (`capture.rs:57-78,80-114,197-234`); missing/invalid default filters to None; `node.linger=true` waits for sink (`capture.rs:330-334`). Command `Active` replies bool; `Route` failure logs/preserves old and replies None; ENOENT core error ignored, other core errors quit (`mod.rs:205-233,415-417`). No RPC. | Context subscribe marks `changed=true` on any event; pump calls `capture.follow(server.default_sink()?)`; **any transient `default_sink` RPC failure/timeout returns Err and tears down pump/network**, then outer backoff/restart (`mod.rs:504-552`; `settle` errors `:93-115`). Outputs watch only Sink New/Removed; inventory introspects live sinks (`capture.rs:22-53`). `Route` open failure preserves old; `healthy()` check after each command (`mod.rs:554-590`). | Default callback only `Direction::Render && Role::Console` → `Reopen`; `Changed` compares selected device id vs tracked capture and reopens follow on mismatch (`mod.rs:380-384,448-467`). `outputs()` filters VB-CABLE and returns render endpoints; only pushes watch when vector differs (`capture.rs:19-33`; `mod.rs:448-455`). Device thread `Inventory` error replies Err(String), route failure logs/replies None preserving old (`:423-445`). No RPC timeouts; stopping device thread stops audio loop. |
| Shutdown / teardown | Signals set stopped + quit mainloop (`mod.rs:30-44`); after `mainloop.run`: drop Mic (disconnect), report, `network.finish()` (stop + join engine); remaining capture/listeners/graph/context drop on return (`:147-150`). Outer `run` returns `served` if stopped else backoff/recreate (`:48-66`). Engine `fatal_tx` invokes failure closure → stopped/quit → Linux returns Err to main. | SIGTERM/INT handler sets `STOPPED`, writes eventfd; stop IO event drains (`mod.rs:342-425`). `pump` exits; `network.finish` → `capture.close` → `microphone.close` (disconnect + reverse unload) → `server.finish` (wait pending unload ≤2 s) → report; returns `finished?` then pump result (`:483-499`). If stopped return `served` (Err propagates to main on fatal `stop(0)`), else backoff/reconnect (`:377-404`). | Handler sets `STOP`, `SetEvent` under mutex (`:34-53`); loop exits on STOP or device thread finished; clear stop handle under mutex; `network.finish` logged only; return Err if device thread died without STOP, else Ok (`:694-703`). `STOP` true makes outer `run` return `served` (**Ok** on fatal stop) unlike Linux error exit (`:492-510`). No join for device thread; drops render/capture/signal/tray handle. |

### 3.3 Exact backend entry points/signatures

```rust
// PipeWire (crates/desktop/src/audio/pipewire/)
pub fn run(claim: &crate::server::Claim, tone: bool, route: Option<&Route>, trusted: Option<bool>) -> Result<()>; // mod.rs:22-27
fn serve(claim: &Claim, mainloop: &pw::main_loop::MainLoopRc, stopped: &Rc<Cell<bool>>,
         tone: bool, route: Option<&Route>, trusted: Option<bool>) -> Result<()>; // mod.rs:70-77
pub fn open(core: &CoreRc, graph: &Graph, route: &Route, wake: Wake) -> Result<(Capture, CaptureRoute)>; // capture.rs:278-283
impl Drop for Capture { fn drop(&mut self); } // capture.rs:272-276 (disconnect)
fn Microphone::open(core: &'c CoreRc, mainloop: &MainLoopRc, control: &Arc<Control>,
                    consumer: PcmConsumer, demand: rtrb::Producer<Demand>, wake: Wake,
                    on_streaming: impl Fn(bool) + 'static) -> Result<Self>; // mod.rs:251-259
impl Drop for Microphone<'_> { fn drop(&mut self); } // mod.rs:244-248 (disconnect)

// PulseAudio (crates/desktop/src/audio/pulse/)
pub fn run(claim: &Claim, route: Option<&Route>, trusted: Option<bool>) -> Result<()>; // mod.rs:360-364
fn serve_connected(claim: &Claim, server: &mut Server, route: Route, saved: &LoadedSettings,
                   trusted: Option<bool>) -> Result<()>; // mod.rs:429-435
fn pump(server: &mut Server, microphone: &Microphone, capture: &mut Option<Capture>,
        commands: &mpsc::Receiver<CaptureCommand>, changed: &Cell<bool>, wake: &Wake) -> Result<()>; // mod.rs:526-533
pub fn Capture::open(server: &mut Server, route: &Route, wake: Wake) -> Result<(Self, CaptureRoute)>; // capture.rs:67
pub fn Capture::close(self); // capture.rs:229-234
fn Microphone::open(server: &mut Server, consumer: PcmConsumer, control: Arc<Control>,
                    demand: rtrb::Producer<Demand>, wake: Wake) -> Result<Self>; // mod.rs:215-221
fn Microphone::close(self, server: &mut Server); // mod.rs:331-339

// WASAPI (crates/desktop/src/audio/wasapi/)
pub fn run(claim: &Claim, tone: bool, route: Option<Route>, trusted: Option<bool>) -> Result<()>; // mod.rs:479-484
fn serve(claim: &Claim, route: Option<Route>, trusted: Option<bool>) -> Result<()>; // mod.rs:513
fn serve_devices(work: Receiver<DeviceWork>, notify: Sender<DeviceWork>, ready: Handoff,
                 mic_available: Arc<AtomicBool>, outputs: watch::Sender<()>, route: Route,
                 capture: Option<String>); // mod.rs:363-371
fn MicSink::open() -> Result<Self>; // mod.rs:204; struct MicSink(Render) :201
fn Render::open() -> Result<Self>; // mod.rs:262; impl Drop stop_stream :293-297
pub fn Capture::open(route: &Route) -> Result<Self>; // capture.rs:66
pub fn Capture::set_active(&mut self, active: bool) -> Result<()>; // capture.rs:98
pub fn Capture::drain(&mut self, output: &mut rtrb::Producer<Captured>) -> Result<()>; // capture.rs:110
impl Drop for Capture { fn drop(&mut self); } // capture.rs:168-172 (stop_stream)
```

Backend deltas worth checking in any unified supervisor:

- Startup probe: Pulse `serves_audio()` opens a real Pulse connection (2 s timeout) and selects Pulse only when server name lacks `"pipewire"`; `tone` forces PipeWire; Windows has no PipeWire probe. Backend `CommandSender` is an enum on Linux but a type alias to `wasapi::CommandSender` on Windows; `send` error type differs (`Result<(), CaptureCommand>` vs `mpsc::SendError<DeviceWork>`; `audio/mod.rs:13-32`; `wasapi/mod.rs:327-338`).
- All three backends swallow initial capture-open errors and continue without a capture; only WASAPI reflects virtual-mic/render presence in `mic_available` (`wasapi/mod.rs:521-552`; PipeWire/Pulse are always true).
- `Active(true)` semantics differ: PipeWire/Pulse reply false when capture is None; WASAPI replies `ok = follow` so a follow route with no capture reports success (`wasapi/mod.rs:610-616`).
- Route-open failure handling is consistent in keeping the old backend capture, but server timeout/install handling can still diverge from backend state; none of the backends automatically reopens an initial capture failure when a sink appears later.
- Shutdown semantics differ on fatal engine stop: PipeWire/Pulse propagate Err to `main`; WASAPI returns Ok when `STOP` is set (`pipewire/mod.rs:48-66`; `pulse/mod.rs:377-404`; `wasapi/mod.rs:492-510,694-703`).
- `Backoff` is identical 188–8000 ms jittered delay, reset after a serve lasting ≥30 s, with wall-clock fallback if entropy fails (`backoff.rs:7-44`); WASAPI uses `std::thread::sleep` (not interruptible by stop event), Pulse uses `poll` on eventfd, PipeWire uses mainloop timer.

OS/API constraints visible in code: PipeWire pinned `=0.10.1` v1_0_0 (`Cargo.toml:17`), single-thread `Rc` mainloop/callback model, registry sync via manual `iterate` (no nested `run/quit`; `capture.rs:241-265`), streams use `RT_PROCESS|MAP_BUFFERS`, capture starts `INACTIVE` and is activated via `Active(true)` (`capture.rs:291-300`); capture property semantics rely on WirePlumber (`stream.capture.sink`, `target.object`, `node.linger`, `dont-reconnect/fallback`). Pulse uses `libpulse-binding =2.30.1`, standard mainloop whose callbacks must not nest, 2 s request settle deadlines, thread-confined `Rc<RefCell<Stream>>`, module-null-sink + module-remap-source cleanup via async unload counter. WASAPI uses `wasapi =0.27.0`, shared event-driven 48 kHz float stereo with 200 ms buffer, COM MTA on both audio and device threads, `unsafe impl<T> Send for Opened<T>` to move COM wrappers between those two MTA threads (`mod.rs:299-304`), device event callbacks, MMCSS `"Pro Audio"` registration (`platform.rs:61-80`), and VB-CABLE identification via `SWD\MMDEVAPI\{endpoint-id}` → parent devnode service `VBAudioVACMME` using SetupAPI CM APIs (`wasapi/mod.rs:107-182`). No `IAudioSessionEvents`; no `omamic-vad` driver.

## 4. MediaPump & Live Voice-Chain Reconfiguration

### 4.1 Verbatim task/pump/worker types (fields/variants compacted)

```rust
// crates/desktop/src/media_pump.rs:60-132,235-266
pub enum PumpFault { WakeListener, MicReceiver, PlaybackEncoder }
pub struct SessionAudioRig {
    pub mic: PcmProducer, pub demand: rtrb::Consumer<Demand>, pub wake: Wake,
    pub reset: Arc<AtomicBool>, pub capture: Option<CaptureRoute>,
}
pub enum MediaPumpCmd {
    StartMic { epoch: Epoch }, StopMic, StartPlayback { epoch: Epoch }, StopPlayback,
    InstallVoiceWorker { op: OpId, worker: Option<Box<Worker>> },
    RetireVoiceWorker { op: OpId }, SetCaptureRoute(Option<CaptureRoute>),
    Shutdown { ack: oneshot::Sender<SessionAudioRig> },
}
pub struct MediaPumpArgs {
    pub conn: quinn::Connection, pub rig: SessionAudioRig,
    pub rig_return: mpsc::UnboundedSender<SessionAudioRig>,
    pub ui: Arc<UiState>, pub events: mpsc::UnboundedSender<CoordinatorInput>,
}
pub struct MediaPumpHandle { tx: mpsc::UnboundedSender<MediaPumpCmd>, task: Option<JoinHandle<()>> }
struct Pump {
    conn: quinn::Connection, mic: Option<PcmProducer>, demand: Option<rtrb::Consumer<Demand>>,
    wake: Option<Wake>, wake_listener: Option<WakeListener>, reset: Arc<AtomicBool>,
    rig_return: Option<mpsc::UnboundedSender<SessionAudioRig>>, ui: Arc<UiState>,
    events: mpsc::UnboundedSender<CoordinatorInput>, receiver: Option<Receiver>,
    voice: Option<Worker>, voice_op: Option<OpId>, encoder: Option<Encoder>,
    capture: Option<CaptureRoute>, sender: MediaSender, packet: [u8; MAX_DATAGRAM],
    mic_block: MicBlock, captured: [f32; FRAME * 2], captured_frames: usize, last_muted: bool,
    origin: Instant, last_demand_at: Option<Instant>, last_render_log: Option<Instant>, armed: bool,
}

// crates/desktop/src/audio/voice/worker.rs:253-264,444-464,500-602,639-688
pub(super) struct Effects {
    high_pass: Biquad, eq: [Biquad; 3], level: Level, expander: Expander,
    vad_state: Box<DenoiseState<'static>>, settings: VoiceSettings,
    eq_target: [Biquad; 3], settling: usize,
}
struct Job { settings: VoiceSettings, generation: u64, seq: u64, at: Instant, samples: [f32; FRAME] }
#[derive(Clone)]
struct Reply { generation: u64, seq: u64, result: Result<([f32; FRAME], Level)> }
struct Voice { pipeline: Pipeline, generation: u64, warmed_at: Option<Instant> }
const VOICE_RING: usize = 8;
struct Background {
    input: rtrb::Producer<Job>, output: rtrb::Consumer<Reply>,
    thread: Option<thread::JoinHandle<()>>, job_wake: Wake, reply_wake: Wake,
    desired_generation: Arc<AtomicU64>, stop: Arc<AtomicBool>,
}
enum Engine { Inline(Box<InlinePipeline>), Background(Background) }
pub struct Worker {
    settings: VoiceSettings, history: VecDeque<[f32; FRAME]>, engine: Engine,
    generation: u64, applied_generation: u64, last_reply_generation: u64, next_seq: u64,
    disabled: bool, retry_at: Instant, retry_attempt: u32,
    restarting: Option<tokio::task::JoinHandle<Result<Worker>>>,
    level: Option<Level>, last_output: Option<f32>, transition: bool,
    warmed_at: Option<Instant>, wake_listener: Option<WakeListener>,
}
pub(super) struct Pipeline { effects: Effects, noise: suppression::Processor }
struct InlinePipeline { effects: Effects, noise: suppression::InlineProcessor }
impl Worker {
    pub fn try_new(settings: VoiceSettings) -> Result<Self>; // :605-607 -> warm(empty, None)
    pub fn runtime(&self) -> omamic_core::protocol::VoiceRuntime; // :608-619
    pub fn transition_from(&mut self, previous: &Self); // :620-623
    pub fn level(&self) -> Option<(f32, f32)>; // :636
    pub fn warm(settings: VoiceSettings, history: VecDeque<[f32; FRAME]>,
                previous_level: Option<(f32, f32)>) -> Result<Self>; // :639-643
    pub fn is_background(&self) -> bool; // :814
    pub fn reset(&mut self) -> Result<()>; // :817-836
    pub async fn process(&mut self, samples: &mut [f32; FRAME]) -> Result<()>; // :837-896
}
fn Effects::configure(&mut self, settings: VoiceSettings); // :273-280
fn Effects::reset(&mut self, settings: VoiceSettings); // :281-290
fn Pipeline::configure(&mut self, settings: VoiceSettings); // :394-397 -> effects.configure + noise.set_level
```

Voice settings mirror (`core` protocol has `DpdfNet`; `state` v3 excludes/parks it): `Suppression {None, Rnnoise, DeepFilterNet}` advertised; `Algorithm` table `suppression.rs:53-78`: None inline delay 480, Rnnoise inline delay 960, DeepFilterNet background delay 1920 + model `DeepFilterNet3_onnx.tar.gz`; DpdfNet parked (`algorithm` returns None, `is_background` true). Models located via `OMAMIC_DATA_DIR`, exe-relative `../share/omamic`, exe dir, XDG/home `omamic` (`suppression.rs:20-37`).

Pump handle API / fault routing:

```rust
impl MediaPumpHandle {
    pub fn spawn(args: MediaPumpArgs) -> Self; // :115
    pub fn start_mic(&self, epoch: Epoch) -> bool; // :138
    pub fn stop_mic(&self) -> bool; // :142
    pub fn start_playback(&self, epoch: Epoch) -> bool; // :146
    pub fn stop_playback(&self) -> bool; // :150
    pub fn install_voice_worker(&self, op: OpId, worker: Option<Box<Worker>>) -> bool; // :154
    pub fn retire_voice_worker(&self, op: OpId) -> bool; // :171
    pub fn set_capture_route(&self, route: Option<CaptureRoute>) -> bool; // :175
    pub fn abort(&mut self); // :184
    pub fn abort_handle(&self) -> Option<tokio::task::AbortHandle>; // :192
    pub async fn shutdown(mut self) -> Option<SessionAudioRig>; // :196-207
}
```

| Pump fault source | Detection | Coordinator/core response |
|---|---|---|
| `WakeListener` | Initial `WakeListener::try_new` failure logs only and stores `None` (no fault, branch pends forever); later `wait` error sends `PumpFault::WakeListener` then breaks loop (`media_pump.rs:118-126,385-395`) | Initial failure deadlocks wake-driven pump silently; run error maps to `CaptureFaulted` (stops playback only) while core mic stays Running; `Pump::drop` returns rig via `rig_return` (`media_pump.rs:268-284`; `coordinator.rs:692-697`) |
| `MicReceiver` | `Receiver::try_new` failure in `StartMic` (`media_pump.rs:421-432`) | Coordinator logs warning only, sends no `DesktopEvent`; core mic remains Running (`coordinator.rs:698-702`) |
| `PlaybackEncoder` | `Encoder::try_new` failure in `StartPlayback` (`media_pump.rs:449-467`) | Mapped to `CaptureFaulted`; core stops playback (if it was Running) and pushes routes/status (`coordinator.rs:693-696`; `desktop.rs:1409-1437`) |
| Capture route fault | `capture.fault` swapped in `send_capture` or `capture.resolved.changed()` error (`media_pump.rs:396-402,677-685`) | `Pump.capture=None`, partial Opus frame cleared, sends `CaptureFaulted`; core stops playback only, never re-establishes route (`media_pump.rs:505-510`) |
| Worker process/failure | Build error → fallback None; process error → dry bypass + internal `disabled`/retry (`worker.rs:837-896,1042-1045`); pump `voice.process` error drops block (`media_pump.rs:632-638`) | Fallback still reports ready; runtime Bypassed/Recovering never reaches core/UI after build; pump drops mic block without event |

### 4.2 Data paths and thread boundaries

1. **Phone mic → virtual mic**: QUIC datagram read only in pump task when receiver exists (`media_pump.rs:374-384`); dropped if no recent demand (>150 ms, `:519-524`); `Receiver::push(packet, elapsed)` parses 20-byte header + optional redundant previous frame tail and inserts into 32-slot adaptive jitter buffer; `Receiver` owns Opus CELT LowDelay 48k decoder (DNN PLC complexity 5) and rubato sinc ASRC; no in-band FEC — loss recovery is previous-frame tail + libopus PLC (`core/src/media/codec.rs:20-40,75-87,182-225`; `receiver.rs:210-238,374-392,450-620,890-1063`). Backend virtual-mic callback renders mono f32 ring: clears ring if `reset`, fills silence when `format_ready` false/underrun, builds `Demand` with `frames/at/reset` and signals `Wake` (`audio/mic.rs:28-56`; PipeWire `pipewire/mod.rs:343-374`; Pulse `pulse/mod.rs:287-306`; WASAPI duplicates mono to stereo in `write_period` and sets reset on demand-ring full, `wasapi/mod.rs:212-253`).
2. Pump wake loop → `audio_ready` → `fill_demand`: stale (>40 ms) or reset demand clears receiver/block/resets voice; then `fill_mic` sets render quantum, renders 120-sample chunks from `Receiver` into 480-sample `MicBlock`, on receiver generation change resets voice/block/ring and discards pre-reset block, awaits `voice.process` for full 480-frame block, zeroes on UI mute via `push_mic_samples`, writes available frames to `PcmProducer`, signals `Wake` (`media_pump.rs:540-675`; `pcm.rs:14-67`). Inline path (`None`/`Rnnoise`) runs synchronously on pump Tokio task; background DFN crosses 8-slot `Job`/`Reply` rings to `omamic-voice` thread and awaits reply (`worker.rs:929-1018`). DSP order: validate PCM → bypass only if all effects disabled/settling 0/gain 0 → optional 80 Hz high-pass → denoiser (`None` bypass / RNNoise ×32768 / DFN Tract) → 3-band EQ (200 Hz low shelf, 1.2 kHz peak, 5 kHz high shelf; per-sample coefficient ramp while settling) → VAD (RNNoise result or separate RNNoise VAD on pre-denoise input if expander enabled) → expander (one-frame lookahead, 12-frame hold, −18 dB floor; disabled resets to default each frame) → level (auto gain 0..18 dB, compressor −10 dB 2.5:1 soft knee, −1 dBFS limiter) → clamp (`worker.rs:60-175,265-365`).
3. **Desktop capture → phone**: backend capture callback pushes stereo f32 `Captured` frames into 2048-slot ring with shared `gap` flag on overflow, signals `Wake` (PipeWire `capture.rs:369-400`; Pulse `capture.rs:133-160`; WASAPI `capture.rs:110-166`). Pump `send_capture` checks `capture.fault`, drains ring (`gap` resets partial Opus frame; stale first frame >40 ms drains ring), packs 480 stereo frames, checks path datagram limit with `Encoder::fits`, encodes CELT LowDelay stereo (192 kbps max / 96 min, VBR constrained, complexity 7, DTX off, redundant previous tail), `MediaSender` (8 preallocated 1100-byte buffers) sends QUIC datagrams and feeds congestion adaptation (drop >1 s lowers 4/5; sent >10 s raises 5/4) (`media_pump.rs:677-744`; `core/src/media/codec.rs:89-179`; `transport.rs:630-721`). Capture `resolved` watch error while encoder exists triggers `capture_faulted` (`media_pump.rs:396-402`).
4. Blocking/allocation facts: RT callbacks use lock-free rings/atomics/`Wake::signal` (no mutex/alloc except `Arc::clone` per captured frame; on Windows `Notify`); pump task uses `UiState` mutex per mic fill and awaits `Receiver/Encoder` setup on `spawn_blocking`; background voice `process` awaits at most 60 ms (first job after generation change) or 20 ms; single pump task therefore cannot process other commands/datagrams during those awaits; all worker drops are offloaded to `spawn_blocking` because `Worker::drop` joins its OS thread (`worker.rs:1053-1063`; `media_pump.rs:29-38`; `server.rs:291-293`).

### 4.3 Lifecycle: `InstallVoiceWorker`, build/warm/swap, `(generation, seq)`, wakes, EQ ramp

- `prepare_voice_worker` and `spawn_voice_worker` both call `spawn_worker_build`: async task + `spawn_blocking(Worker::try_new(core_voice(voice)))`; on build error retries with `Suppression::None`; success installs (if `install`) or stores under `op` in `pending_workers`; sends `VoiceRuntimeChanged` then `MicWorkerReady{op}`; both failures send `VoiceRuntimeChanged(Bypassed)` then `MicWorkerFailed{op}` (`server.rs:531-583,587-597,641-648`). `InstallVoiceWorker` in pump: if current `voice_op` is Some and incoming `op < current`, retire incoming off-thread; else retire current off-thread, store new worker/op; no block/reset/crossfade (`media_pump.rs:474-486`). Swap path: state commits then `SwapVoiceWorker`; runtime removes pending and sends install; if pump missing it warns and leaves pending worker (`server.rs:667-686`).
- `Worker::try_new` calls `warm(settings, empty history, None)` (not `transition_from`). `warm` chooses background if DFN, replays history if any, restores optional previous level, generation/seq counters 0; background spawns `omamic-voice` thread, builds thread-local pipeline + current-thread Tokio runtime for `WakeListener`, handshakes via sync channel(1) blocking caller until ready (`worker.rs:500-548,605-805`). `reset()` clears history/level/last_output/transition/warmed_at, aborts/backoffs restart task, bumps `generation` (checked_add), publishes desired generation to background, drains replies; pipeline reset happens lazily on next job/frame (`:817-836,897-928,525-548`). `transition_from` copies previous last sample and sets a 5 ms (240-sample) linear crossfade in `finish`; **only called by the internal dead-worker recovery swap**, not by ApplyVoice or mic start (`:620-635,852-855`). `Worker::warm` with history/level is likewise only used in recovery rebuild (`:865-874`).
- `(generation, seq)` correlation: every background frame increments `next_seq` (`wrapping_add`), pushes `Job{settings,generation,seq,at,samples}` to ring 8 (push failure → bypass/disable), signals `job_wake`. Worker thread skips jobs whose generation differs from `desired_generation`; processes others using `Voice::answer` (which resets pipeline on generation change or stale warm history >20 ms) and pushes `Reply{generation,seq,result}` cloned; signals **separate** `reply_wake` (never shared with job wake). Caller accepts only exact `(generation, expected_seq)`; discards stale generation/older seq; awaits reply with 20 ms (or 60 ms if generation != last reply generation) deadline; on timeout does final pop check and returns error; error path restores dry samples, marks `disabled`, sets transition=true, exponential retry backoff 2..16 s (attempt capped 4), and either resumes same background worker with new generation (`advance_generation`) or spawns `Worker::warm(settings, history, level)` recovery (`worker.rs:818-896,929-1045`). `runtime()` derives Off/Active/Bypassed/Recovering from enabled/disabled/restarting, but no runtime event is sent after build.
- `WakeListener` failure at spawn is only logged; pump stores `None`, and `optional(None)` in the select branch awaits forever, so wake-driven mic/capture work never runs with no fault event (`media_pump.rs:118-126,385-395`; `core/src/lib.rs:10-14`). Runtime wait error sends `PumpFault::WakeListener`, breaks pump loop, Drop returns rig via `rig_return`; coordinator maps to `CaptureFaulted` (playback-only stop) (`media_pump.rs:392,268-284`; `coordinator.rs:692-697`).
- `Effects::configure`: if `eq_db` differs from stored, sets `eq_target = equalizer(new)` and `settling = 2400` (50 ms at 48 kHz); every sample while settling>0 interpolates each biquad `b/a` toward target with `(goal-value)/settling`, decrements settling, preserves filter `.z` delay state; sets `level.automatic = settings.voice_chain.auto_leveling`; saves settings. When settling==0 and eq_db all zero, clears eq `.z` each frame (`worker.rs:273-280,315-341`). `Pipeline::configure` also calls `noise.set_level(level)` (live DFN/DpdfNet attenuation limit); `Effects::reset`/`Pipeline::reset` hard-reset high-pass, EQ target=current, level, expander, VAD, and denoiser state (`worker.rs:281-301,390-397`; `suppression.rs:173-205`). Production `Worker.settings` is immutable after construction and `configure` is called every frame with that same stored value, so **the 50 ms EQ ramp branch is never triggered by live ApplyVoice**; it is exercised only by direct pipeline tests (`worker.rs:1133-1205`).

### 4.4 User-mutable voice settings: in-place vs rebuild

| Setting | In-place safe in existing Effects/Worker? | Why current live edits click/reset/drop audio |
|---|---|---|
| `eq_db: [GainDb;3]` | **Yes, designed in place**: `Effects::configure` ramps b/a over 50 ms (2400 samples), keeps `.z`; unit tests assert history preserved + rapid extreme changes click-free (`worker.rs:273-280,326-339,1133-1205`). | ApplyVoice always builds a new Worker (`server.rs:531-583`): `Effects::try_new` sets `eq=equalizer(new)`, `eq_target=new`, `settling=0`; old delay state zero, no `transition_from`/crossfade, abrupt coefficient jump at swap → click. |
| `voice_chain.auto_leveling` | **Yes in place**: `configure` sets `level.automatic`; `Level::process` retains gain/compressor/limiter and decays gain ≤0.3 dB/block when off (`worker.rs:60-102,278,1161-1172`). | New Worker resets `Level::new` (gain 0, power/compressor/limiter reset) because ApplyVoice uses `try_new` with no `previous_level`; audible level jump. |
| `level` (`SuppressionLevel`) | **In place for DFN/DpdfNet**: `Processor::set_level` updates attenuation limit without model reset (`suppression.rs:173-186`); None/Rnnoise ignore it. | New Worker reloads/resets pipeline + model state; parameter applies as hard spectral mask from first frame. |
| `suppression` (None/Rnnoise/DFN) | **No**: chooses Engine/Latency and owns denoiser; requires new Processor/Pipeline/Worker (background OS thread + Tract model for DFN). `InlineProcessor` rejects DFN; `Algorithm.delay_samples` changes by 480–1920 samples. | Full rebuild; DFN reloads/clones model, new `omamic-voice` thread, empty history, no crossfade, inline↔background latency step → click/dropout; fallback silently drops to None suppression on build failure. |
| `voice_chain.high_pass` | **Mostly in place**: read each frame, fixed 80 Hz filter; no ramp, but disabling freezes `.z` and re-enabling resumes stale state unless all-off early bypass cleared it (`worker.rs:311-319`). | Rebuild creates fresh zero-state filter + no crossfade; potential pop on re-enable if bypass did not clear `.z`. |
| `voice_chain.voice_gate_expander` | **No clean seamless toggle**: read each frame; disabled path resets `Expander` every frame to defaults (`ready=false`, lookahead buffer zero, gain −18 dB floor); enabling zeroes first frame (10 ms, `ready=false`) then ramps from floor; also toggles extra RNNoise VAD pass per frame when suppression != Rnnoise (`worker.rs:125-175,342-357`). | Rebuild adds fresh expander and no crossfade; enable transition produces silent 480-sample frame/dropout and lookahead delay change; disabling/re-enabling loses gate state. |
| UI mute | Pump-side live, no Worker rebuild; entering mute sets shared `reset=true` which flushes ring (intentional audio drop); `push_mic_samples` zeroes samples/level (`media_pump.rs:42-51,642-647`). | Unmute resumes without crossfade; pre-mute ring flush is deliberate. |
| `Route::Mirror { name }` | Not a voice setting; rebuilds capture stream/`CaptureRoute`; `apply_route` rejects playback Running/Reopening (`RouteConflict`) and settings op (`Busy`); `SetCaptureRoute` resets captured_frames (`media_pump.rs:495-498`). | Backend switches capture before replying; failure rollback does not reopen previous backend route (see §6). |

## 5. Windows Readiness, Win32 UI Threading & Cross-Target Status

### 5.1 Win32 window/tray threading and lifetime

- `omamicw.exe` is `windows_subsystem = "windows"`; spawns sibling `omamic.exe` with `CREATE_NO_WINDOW`, 250 ms early-exit check, stderr to `%LOCALAPPDATA%\omamic\omamic.log` with 1 MiB rotation (`bin/omamicw.rs:1-54`). `main.rs:41-46` exits on COM `-ToastActivated`. Windows main thread runs `wasapi::serve` audio loop; `omamic-engine` runs Tokio/coordinator; `omamic-devices` runs COM enumeration; `omamic-tray` hosts both hidden tray HWND and pairing HWND (`wasapi/mod.rs:513-603`; `tray.rs:119-221`).
- Tray `run_loop`: registers class `"omamicTrayWindow"`/Proc, `RegisterWindowMessageW("TaskbarCreated")`, creates top-level hidden HWND (style 0, parent null), stores `TRAY_HWND` atomic, adds icon (`Shell_NotifyIconW`), optionally calls `pairing_window::show_or_focus`, then `GetMessageW`/Translate/Dispatch loop until ≤0 (`tray.rs:128-221`). `TrayState` boxed raw via `lpCreateParams` → `GWLP_USERDATA` in `WM_CREATE`, freed in `WM_DESTROY` + `PostQuitMessage` (`:368-530`). Messages: custom `WM_TRAY_ICON = WM_APP+1`, `WM_TRAY_REFRESH = +2`, `WM_TRAY_QUIT = +3`; menu IDs 1001-1005; `TaskbarCreated` re-adds icon; `WM_POWERBROADCAST` maps suspend/resume to `ui.send_power_event`; `CMD_QUIT` calls `on_quit` (`stop`) then `DestroyWindow(tray)` (`:22-35,423-508`). `TrayHandle::drop` sets `TRAY_QUIT_REQUESTED`, posts `WM_CANCELMODE` + `WM_TRAY_QUIT`, joins tray thread with no timeout (`:74-89`); startup race checked after window creation (`:183-203`).
- Pairing window `show_or_focus`: if `ACTIVE_HWND != 0`, clears just-paired, clears URI, requests QR, `ShowWindow`/`SetForegroundWindow`; else registers class `"omamicPairingWindow"`, computes 480×360 client rect centered on primary work area, allocates `Box<WindowState>` **calling `readiness()` synchronously**, creates window (style `WS_OVERLAPPED|WS_CAPTION|WS_SYSMENU|WS_MINIMIZEBOX`, `WS_EX_APPWINDOW`), stores `ACTIVE_HWND`, dark titlebar attr, `ShowWindow` (`pairing_window.rs:66-180`). `WM_CREATE` stores `lpCreateParams` in `GWLP_USERDATA` and starts/refreshes live timer; `WM_DESTROY` clears `ACTIVE_HWND`, KillTimer, `Box::from_raw(WindowState)` (drops four GDI fonts), `ui.deactivate_qr_pairing()`, clears `GWLP_USERDATA` (`:281-299,379-407`). `WM_CLOSE`/Done call `DestroyWindow`; `WM_PAIRING_REFRESH = WM_APP+10` or any `WM_TIMER` calls `refresh_readiness` (3 s throttle) + `follow_live_meter` + invalidate; `WM_TIMER` ID 1 is 50 ms only while `just_paired_phone().is_some()` (`:26-29,220-241,301-378`). `notify_if_open` loads `ACTIVE_HWND` and `PostMessageW(WM_PAIRING_REFRESH)`; `close_if_open` loads and calls `DestroyWindow` assuming caller is tray thread (`:47-64`).
- Tray thread is the only caller of `show_or_focus`/`close_if_open` today, but both are `pub` without thread checks; `notify_if_open`/refresh callback are called from coordinator/audio/update threads. Refresh callback installed by `tray::start` posts `WM_TRAY_REFRESH` to `TRAY_HWND` and `WM_PAIRING_REFRESH` to `ACTIVE_HWND` (`tray.rs:97-105`); callbacks run on every `UiState::notify_ui` mutator thread (`ui_state.rs:86-93`). `UiState` setters `set_mic_level` and `set_paired_empty` do not notify; live mic meter relies on timer.
- **Unreachable UI path**: `UiState::set_just_paired_phone(Some(_))` has **no caller anywhere**; only `None` calls at `pairing_window.rs:71,82` and a test at `ui_state.rs:369`. Therefore `just_paired_phone()` is always None; `follow_live_meter` always kills/keeps timer off; proof-of-life paint (`:557-640`), live click branches (`:337-349`), and `set_default_omamic_mic()` (`:759-918`) are dead at runtime; readiness refresh has no timer in QR mode and only occurs on `WM_PAIRING_REFRESH` from a `UiState` notification, so external mic/network changes can remain stale indefinitely.

Synchronous work on `omamic-tray` UI thread (`pairing_window.rs` unless noted):

| Site | Work |
|---|---|
| `:136` (`show_or_focus`) | `readiness()` before window creation: COM MTA init/deinit + WASAPI Render enumeration + SetupAPI device-tree property reads for VB-CABLE; COM MTA init/deinit + `NetworkListManager` connected-network enumeration. Delays window appearance/message pump. |
| `:220-224` (from `:301-318`) | Same `readiness()` inside `WM_TIMER`/`WM_PAIRING_REFRESH` when cache ≥3 s; blocks message loop for COM/PnP/NLM duration. |
| `:339` (dead code) + `:759-918` | `set_default_omamic_mic`: COM STA `CoInitializeEx`, active capture endpoint enumeration, property-store friendly name, `PropVariantToStringAlloc`, `GetId`, `CoTaskMemFree`, `CoCreateInstance(CLSID 870af99c-171d-4f9e-af0d-e63df40c2bc9)`, undocumented hand-declared `IPolicyConfig` vtable, three `set_default_endpoint` role calls; failures collapse to false. |
| `:335,342,410-423`; `tray.rs:334-365` | `ShellExecuteW` for settings URIs, Doctor console (`cmd.exe /c ""exe" doctor & pause"`, string-quoted via Display), releases page; return ignored. |
| `:236,239,657-695` | `SetTimer`/`KillTimer`; `QrCode::new` + width² `FillRect` inside every `WM_PAINT`. |
| `tray.rs:260-332` | Modal `TrackPopupMenu` + menu creation/destruction on tray thread; blocks tray loop until dismissed. |
| Off-UI, blocking risk | `tray.rs:76-87` `TrayHandle::drop` joins UI thread with no timeout (can hang if popup/shell call stuck); `tray.rs:107-116` update thread uses WinHTTP 5 s phase timeouts (`update_check.rs:143-160`). |

### 5.2 `doctor/windows.rs` readiness call graph and detection

```rust
// crates/desktop/src/doctor/windows.rs:21-27,29; crates/desktop/src/doctor/common.rs:3-16
#[derive(Debug, Clone)]
pub struct Readiness { pub mic_ready: bool, pub mic_label: String,
                       pub network_ready: bool, pub network_label: String }
pub fn readiness() -> Readiness;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check { pub label: &'static str, pub verdict: Verdict,
                   pub detail: String, pub fix: Option<String> }
pub enum Verdict { Pass, Warn, Fail }
```

- `readiness()` calls `virtual_mic()` then `network_profile()`; `mic_ready = matches!(verdict, Pass)`, labels `"VB-CABLE ready"` / `"Install VB-CABLE"`; `network_ready = matches!(net.verdict, Pass)`, labels `"Network ready"` / `"Public Wi-Fi"` (`doctor/windows.rs:29-50`). `network_profile()` returns `Warn` both for public network and for `Err`, so any network inspection error is displayed as `"Public Wi-Fi"` (`:38-43,265-280`).
- `virtual_mic()` → `audio::wasapi::vbcable_present()` (`doctor/windows.rs:220-234`; `wasapi/mod.rs:185-199`): `wasapi::initialize_mta()` (COINIT_MULTITHREADED; wasapi 0.27 implementation), `DeviceEnumerator::new`, `get_device_collection(Direction::Render)` (active render endpoints), iterate `get_device_at_index`, `is_cable` → `device.get_id()` → `is_cable_id`; all closure errors `.unwrap_or(false)`; `wasapi::deinitialize()` if init succeeded (`:186-197`). `is_cable_id` builds `"SWD\\MMDEVAPI\\{id}"`, `CM_Locate_DevNodeW`, `CM_Get_Parent`, then `CM_Get_DevNode_PropertyW(DEVPKEY_Device_Service)` via `adapter_service`; true iff parent service equals `"VBAudioVACMME"` (`:120-182`). No capture endpoint query, no error detail; `adapter_service` casts `Vec<u8>` pointer to `*const u16` without alignment guarantee.
- `network_profile()` → `is_public_network_active()` (`doctor/windows.rs:265-318`): `CoInitializeEx(None, COINIT_MULTITHREADED)`, `ComGuard` `CoUninitialize` if `hr.is_ok()` (S_FALSE also owned), `CoCreateInstance(NetworkListManager)`, `GetNetworks(NLM_ENUM_NETWORK_CONNECTED)`, loop `Next`; `hr.is_err() || fetched == 0` breaks → returns `Ok(false)` (enumeration error reported as Private/Pass); `GetCategory() == NLM_NETWORK_CATEGORY_PUBLIC` → true. `run()` evaluates checks synchronously on CLI main thread: `service()` (daemon_running), `autostart()` (HKCU Run registry + file existence), `virtual_mic`, `mic_privacy` (ConsentStore registry), `Check::models` (embedded manifest, model SHA-256), `firewall` (blocking `netsh ... show rule` no timeout), `network_profile` (`:52-75,153-263`; `common.rs:60-112`).
- Shared data types: `Readiness` is one-way snapshot cached in `pairing_window::WindowState { ui: Arc<UiState>, default_mic_set, readiness, last_readiness_at, fonts: WindowFonts, animating }` (`pairing_window.rs:182-217`); pairing window calls `ui` setters/commands (`activate/deactivate_qr_pairing`, `clear_pairing_uri`, `just_paired_phone`, `mic_level`, `pairing_uri`, `pairing_endpoint`) and reads `mic_available`/`connected_phone` only in tray (`tray.rs:46-61`). `doctor/linux.rs` uses `pactl`/`systemctl`/firewall tooling and is separate; non-Linux/Windows `doctor::run` prints a warning and returns SUCCESS (`doctor/mod.rs:10-24`). No macOS audio backend exists; `audio::run` has only Linux/Windows cfg branches (`audio/mod.rs:34-51`).

Windows doctor checks and failure modes (`doctor/windows.rs`, all synchronous on caller thread):

| Check | Source | Failure semantics |
|---|---|---|
| `service()` `:153-164` | `devices::daemon_running()` | Warn when not running |
| `autostart()` `:190-212` | HKCU `Software\Microsoft\Windows\CurrentVersion\Run` value `omamic` | Warn missing/broken path; executable name must contain `omamic` |
| `virtual_mic()` `:220-234` | `wasapi::vbcable_present()` render endpoint → devnode service `VBAudioVACMME` | Fail if absent; any COM/enumeration error also reads as absent |
| `mic_privacy()` `:214-218` | HKCU CapabilityAccessManager ConsentStore `microphone` + `\NonPackaged` values | Fail only on literal `Deny`; missing/key read failure passes |
| `Check::models()` `common.rs:60-112` | embedded `packaging/models.json` + model file SHA-256 | Fail checksum corrupt, Warn missing, panic if embedded JSON invalid |
| `firewall()` `:236-263` | blocking `netsh advfirewall firewall show rule name=omamic (UDP 47165)` (no timeout) | Pass on exit 0 else Warn with add-rule fix |
| `network_profile()` `:265-280` | `NetworkListManager` connected networks category `Public` | Public or error → Warn; `Next` error breaks loop as `Ok(false)` → Pass label |

### 5.3 Windows build/test/readiness status

- Windows-only deps in `crates/desktop/Cargo.toml:37-80`: `wasapi =0.27.0`, `qrcode =0.15.0`, `windows-sys =0.61.2` (23 features), `windows-core =0.62.2`, `windows =0.62.2` (13 features: Notifications, COM, NetworkListManager, Media.Audio, Registry, Shell, Properties, Xml). `.cargo/config.toml` only configures `x86_64-pc-windows-msvc` static CRT and CMake `OPUS_STATIC_RUNTIME`; `flake.nix:84-96` provides `devShells.x86_64-linux.windows` with rustup + mingw-w64 toolchain/linker env (`x86_64-pc-windows-gnu`) but no script, pinned target, or CI job. `rust-toolchain.toml` has no Windows target; `mise.toml` has no tasks/targets; no `justfile`.
- CI has **no** Windows check/build/test; Linux `cargo clippy --workspace --all-targets` never compiles `#[cfg(windows)]` modules. Windows-only tests: `doctor/windows.rs:325` mic-privacy parser only; `audio/wasapi/mod.rs:712` inventory/route handoff test; `devices.rs` `#[cfg(all(test, windows))]` pipe ACL test; no tests for `pairing_window.rs`, `tray.rs`, `readiness()` COM graph, `set_default_omamic_mic`, or WASAPI real endpoints. Release workflow explicitly omits Windows installer (`release.yml:1-2`); Inno packaging is manual (`packaging/windows/omamic.iss:1-2`). Actual Windows compilation/linking/Win32 behavior could not be verified on this Linux host.

## 6. Verified Invariant Violations & Layer 4 Constraints

### 6.1 Concrete defects (file:line evidence)

1. **Backend/pump truth is discarded on start/stop/active/route.** Every `CaptureOperation::Active(bool, reply)` result is ignored: release `:390-393`, start playback `:618-623`, stop playback `:633-638`, route activation `:735-738` (`crates/desktop/src/server.rs`). `MediaPumpHandle::start_mic/stop_mic/start_playback/stop_playback` return `bool` ignored at `server.rs:599-638`; `open_route` does use the route-handoff bool for `RouteOpened` (`server.rs:716-744`) but ignores the follow-up `Active(true)` result and cannot detect a wedged pump whose channel is still open. Core replies/records `Status Running` before receiver/encoder/backend activation succeeds (`crates/state/src/desktop.rs:2147-2159,2375-2379`). Failure arrives later only as generic `CaptureFaulted` or is never sent.
2. **Playback can be Running with no capture route.** PipeWire/Pulse swallow initial capture open (`pipewire/mod.rs:89-92`; `pulse/mod.rs:443-446`) and keep `mic_available=true` hardcoded (`:109`; `:466`); WASAPI returns `ok=true` for `Active(true)` when `capture=None` in follow mode (`wasapi/mod.rs:610-616`) and builds a `CaptureRoute` even with no device (`:544-552`). With capture unavailable/after a capture fault, `StartPlayback` still commits Running; pump has no capture, backend `Active` result is ignored → silent apparent playback until session restart; `CaptureFaulted` sets `media_pump.capture=None` and nothing re-establishes it (`media_pump.rs:505-510,677-685`).
3. **No state-core audio fault model.** `DesktopEvent::CaptureFaulted` carries no stream, route, or error (`state/desktop.rs:307`); `capture_faulted` stops playback only (`:1409-1437`); `PumpFault` has three variants (`media_pump.rs:61-65`), coordinator maps `WakeListener` to playback-stop and logs `MicReceiver` only (`coordinator.rs:692-703`). `MicReceiver` failure leaves core mic Running; `WakeListener` failure breaks the pump loop while core stays leased with dead pump. `Failure::AudioFault`/`AudioUnavailable` are declared in shared `crates/state/src/types.rs:492-501` but produced/consumed only by phone state (`phone.rs:879-897`); desktop never emits them. Route/availability/pump errors are collapsed to `Busy`/`Invalid`/`RouteConflict` or logs; no `ServerPush::Error` is constructed by desktop (`grep`: only state wire/phone).
4. **Route open/rollback divergence and lost detail.** `open_route` maps timeout/send failure/backend `None`/install failure all to `Code::Invalid` (`server.rs:708-746`); installs `resolved_watch` before verifying install (`:712`); backends already switched capture before replying (`pipewire/mod.rs:223-232`; `pulse/mod.rs:570-584`; `wasapi/mod.rs:431-445,618-635`). On `RouteOpened Err`, core rolls back persisted settings using same op (`state/desktop.rs:2745-2759`) but never reopens previous backend route; rollback persistence result is ignored and always replies `RouteConflict` (`:2636-2644`). Persist failure code `Busy` discarded → `Invalid` (`:2625-2634,2666-2677`; `persistence.rs:231-241`). If persistence actor channel is closed, `save_settings` only warns and sends no completion (`persistence.rs:287-305`); core `sweep` has no timeout for `settings_op`/`Mic Starting`/`RouteOpen` (`desktop.rs:743-789`) → permanent Busy state possible.
5. **Single-slot capture command permit can wedge and late effects persist.** `command_slots = Semaphore::new(1)` in every backend (`pipewire/mod.rs:114`; `pulse/mod.rs:474`; `wasapi/mod.rs:569`); `capture_command` wraps permit acquire + send + oneshot reply in one 3 s timeout (`server.rs:328-345`). Timeout cancels the caller future, but an already-queued `(operation, permit)` keeps its permit until the backend drains it; backend may later apply the timed-out command (e.g. route change) after state rolled back. Release also proceeds after ignored 3 s `Active(false)` timeout (`server.rs:390-477`), so old capture stream can stay active/CPU-consuming while hardware is declared released.
6. **`VoiceRuntime`/worker state diverges from core/UI; build/install errors swallowed.** Worker build falls back to `Suppression::None`, then still reports `MicWorkerReady` and commits requested settings as if applied (`server.rs:545-571`); install/swap failure only logs after core committed and replied (`server.rs:302-318,667-685`; `desktop.rs:2436-2450`). `VoiceRuntimeChanged` is sent for `PrepareVoiceWorker` before commit and has no `OpId`, so a pending/uncommitted/failed worker changes advertised runtime (`server.rs:566-568`; `desktop.rs:616-619`); later `Worker.process` transitions to disabled/bypass/recovering internally (`worker.rs:608-619,885-895`) with no event to core/UI. `UiState` has no voice/routes/endpoints/fault fields; coordinator never projects `mic_available` (`coordinator.rs:341-369`; `ui_state.rs:34-46`); WASAPI updates UI mic availability directly from audio thread (`wasapi/mod.rs:639,673`) while Linux UI stays initial true (`pipewire/mod.rs:117`; `pulse/mod.rs:477`). `set_mic_level` writes without UI notify even if core stopped mic (`ui_state.rs:185-192`; `media_pump.rs:42-51`).
7. **Every live voice edit resets DSP/model state; 50 ms EQ ramp is unreachable live.** ApplyVoice/`spawn_worker_build` always builds a fresh `Worker::try_new` with empty history/`previous_level=None` (`server.rs:531-583`; `worker.rs:604-607,639-688`), swaps it into pump with no history, `transition_from`, receiver reset, or crossfade (`media_pump.rs:474-486`; `server.rs:667-686`). `transition_from`/warm-with-history are used only in internal recovery rebuild (`worker.rs:620-635,852-875`). `Worker.settings` immutable, `Effects::configure` receives identical settings each frame, so EQ 50 ms ramp (`worker.rs:273-280,326-339`) never runs on live edit; new worker initializes `eq=eq_target`, `settling=0`, fresh biquads/expander/level/denoiser (DFN model reloaded on new thread; inline↔background delay changes 10–20 ms) → clicks/dropouts. Every ApplyVoice is out-of-place even for settings that are safe in place (`level` via `Processor::set_level`, `auto_leveling`, EQ coefficients); `high_pass`/expander toggles have state hazards even if made live (`worker.rs:145-175,311-319`).
8. **WASAPI device thread and lifecycle gaps.** `omamic-devices` `JoinHandle` is never joined; loop only checks `is_finished()`, teardown detaches it while COM/device state may still be live (`wasapi/mod.rs:587-607,697-703`). COM wrappers cross threads via `unsafe impl<T> Send for Opened<T>` relying on both threads joining MTA (`:299-304,372-376,514-516`), but initial `MicSink`/`Capture` open on audio thread before device thread starts (`:521-526`). Recovery render only on `DeviceWork::Changed` when notifications register (poll only fallback); no `IAudioSessionEvents`; `WaitForMultipleObjects` return ignored (`:456-468,688-690`). Fatal engine stop path returns `Ok` from `serve`/outer `run` when `STOP` true, unlike Linux error exit (`:694-703,492-510`) and silently exits.
9. **PulseAudio early-error module leak and transient RPC blast radius.** `serve_connected` `?` after `Microphone::open` (`commands_wake` creation `pulse/mod.rs:447`, `server::start` `:482`) drops `Microphone`/`Capture` without `close`; neither has `Drop` impl, so loaded `module-null-sink`/`module-remap-source` and streams persist until next startup `remove_stale` or external cleanup (`pulse/mod.rs:209-256,331-339,429-500`). `default_sink()` RPC failure/timeout in `pump` propagates Err and tears down the whole session/network → full reconnect/restart (`pulse/mod.rs:526-552,93-115`). `microphone.alive()` false likewise restarts whole backend (`:539-541`). Static `STOPPED`/signal handlers are process-wide (`:342-358`).
10. **PipeWire capture/stream death blind spots.** Capture stream registers only `param_changed` + `process`, no `state_changed`; disconnect/unconnected or sink failure not detected except invalid format or pinned sink `global_remove` (`pipewire/capture.rs:101-114,346-403`). Core error restarts except `PW_ID_CORE` ENOENT (`pipewire/mod.rs:153-165,415-417`); capture lifetime in `answer` closure can disconnect after `network.finish` (`:138-151`). Default follow resolved watch only publishes when default filtered exists; pinned failure sets fault and never reopens.
11. **Wake abstraction/platform and pump blocking.** On Windows `Wake` is `tokio::sync::Notify`, not an OS RT-safe event; WASAPI audio loop calls `wake.signal()` every iteration and callbacks/worker threads use it (`core/src/wake.rs:69-115`; `wasapi/mod.rs:664,677`; `media_pump.rs`/`worker.rs`). `WakeListener::try_new` failure at pump spawn is swallowed and leaves `None` permanent pending branch → wake-driven pump work (mic fill and capture send) never runs with no fault (`media_pump.rs:118-126,385-395`). Pump task awaits background voice up to 20/60 ms, receiver/encoder build, and `sender.send`; during these awaits datagrams/demand/capture are not serviced (`media_pump.rs:341-405,632-638,735`; `worker.rs:962-1010`).
12. **Windows UI thread blocking, apartment mixing, and HWND races.** `readiness()` runs COM MTA init/deinit, WASAPI/SetupAPI enumeration, and NetworkListManager enumeration synchronously on the tray/pairing UI thread at window creation and on `WM_TIMER`/`WM_PAIRING_REFRESH` (`pairing_window.rs:133-140,220-225,301-318`; `doctor/windows.rs:29-50,185-199,282-318`). `set_default_omamic_mic` mixes STA COM + undocumented `IPolicyConfig` on same thread (`pairing_window.rs:759-918`; dead at runtime as noted). `SetTimer`/`KillTimer`/`ShellExecuteW`/`Shell_NotifyIconW`/`TrackPopupMenu` results ignored; `EndPaint` called with uninitialized `PAINTSTRUCT` if `BeginPaint` null (`pairing_window.rs:354-372`); `Quit` path does not close pairing window (`tray.rs:444-448` vs `:475-481`). Raw `ACTIVE_HWND`/`TRAY_HWND` atomics with load-then-`PostMessage`/`DestroyWindow` TOCTOU; cross-thread message posts can target destroyed/recycled HWND (`pairing_window.rs:41,47-64`; `tray.rs:37,76-89`; `ui_state.rs:86-93,226-242`). Readiness errors are mislabeled (`Warn`/`Next` error → `"Public Wi-Fi"`/Pass; `virtual_mic` errors → generic missing VB-CABLE).
13. **No unified supervisor; backend restarts throw away control-plane state.** Static startup backend choice (`audio/mod.rs:34-51`); each backend has private outer backoff/recreate and fresh `UiState`/coordinator from disk (`pipewire/mod.rs:46-65,98-150`; `pulse/mod.rs:377-499`; `wasapi/mod.rs:492-574`), no cross-backend fallback; `fatal_tx` on missing/lost rig tears down the engine thread without a protocol error and loses in-memory sessions/UI (`server.rs:762-770,464-477,1265-1270`).
14. **Additional state/cleanup gaps.** `try_commit_settings` emits `SwapVoiceWorker` without retiring previous op from coordinator `workers` set (`desktop.rs:2447-2450`; `coordinator.rs:496-499`); `stop_stream` while mic `Starting` clears `mic_worker` without `RetireVoiceWorker`, relying on later ready/fail (`desktop.rs:2183-2194,2371-2387`); `mic_worker_ready` `Action::MicFailed` does not stop an old running stream or clear session mic (unlike `mic_worker_failed` H1) (`:2304-2318,2381` vs `:2228-2248`); `WaitingWorker` phase is never assigned (`:119,2320-2362`); coordinator teardown does not await an in-flight async release and only releases `active_session` if still set (dispatch clears it immediately at `coordinator.rs:513-518,710-728`); `apply_route` rejects playback Running, making `open_route`'s `playback_active` re-activation branch practically unreachable (`desktop.rs:2515-2521`; `server.rs:732-739`); `load_startup_settings` double-loads trust/settings with error swallowed (`server.rs:129-137,1005-1009`).

### 6.2 OS/API and structural constraints for Layer 4 design

- **Single ownership**: `DesktopCore` is sans-IO single-owner (`state/lib.rs`; `desktop.rs`); `SessionAudioRig` moves by value; any supervisor must keep hardware/ring ownership move-only and make backend start/stop/route/fault completions carry `OpId`/stream/route/error truth back to core instead of discarding `Active`/pump bools. No `DesktopEvent` exists today for per-stream audio fault detail; `Failure` has `AudioFault`/`AudioUnavailable` only on phone side.
- **Runtime/thread boundaries**: core-owner actor + single-thread Tokio runtime on `omamic-engine`; PipeWire/Pulse mainloops and WASAPI audio loop are separate main threads; `Worker::process` on pump task can block it 20/60 ms; `Worker::drop` joins OS threads (must stay offloaded); Windows requires a separate readiness worker and COM apartments (`COINIT_MULTITHREADED` for WASAPI/device work, `COINIT_APARTMENTTHREADED` for policy/UI shell work if combined with GUI; never block Win32 message loop).
- **PipeWire**: `MainLoopRc`/streams/listeners are !Send Rc values; callbacks must not block or nest loops; registry/default metadata sync via iteration; capture requires `INACTIVE` then `Active(true)` activation; no capture `state_changed` listener today; default-follow depends on WirePlumber relinking; pinned route uses `node.dont-reconnect/dont-fallback`; clean shutdown ordering must disconnect streams before mainloop/context/network teardown.
- **PulseAudio**: standard mainloop callbacks are non-reentrant; requests settle by pumping mainloop with 2 s deadline; libpulse objects are `Rc<RefCell>` thread-confined; modules must be explicitly unloaded in reverse with async completion wait; every `?` path after `Microphone::open` must run cleanup; default-sink follow is an RPC per change and currently fatal on transient error; `@DEFAULT_MONITOR@` movement depends on Pulse stream policy (`DONT_MOVE` pinned).
- **WASAPI**: COM MTA required on any thread touching WASAPI; COM objects thread-affine but movable between threads in the same MTA (current code enforces via `Opened<T>` unsafe Send); shared event-driven 48 kHz float stereo 200 ms buffers; device notifications come via callbacks, fallback polling 3 s; no `IAudioSessionEvents`; `IAudioCaptureClient` can return SILENT/null buffers; MMCSS Pro Audio on audio thread; VB-CABLE identified via PnP devnode service, not names; device thread must be joined/made deterministic on shutdown.
- **Win32/COM UI**: pairing/tray HWNDs are owned by the tray thread; cross-thread operations limited to `PostMessageW`; HWND lifetime must be synchronized (no raw atomic load-then-post/destroy race); no blocking COM/PnP/network/`TrackPopupMenu` joins on the UI thread; readiness must be asynchronous/cached with explicit error states (current `Readiness` collapses error to Public Wi-Fi/missing VB-CABLE); pairing `UiState` has no live-phone setter path; `CoInitializeEx` S_FALSE/RPC_E_CHANGED_MODE ownership must be handled explicitly; `EndPaint` only with initialized `PAINTSTRUCT`.
- **Toolchain/CI**: Linux CI clippy only; Windows `#[cfg(windows)]` code and `test-tone` feature are not compiled; workspace denies undocumented/multiple ops per unsafe block; state crate forbids unsafe and bans ambient IO/time/locks via clippy; no `justfile`/mise tasks; release/CI gates should cover new backend/readiness invariants without silently skipping audio tests.

## 7. Layer 5 Inventory (Dead v2 Surface, Audio Test Matrix, CI & Packaging)

### 7.1 Dead/legacy v2 and compatibility surface in `crates/core`

`crates/core/src/pairing_uri.rs` does **not** exist; canonical v3 pairing URI lives in `crates/state/src/pairing_uri.rs` (strict prefix/version/order/canonical encoding; `:1-16,134-193`). `crates/state/src/lib.rs:5-7` still claims legacy crates run wire v2, but `omamic_core::protocol::VERSION = 3` (`crates/core/src/protocol.rs:7`) and desktop/phone use `omamic_state::wire` (ALPN from state, `crates/core/src/protocol.rs:8-13`; `crates/desktop/src/coordinator.rs` and `crates/phone/src/engine.rs` use `write_frame/read_frame`).

| Symbol / definition | Location | Production callers outside tests / core |
|---|---|---|
| `protocol::Record`, `Record::{new,encode,decode}`, `Message` (all variants), `PairOutcome`, `DesktopRoutes`, `Code`, `DeviceId` | `crates/core/src/protocol.rs:153-228,229-236,282-310,410-447`; `crates/core/src/protocol/types.rs:6-20` | **0** outside core tests; desktop/phone use `omamic_state::{wire,types}`. Core `Control::{write,read,read_with_timeout}` call these and are themselves test-only (`crates/core/src/transport.rs:471-541`; only `crates/core/tests/secure_peers.rs`). |
| `protocol::close::{FAILED,MOVED,FORGOTTEN,STORAGE}` | `crates/core/src/protocol.rs:31-37` | **0** production; only `close_codes_keep_their_wire_values` test (`:520-529`). Live: `close::ENDED` (desktop `crates/desktop/src/server.rs:1209,1217,1300`; phone engine), `NO_COMMON_PROTOCOL` (`crates/phone/src/engine.rs:1217`). |
| `session::Trust` + `SavedPeer`, methods `contains/least_recent/approve/forget/touched` | `crates/core/src/session.rs:16-88` | Struct still embedded in serialized `Identity.trust` (`crates/desktop/src/identity.rs:1,16-20,119`) for v2 migration; **all methods have 0 production callers** (tests/legacy fixtures only: `identity.rs:173-195`, `persistence.rs:436`, `devices.rs:789`). `SavedPeer` 0 external callers. |
| `session::Session` (`new/validate_start/start/stop`) | `crates/core/src/session.rs:93-127` | **0** production; only core tests; state has replacement `StreamSession` (`crates/state/src/session.rs:9-15,37-72`). |
| `session::fingerprint` / `MAX_PHONES` / SAS reexports | `crates/core/src/session.rs:5-13` | Live: `fingerprint` used `crates/desktop/src/server.rs:1017`, `crates/desktop/src/devices.rs:38`; `MAX_PHONES` used `crates/desktop/src/approval.rs:25`; SAS reexports have 0 external production callers (desktop uses `omamic_state::sas`). |
| `protocol::PairRequest.token` optional v1 compat | `crates/core/src/protocol.rs:194-199`; test `:592-602` | Test-only legacy record path (zero production). |
| `transport::bind_udp` / `MediaSender::oversized` | `crates/core/src/transport.rs:89-95,672-674` | `bind_udp` internal via `endpoint` only + own test; `oversized()` 0 call sites (dropped count live via `dropped()` phone `crates/phone/src/oboe_actor.rs:391,410`; `note_oversized` live desktop `crates/desktop/src/media_pump.rs:715,724`). |
| `Receiver::{resets,occupancy_ms,dynamic_headroom_ms,queued_frames}` | `crates/core/src/media/receiver.rs:279-345` | No external production callers; tests only (`:1379,1931-1933`); `resets` legacy telemetry preserved (`:331-333,372-373`). |

Compatibility shims / stale markers: v2 JSON migrations `PersistedSettings::from_v2_json` (`crates/state/src/types.rs:543-666`, called `crates/desktop/src/persistence.rs:105`), `TrustStore::from_v2_json` (`crates/state/src/trust.rs:71-108`, called `crates/desktop/src/persistence.rs:127,163`), `PhoneRegistry::from_v2_json` (`crates/state/src/registry.rs:184-243`, called `crates/phone/src/engine.rs:627`), `DesktopStore::migrate_legacy_identity` (`crates/desktop/src/persistence.rs:146-165`); `DpdfNet` parked/excluded (`crates/state/src/types.rs:691-695`; `crates/desktop/src/server.rs:164-171`; `crates/desktop/src/audio/voice/suppression.rs:73-78`); `allow(dead_code)` on `Algorithm.delay_samples` (`suppression.rs:47`), non-Windows `ui_state.rs:4`/`update_check.rs:3`, Windows `doctor/common.rs:51`; no literal `TODO`/`FIXME`/`HACK`/`XXX`/`todo!`/`unimplemented!` found across workspace (excluding `target/`, `dist/`, Gradle caches/audit artifacts).

### 7.2 Audio/route test inventory and gates

Integration `crates/desktop/tests/routes.rs` (`#![cfg(target_os = "linux")]` at `:2`): **all 11 tests are `#[ignore]`**. `tool_available` scans PATH; if `OMAMIC_REQUIRE_AUDIO_TESTS` is non-empty **or** `CI` is set, missing required executable panics, otherwise test prints skip/returns (`crates/desktop/tests/routes.rs:157-173`). Default `cargo test` never runs them; CI has no `--ignored` invocation. Private fixtures isolate PATH/XDG/PIPEWIRE/Pulse env with `OMAMIC_DISABLE_DISCOVERY=1` (`:191-206`), kill child sound servers and temp state on Drop (`:28-49`). Each test ignores with `"requires <tool>; run in nix develop"`:
- `routes_are_revision_checked_saved_and_do_not_restart_the_agent` (`:541`, pipewire): capabilities/inventory, revision conflicts, route switching, persistence, daemon liveness; no real audio content.
- `the_followed_default_output_is_reported_while_listening` (`:684`, pipewire): default sink resolved pushes via `pw-metadata`.
- `a_second_phone_takes_over_only_with_the_current_generation` (`:746`, pipewire): ownership/generation takeover/Moved close/Unpair; no hardware.
- `forgetting_a_phone_from_the_command_line_disconnects_it` (`:861`, pipewire): `omamic devices`/`forget` IPC.
- `the_default_output_is_followed_without_reopening_the_capture` (`:963`, pipewire+wireplumber): private WirePlumber, `pw-cat` tone, default/hotplug follow longest pause <150 ms.
- `pulseaudio_carries_the_phone_voice_to_its_microphone` (`:1084`, pulseaudio): stale module replacement, inventory, `parec` of omamic source while injecting 200 Opus mic frames (peak >0.2).
- `pulseaudio_follows_the_default_output_while_listening` (`:1174`, pulseaudio): default sink switches / removed sink / own sink mute / resolve updates via `pactl`/`pacat`.
- `pulseaudio_refuses_its_own_sink_and_leaves_nothing_behind` (`:1265`, pulseaudio): own-sink route conflict + SIGTERM cleanup no `omamic.` modules.
- `a_second_omamic_leaves_the_running_microphone_alone` (`:1307`, pulseaudio): claim lock before touching sound server.
- `an_engine_that_cannot_listen_stops_omamic_with_its_cause` (`:1330`, pipewire): bind port conflict exits non-zero with cause.
- `sigterm_while_streaming_mic_shuts_down_cleanly` (`:1367`, pipewire): encoded mic datagrams flow, SIGTERM exits success, QUIC closes.

Non-ignored audio/voice/pump/server tests (all in `crates/desktop`):
- `crates/desktop/src/audio/mod.rs:102,120`: non-finite captured→silence; little-endian stereo/partial frame.
- `crates/desktop/src/audio/backoff.rs:51,78,120,136`: deterministic jitter delay/exact/saturation/next/proptest bounds (not `jitter_sample` failure fallback).
- `crates/desktop/src/audio/mic.rs:67,84`: requested frames bounded/reset silence; reconnect backoff bounded.
- `crates/desktop/src/audio/pipewire/mod.rs:423`: `core_failure_requires_restart` ENOENT exception only (no backend callbacks/formats/roundtrip).
- `crates/desktop/src/audio/pulse/mod.rs:598`: `owned_by_omamic` prefix matching only (no Server/connect/wait/cleanup).
- `crates/desktop/src/audio/wasapi/mod.rs:712` (Windows-only compile): inventory/route handoff without audio loop; no real capture/render/VB-CABLE. `crates/desktop/src/doctor/windows.rs:325`: mic privacy registry parser only.
- `crates/desktop/src/media_pump.rs:763,791`: mute zeroing/level; shutdown flushes reset + ack after loop exit (no real backend).
- `crates/desktop/src/audio/voice/worker.rs:1070,1101,1133,1175,1208,1222,1260,1284,1305,1327,1346,1369,1395,1413,1442,1455,1484,1490,1504,1522,1555,1634`: expander hold/floor; room reduction tone preservation; live EQ/level ramp preserves history; rapid extreme EQ click-free; history reset; warm replacement; missed-deadline resume; retry backoff not cut by reset; overload recovery; disabled bypass; level compression/limiter/noise non-pumping; worker reset discards filters; EQ response; high-pass/shelves; invalid PCM; disabled worker bypass; stale reply seq discard; background wake without timeout.
- `crates/desktop/src/audio/voice/suppression.rs:627,643,659,688,723,756,773,807,824,838`: finite bounded audio for None/RNNoise; DFN optional (returns if model absent); stationary-noise reduction RNNoise/DFN optional; resampler pass/alias; DpdfNet optional/parked; registry coverage (`ALGORITHMS.len()==3`, DpdfNet unadvertised); attenuation floor; None exact bypass.
- `crates/desktop/src/audio/voice/audit.rs:86,219` **ignored**: offline speech-quality/timing matrix (`OMAMIC_AUDIT_DIR`, `OMAMIC_AUDIT_SCENARIO`; release `--ignored --nocapture`); parameter comparison. `:143,170,197`: real-speech resets for combinations/DFN optional/DpdfNet optional (return if model absent).
- `crates/desktop/src/server.rs:1690,1759,1987,2023`: loopback server + fake PipeWire command channel (inventory/route), mic streaming PCM, graceful shutdown, concurrent two phones/takeover, Active(true/false) recording + route re-activation, stale worker retire op-awareness. Fake backend ignores real Active fn semantics.
- `crates/desktop/src/coordinator.rs:1493,1545,1613,1758,1803,1846,1926,2299`: fake runtime control-plane tests (two-phone concurrency, UI projection, hardware-release handover gating, stop during pending mic start, forget mid-stream, graceful shutdown release, mic unavailable start rejection, handover timeout force-reset ack). No real backend.
- `crates/desktop/src/cli.rs:82,117,133,145`; `crates/desktop/src/devices.rs` tests; `crates/desktop/src/power.rs:116,122`; `crates/desktop/src/ui_state.rs:281-421`; `crates/desktop/src/platform.rs:266`; `crates/desktop/src/doctor/linux.rs:258`; `crates/desktop/src/doctor/windows.rs:325`; not audio-hardware.

Untested/gaps: ignored route tests skipped by default CI and only private sound servers/no physical hardware; no tests for pinned route open failure/removal fault→core, PipeWire capture format/core/stream errors/backoff/restart, Pulse connect/request timeout/lost connection/capture state callback/default_sink RPC failure/partial-init module leak, WASAPI real render/capture/VB-CABLE/device events/power resume/device-thread teardown, backend restart during live streaming, timeout/permit exhaustion, release/pump abort/rig-return errors, resolved watch closure, `test-tone` fixture, Windows integration, or `Effects::configure` through actual ApplyVoice swap (only direct Pipeline tests).

### 7.3 CI/release/packaging state and drift

- Git HEAD `3a8f1d719f455afd8e3342c70bbb8e360ee7683d` (branch `main`); recent commits: `3a8f1d7` Audit remediation: Android test overhaul; `7b17c40` desktop coordinator/audio release; `ed64b2a` phone engine silence/FFI; `fe8a338` state core/simulator; `45fb5bb` Wave 1 state remediation; `c13c97f` Phase 2C H1-H6 fixes; `419add4` Phase 2B foundation/desktop binary cutover; `7226883` Phase 2B-1 pure MediaPump/logind/devices IPC; `56b3b83` Phase 2A coordinator wire v3. Tags: `v0.5.0`, `v0.6.0`, `v0.7.0`, `core-freeze`. Untracked before this document: `AUDIT-FIX-PACKETS.md`, `AUDIT-REMEDIATION-PLAN.md`; `OMAMIC-CONTEXT.md` did not exist.
- Declared version consistent at `0.7.0` in workspace manifests, Android (`versionName 0.7.0`, `versionCode 7`), Arch/AUR PKGBUILD, Inno default, Nix reads workspace; stale defaults/artifacts: `packaging/linux/CMakeLists.txt:6` default `OMAMIC_VERSION "0.5.0"` (workflow overrides), ignored `dist/` 0.6.0 artifacts, `dist/build/` 0.5.0, `dist/pacman/PKGBUILD` 0.6.0, ignored `omamic-release.keystore`. `packaging/aur/PKGBUILD` & `arch/PKGBUILD` are byte-identical; AUR/install scripts reference GitHub release URLs while primary publish is Forgejo (GitHub mirror optional, `release.yml:121-135`).
- Drift/gaps: CONTRIBUTING prescribes `cargo fmt --all -- --check`, clippy `--all-targets --all-features -- -D warnings`, tests `--all-features`, Gradle `checkKotlinFormat :app:testFossDebugUnitTest :app:testPlayDebugUnitTest :app:lintFossDebug :app:lintPlayDebug` (CONTRIBUTING.md:37-43) vs CI only fmt, clippy without `-D warnings`/`--all-features`, unit tests without `--all-features`, Gradle `testFossDebugUnitTest` only (`.forgejo/workflows/ci.yml:14-27`). No workflow runs `cargo deny`/`docs` licenses (`deny.toml`, `about.toml`, `packaging/licenses.sh`), no test-tone compile, no Windows/aarch64 release, no release tests/lint, tag version check only Cargo.toml. `scripts/device-gate.ps1:1` references missing `docs/refactor-plan.md §1.3`; `scripts/contrast-audit.mjs` claims release gate but no workflow references it; `packaging/site.sh` uses GitHub release view; no justfile/mise task/env; `mise.toml` tools only. `release.yml` explicitly says Linux/Android on beast, Windows installer requires Windows host (`:1-2`); no Windows/AUR/winget CI packaging.