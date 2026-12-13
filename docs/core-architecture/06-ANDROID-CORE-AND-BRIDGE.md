# 06 — Android Core and Bridge

Scope: the Rust engine lifecycle, the Android Oboe audio device, the UniFFI/JNA boundary, and the engine-facing Kotlin glue. Codec/DSP internals are cited across to subagents 3/4; wire bytes to subagent 3; discovery/USB internals to subagent 2 (only their engine-facing call sites are documented here). Every claim cites `path:line::symbol`. Code only; README/docs/comments are treated as claims to verify, and contradictions are logged in §13.

Files read exhaustively for this document: `crates/phone/src/lib.rs` (153 lines), `crates/phone/src/engine.rs` (2444 lines), `crates/phone/src/android/mod.rs` (191 lines), `crates/phone/src/android/oboe_adapter.h` (21 lines), `crates/phone/src/android/oboe_adapter.cpp` (230 lines), `crates/phone/src/android/CMakeLists.txt` (38 lines), `crates/phone/src/failure.rs` (115 lines), `crates/phone/src/helpers.rs` (267 lines), `crates/phone/uniffi.toml` (4 lines), `crates/phone/src/audio.rs` (551 lines), `android/app/src/main/java/audio/omamic/SessionService.kt` (290 lines), `android/app/src/main/java/audio/omamic/SessionViewModel.kt` (590 lines, engine-glue only), `android/app/src/main/java/audio/omamic/MainActivity.kt` (107 lines, lifecycle glue only), `android/app/src/main/java/audio/omamic/Preferences.kt` (129 lines, engine-fed values only), `android/app/src/main/AndroidManifest.xml` (39 lines), `android/app/src/test/java/audio/omamic/NativeBridgeTest.kt` (73 lines). Build wiring was read at `android/app/build.gradle.kts` and `crates/phone/Cargo.toml` / `Cargo.toml` to verify the JNA/binding claims.

## 1. Build and library topology

- The phone crate is built as `crate-type = ["staticlib", "rlib"]` (`crates/phone/Cargo.toml:9::crate-type`). The Android dependency is `libc = "=0.2.191"` under `cfg(target_os = "android")` (`crates/phone/Cargo.toml:23::dependencies`), and UniFFI is a workspace dependency (`crates/phone/Cargo.toml:21::uniffi`) pinned at `=0.32.2` (`Cargo.toml:30::uniffi`).
- Gradle builds the Rust static library per ABI with `cargo ndk -t <abi> -P <minApi> build --locked -p omamic-phone` (`android/app/build.gradle.kts:162::BuildRust::build`) and copies `libomamic_phone.a` into the generated Rust directory (`android/app/build.gradle.kts:191::BuildRust::build`).
- CMake requires `OMAMIC_RUST_LIB_DIR` and the per-ABI archive `${ANDROID_ABI}/libomamic_phone.a` (`crates/phone/src/android/CMakeLists.txt:9::OMAMIC_RUST_LIB_DIR`, `crates/phone/src/android/CMakeLists.txt:12::OMAMIC_RUST_STATICLIB`), declares one shared library `omamic_phone SHARED oboe_adapter.cpp` (`crates/phone/src/android/CMakeLists.txt:17::add_library`), and links the Rust archive with `-Wl,--whole-archive … -Wl,--no-whole-archive` plus `oboe::oboe` and `log` (`crates/phone/src/android/CMakeLists.txt:24::target_link_libraries`). Link options are `-Wl,--gc-sections` and `-Wl,-z,max-page-size=16384,-z,common-page-size=16384` (`crates/phone/src/android/CMakeLists.txt:31::target_link_options`), and non-Debug builds add `-Wl,--strip-debug` (`crates/phone/src/android/CMakeLists.txt:38::target_link_options`). Consequence: in the shipped build the Oboe adapter and the UniFFI exports live in the **same** `libomamic_phone.so`; see contradiction C-1 in §13.
- Kotlin bindings are generated from that same archive: the `GenerateBindings` task runs `uniffi-bindgen generate --library <libomamic_phone.a> --language kotlin --no-format` (`android/app/build.gradle.kts:257::GenerateBindings::generate`), fed by the first ABI's archive (`android/app/build.gradle.kts:270::registerBindingsTask::library`), with the comment "Bindings come from the same archive the variant links" (`android/app/build.gradle.kts:266::GenerateBindings`). Generated sources are attached per variant (`android/app/build.gradle.kts:368::androidComponents::onVariants`).
- The binding package is `audio.omamic.native`, `android = true`, `generate_immutable_records = true` (`crates/phone/uniffi.toml:1::bindings.kotlin`); Kotlin imports in `SessionViewModel.kt` use that package (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:14::imports`).
- JNA is the runtime transport on both targets: `net.java.dev.jna:jna:5.19.1@aar` for the app and `net.java.dev.jna:jna:5.19.1` for tests (`android/app/build.gradle.kts:111::dependencies`, `android/app/build.gradle.kts:115::dependencies`). JVM host tests build a **host cdylib** instead of the Android staticlib: `cargo rustc --locked -p omamic-phone --lib --crate-type cdylib` (`android/app/build.gradle.kts:292::BuildHostLibrary::build`), and tests set `jna.library.path` to that host build (`android/app/build.gradle.kts:313::tasks.withType<Test>`). So: device = generated Kotlin bindings over JNA into the CMake-linked `libomamic_phone.so`; host tests = the same generated bindings over JNA into a host `.so`. There are no hand-written JNI exports in the assigned files (no `JNIEXPORT`/`Java_` symbol in `crates/phone/src/android/oboe_adapter.cpp:187::omamic_audio_open` region or in `crates/phone/src/audio.rs`).

## 2. UniFFI boundary — complete inventory

`uniffi::setup_scaffolding!()` is invoked at `crates/phone/src/lib.rs:43::setup_scaffolding`. Module wiring: `android` is compiled only on Android, `host` only off Android (`crates/phone/src/lib.rs:6::android`, `crates/phone/src/lib.rs:12::host`), and `pub use host as platform` / `pub use android as platform` alias them to one `platform` name (`crates/phone/src/lib.rs:17::platform`). Rust-side re-exports mirror the binding names (`crates/phone/src/lib.rs:25::re-exports`).

### 2.1 Free functions exported from `lib.rs`

Verbatim signatures:

```rust
#[uniffi::export]
pub fn protocol_version() -> u8
```
(`crates/phone/src/lib.rs:52::protocol_version`, returns `omamic_core::protocol::VERSION`.)

```rust
#[uniffi::export]
pub fn default_port() -> u16
```
(`crates/phone/src/lib.rs:58::default_port`, returns `omamic_core::protocol::PORT`.)

```rust
#[uniffi::export]
pub fn mdns_host(fingerprint: String) -> Option<String>
```
(`crates/phone/src/lib.rs:64::mdns_host`.)

Custom types in `lib.rs`:

```rust
uniffi::custom_type!(SocketAddr, String, {
    remote,
    lower: |address| address.to_string(),
    try_lift: |text| Ok(text.parse()?),
});
```
(`crates/phone/src/lib.rs:45::custom_type!(SocketAddr, …)`.)

```rust
type EqualizerGains = [i8; 3];
uniffi::custom_type!(EqualizerGains, Vec<i8>, {
    remote,
    lower: |gains| gains.to_vec(),
    try_lift: |gains| {
        gains
            .try_into()
            .map_err(|_| uniffi::deps::anyhow::anyhow!("an equalizer has three bands"))
    },
});
```
(`crates/phone/src/lib.rs:69::EqualizerGains`, `crates/phone/src/lib.rs:71::custom_type!(EqualizerGains, …)`. The lift rejects any `Vec<i8>` whose length is not exactly 3, at the FFI boundary.)

### 2.2 Remote (core-defined) types re-declared in `lib.rs`

These are definitions owned by `omamic_core::protocol`, re-exported at `crates/phone/src/lib.rs:37::pub use omamic_core::protocol::{…}` and mirrored as UniFFI remote types so the phone bindings can name them. Verbatim:

```rust
#[uniffi::remote(Enum)]
enum Code { Busy, Unauthorized, Unsupported, Invalid, RevisionConflict, RouteConflict }
```
(`crates/phone/src/lib.rs:81::Code`.)

```rust
#[uniffi::remote(Enum)]
enum Route { Mirror { name: Option<String> } }
```
(`crates/phone/src/lib.rs:91::Route`.)

```rust
#[uniffi::remote(Enum)]
enum Suppression { None, Rnnoise, DeepFilterNet, DpdfNet }
```
(`crates/phone/src/lib.rs:96::Suppression`.)

```rust
#[uniffi::remote(Enum)]
enum SuppressionLevel { Light, Balanced, Max, CustomDb(u8) }
```
(`crates/phone/src/lib.rs:104::SuppressionLevel`.)

```rust
#[uniffi::remote(Record)]
struct VoiceChainConfig { high_pass: bool, voice_gate_expander: bool, auto_leveling: bool }
```
(`crates/phone/src/lib.rs:112::VoiceChainConfig`.)

```rust
#[uniffi::remote(Enum)]
enum VoiceRuntime { Off, Active, Bypassed, Recovering }
```
(`crates/phone/src/lib.rs:119::VoiceRuntime`.)

```rust
#[uniffi::remote(Record)]
struct VoiceSettings {
    suppression: Suppression,
    level: SuppressionLevel,
    voice_chain: VoiceChainConfig,
    eq_db: EqualizerGains,
}
```
(`crates/phone/src/lib.rs:127::VoiceSettings`.)

```rust
#[uniffi::remote(Record)]
struct Endpoint { name: String, label: String }
```
(`crates/phone/src/lib.rs:135::Endpoint`.)

```rust
#[uniffi::remote(Record)]
struct DesktopRoutes {
    voice_runtime: Option<VoiceRuntime>,
    mic_available: Option<bool>,
    platform: String,
    name: String,
    endpoints: Vec<Endpoint>,
    effective: Option<Route>,
    resolved: Option<String>,
    revision: u64,
    voice: VoiceSettings,
    suppression_algorithms: Vec<Suppression>,
}
```
(`crates/phone/src/lib.rs:141::DesktopRoutes`.)

### 2.3 Free functions exported from `engine.rs`

```rust
#[uniffi::export]
pub fn is_capture_source(source: i32) -> bool
```
(`crates/phone/src/engine.rs:58::is_capture_source`; body is `[0, 1, 5, 6, 7, 9, 10].contains(&source)` at `crates/phone/src/engine.rs:60::is_capture_source`. The doc comment states the numbers are Android `MediaRecorder.AudioSource` values and 0 means "engine chooses" (`crates/phone/src/engine.rs:56::is_capture_source`).)

```rust
#[uniffi::export]
pub fn changes_audio_path(current: Settings, next: Settings) -> bool
```
(`crates/phone/src/engine.rs:65::changes_audio_path`; compares only `mic`, `playback`, `source`, `input`, `output` at `crates/phone/src/engine.rs:66::changes_audio_path` — gain, mute, reconnect, takeover and raw_supported do **not** count as audio-path changes.)

### 2.4 The `Engine` object — every exported method, verbatim

The object is `#[derive(uniffi::Object)] pub struct Engine` with fields `tx: Mutex<Option<tokio::sync::mpsc::Sender<Request>>>`, `worker: Mutex<Option<JoinHandle<()>>>`, `worker_thread: ThreadId`, `cancel_notify: Arc<tokio::sync::Notify>`, `cancelled: Arc<AtomicBool>`, `published: Arc<Published>` (`crates/phone/src/engine.rs:269::Engine`). The whole `impl Engine` block is annotated `#[uniffi::export]` (`crates/phone/src/engine.rs:278::impl Engine`), so every `pub fn` below is exported; there are no per-method attributes. Signatures verbatim:

```rust
#[uniffi::constructor]
pub fn new(identity: Identity) -> std::result::Result<Arc<Self>, Failure>
```
(`crates/phone/src/engine.rs:280::Engine::new`.)

```rust
pub fn cancel(&self)
```
(`crates/phone/src/engine.rs:288::Engine::cancel`; stores `true` with `Ordering::Release` and calls `notify_one`, `crates/phone/src/engine.rs:289::Engine::cancel`.)

```rust
pub fn status(&self) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:293::Engine::status`.)

```rust
/// Blocks until the status is newer than version `seen`, or the engine closes.
pub fn changes(&self, seen: u64) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:297::Engine::changes`.)

```rust
pub fn microphone_level(&self) -> f32
```
(`crates/phone/src/engine.rs:319::Engine::microphone_level`; atomic bit-cast load, `crates/phone/src/engine.rs:320::Engine::microphone_level`. Non-blocking.)

```rust
pub fn shutdown(&self)
```
(`crates/phone/src/engine.rs:324::Engine::shutdown`.)

```rust
pub fn status_snapshot(&self) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:338::Engine::status_snapshot`; body is exactly `self.status()`, `crates/phone/src/engine.rs:339::Engine::status_snapshot`. Duplicate alias, not a separate path.)

```rust
pub fn apply_settings(&self, settings: Settings) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:342::Engine::apply_settings`; body `self.set(settings)`. Kotlin alias `applySettings` is the import used in `SessionViewModel.kt` at `android/app/src/main/java/audio/omamic/SessionViewModel.kt:131::onServiceMute`.)

```rust
pub fn set_route(&self, expected_revision: u64, route: Route) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:346::Engine::set_route`; alias of `route`.)

```rust
pub fn set_voice(&self, expected_revision: u64, voice: VoiceSettings) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:354::Engine::set_voice`; alias of `voice`. Kotlin `setVoice` at `android/app/src/main/java/audio/omamic/SessionViewModel.kt:417::voiceEdit`.)

```rust
pub fn disconnect(&self) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:362::Engine::disconnect`.)

```rust
pub fn capture_drops(&self) -> u64
```
(`crates/phone/src/engine.rs:366::Engine::capture_drops`; relaxed atomic load.)

```rust
pub fn connect(&self) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:370::Engine::connect`.)

```rust
pub fn refresh_routes(&self) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:374::Engine::refresh_routes`.)

```rust
pub fn forget(&self) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:378::Engine::forget`.)

```rust
pub fn address(&self, endpoint: SocketAddr) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:382::Engine::address`.)

```rust
pub fn route(&self, expected_revision: u64, route: Route) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:386::Engine::route`.)

```rust
pub fn voice(&self, expected_revision: u64, voice: VoiceSettings) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:397::Engine::voice`.)

```rust
pub fn set(&self, settings: Settings) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:408::Engine::set`.)

```rust
pub fn stop(&self) -> std::result::Result<StatusUpdate, Failure>
```
(`crates/phone/src/engine.rs:412::Engine::stop`.)

Every command method except `changes`/`microphone_level`/`capture_drops`/`cancel`/`shutdown` funnels into `Engine::request` (`crates/phone/src/engine.rs:460::Engine::request`): `status` → `Command::Status` (`crates/phone/src/engine.rs:294::Engine::status`), `disconnect` → `Command::Disconnect` (`crates/phone/src/engine.rs:363::Engine::disconnect`), `connect` → `Command::Connect` (`crates/phone/src/engine.rs:371::Engine::connect`), `refresh_routes` → `Command::RefreshRoutes` (`crates/phone/src/engine.rs:375::Engine::refresh_routes`), `forget` → `Command::Forget` (`crates/phone/src/engine.rs:379::Engine::forget`), `address` → `Command::Address { endpoint }` (`crates/phone/src/engine.rs:383::Engine::address`), `route` → `Command::Route { expected_revision, route }` (`crates/phone/src/engine.rs:391::Engine::route`), `voice` → `Command::Voice { expected_revision, voice }` (`crates/phone/src/engine.rs:402::Engine::voice`), `set`/`apply_settings` → `Command::Set { settings }` (`crates/phone/src/engine.rs:409::Engine::set`), `stop` → `Command::Stop` (`crates/phone/src/engine.rs:413::Engine::stop`). The internal command enum is at `crates/phone/src/engine.rs:137::Command` and the request envelope (command + `mpsc::SyncSender<StatusUpdate>` reply) at `crates/phone/src/engine.rs:159::Request`.

### 2.5 Exported records/enums in `engine.rs`

```rust
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Settings {
    #[uniffi(default)] pub mic: bool,
    #[uniffi(default)] pub playback: bool,
    #[uniffi(default)] pub muted: bool,
    #[uniffi(default = 1.0)] pub playback_gain: f32,
    #[uniffi(default)] pub input: i32,
    #[uniffi(default)] pub source: i32,
    #[uniffi(default)] pub output: i32,
    #[uniffi(default = true)] pub reconnect: bool,
    #[uniffi(default)] pub takeover: Option<u64>,
    #[uniffi(default)] pub raw_supported: bool,
}
```
(`crates/phone/src/engine.rs:17::Settings`; Rust `Default` at `crates/phone/src/engine.rs:40::Settings::default` is mic=false, playback=false, muted=false, playback_gain=1.0, input=0, source=0, output=0, reconnect=true, takeover=None, raw_supported=false. Validation (`crates/phone/src/engine.rs:74::Settings::validate`) requires `playback_gain` finite and in `0.0..=2.0`, `is_capture_source(source)`, `input >= 0`, `output >= 0`, else `Err("invalid gain/device")`.)

```rust
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Enum)]
pub enum SessionState { Idle, Authenticated, Streaming, Reconnecting }
```
(`crates/phone/src/engine.rs:164::SessionState`.)

```rust
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Direction { pub running: bool, pub error: Option<Failure> }
```
(`crates/phone/src/engine.rs:172::Direction`.)

```rust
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
```
(`crates/phone/src/engine.rs:178::Status`. `Status::settled()` zeroes `callback_frames`, `rtt_ms`, `listening_stats`, `transport_drops` for change comparison (`crates/phone/src/engine.rs:201::Status::settled`).)

```rust
#[derive(Clone, Debug, uniffi::Record)]
pub struct StatusUpdate { pub version: u64, pub status: Status }
```
(`crates/phone/src/engine.rs:214::StatusUpdate`.)

### 2.6 `Failure` — the FFI error type (`failure.rs`)

```rust
#[derive(Clone, Debug, PartialEq, uniffi::Error)]
pub enum Failure {
    Cancelled, ConnectTimeout, ControlTimeout, AudioDiscontinuity, ConnectionLost,
    Revoked, Moved, Refused,
    ComputerRefused { reason: Code },
    UnexpectedReply, ProtocolMismatch, IdentityChanged,
    InUse { owner: Option<String> },
    OutputsChanged, NotConnected, AudioUnavailable, AudioDeviceDisconnected,
    RouteDisconnected, PairingUnavailable, PairingDeclined, PairingFull,
    PromptUnavailable,
    Internal { detail: String },
}
```
(`crates/phone/src/failure.rs:5::Failure`, one variant per line 7–36.) `Display` prints `detail` for `Internal` and the debug name otherwise (`crates/phone/src/failure.rs:39::Failure::fmt`). Mapping from transport errors happens only in `Failure::of` (`crates/phone/src/failure.rs:54::Failure::of`): an existing `Failure` anywhere in the source chain is cloned through (`crates/phone/src/failure.rs:56::Failure::of`); Quinn `ApplicationClosed` with `close::FORGOTTEN` → `Revoked` and `close::MOVED` → `Moved` (`crates/phone/src/failure.rs:61::Failure::of`); all other Quinn connection-closed variants → `ConnectionLost` (`crates/phone/src/failure.rs:71::Failure::of`); any other Quinn error → `Internal { detail }` (`crates/phone/src/failure.rs:76::Failure::of`); `tokio::time::error::Elapsed` anywhere in the chain → `ControlTimeout` (`crates/phone/src/failure.rs:81::Failure::of`); everything else → `Internal { detail: error.to_string() }` (`crates/phone/src/failure.rs:84::Failure::of`). The chain walk is `cause` (`crates/phone/src/failure.rs:50::cause`). Tests pin the FORGOTTEN/MOVED/other mapping (`crates/phone/src/failure.rs:94::tests::transport_errors_become_codes_and_the_rest_keeps_its_detail`).

### 2.7 `helpers.rs` exports

Records/enums (field-for-field):

- `Link { None, Usb, Tethered, Wifi }` (`crates/phone/src/helpers.rs:9::Link`).
- `Subnet { address: u32, prefix: u8 }` (`crates/phone/src/helpers.rs:17::Subnet`).
- `Computer { name: String, fingerprint: String, endpoint: String, endpoints: Vec<String>, version: String }` (`crates/phone/src/helpers.rs:23::Computer`). Its `compatible()` / `newer()` methods (`crates/phone/src/helpers.rs:32::Computer::compatible`) are plain Rust impls with **no** `#[uniffi::export]`; Kotlin has its own compatibility logic (subagent 2 owns `NearbyDiscovery.kt`, where `PROTOCOL_VERSION` is defined at `android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:16::PROTOCOL_VERSION`).
- `VoiceEdit { Suppression(Suppression), Level(i8), HighPass(bool), VoiceGate(bool), AutoLeveling(bool), Eq { band: u8, gain: i8 } }` (`crates/phone/src/helpers.rs:44::VoiceEdit`).
- `VoiceField { Suppression, Level, HighPass, VoiceGate, AutoLeveling, EqLow, EqMid, EqHigh }` (`crates/phone/src/helpers.rs:54::VoiceField`).
- `VoiceDraft { suppression: Suppression, level_db: i8, high_pass: bool, voice_gate: bool, auto_leveling: bool, eq: Vec<i8> }` (`crates/phone/src/helpers.rs:66::VoiceDraft`). Note `eq` is an unconstrained `Vec<i8>` at the FFI boundary (unlike the length-3-checked `EqualizerGains` in §2.1); accessors index it unchecked — see Issue M-1.
- `VoiceRebase { draft: VoiceDraft, pending: Vec<VoiceField> }` (`crates/phone/src/helpers.rs:76::VoiceRebase`).

Exported functions, verbatim:

```rust
#[uniffi::export]
pub fn prefer_endpoints(endpoints: Vec<String>, subnets: Vec<Subnet>) -> Vec<String>
```
(`crates/phone/src/helpers.rs:118::prefer_endpoints`; stable-sorts endpoints whose subnet contains them first, then `dedup`, `crates/phone/src/helpers.rs:120::prefer_endpoints`.)

```rust
#[uniffi::export]
pub fn classify_link(subnets: Option<Vec<Subnet>>, endpoint: Option<String>) -> Link
```
(`crates/phone/src/helpers.rs:132::classify_link`; `None` subnets → `Link::None`, empty subnets → `Link::Wifi`, endpoint inside any subnet → `Link::Usb`, else `Link::Tethered`, `crates/phone/src/helpers.rs:134::classify_link`.)

```rust
#[uniffi::export]
pub fn voice_from_settings(settings: &VoiceSettings) -> VoiceDraft
```
(`crates/phone/src/helpers.rs:155::voice_from_settings`; clamps each EQ band to `-12..=12`, `crates/phone/src/helpers.rs:163::voice_from_settings`.)

```rust
#[uniffi::export]
pub fn voice_to_settings(draft: VoiceDraft) -> VoiceSettings
```
(`crates/phone/src/helpers.rs:171::voice_to_settings`; builds `eq_db: [draft.eq[0], draft.eq[1], draft.eq[2]]` at `crates/phone/src/helpers.rs:181::voice_to_settings` — panics if `draft.eq.len() < 3`.)

```rust
#[uniffi::export]
pub fn voice_rebase(actual: VoiceSettings, draft: VoiceDraft, dirty: Vec<VoiceField>) -> VoiceRebase
```
(`crates/phone/src/helpers.rs:185::voice_rebase`; indexes `draft.eq[band]` unconditionally for bands 0..3 at `crates/phone/src/helpers.rs:215::voice_rebase` — panics if `draft.eq.len() < 3`.)

```rust
#[uniffi::export]
pub fn voice_apply_edit(draft: VoiceDraft, edit: VoiceEdit) -> VoiceDraft
```
(`crates/phone/src/helpers.rs:252::voice_apply_edit`; `Level` clamps to `3..=100` at `crates/phone/src/helpers.rs:257::voice_apply_edit`, EQ band is `band as usize % 3` at `crates/phone/src/helpers.rs:262::voice_apply_edit` and indexes `draft.eq[band]` at `crates/phone/src/helpers.rs:263::voice_apply_edit` — panics if `draft.eq` is shorter than the computed band index + 1.)

### 2.8 Audio records exported from `audio.rs`

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq, uniffi::Record)]
pub struct AudioInfo {
    pub input_rate: i32, pub output_rate: i32,
    pub input_exclusive: i32, pub output_exclusive: i32,
    pub input_low_latency: i32, pub output_low_latency: i32,
    pub input_buffer: i32, pub output_buffer: i32,
    pub input_xruns: i32, pub output_xruns: i32,
    pub error: i32, pub source: i32,
}
```
(`crates/phone/src/audio.rs:169::AudioInfo`; `error` bit 0 = input failed/moved, bit 1 = output, per `crates/phone/src/audio.rs:181::AudioInfo`.)

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq, uniffi::Record)]
pub struct ListeningStats { pub buffer_ms: f64, pub late: u64, pub concealed: u64 }
```
(`crates/phone/src/audio.rs:187::ListeningStats`.)

### 2.9 Re-exported identity/pairing surface (definitions outside assigned files)

`lib.rs` re-exports `Identity`, `SavedComputer`, `registry_create`, `registry_forget`, `registry_phone`, `registry_remember`, `registry_saved`, `registry_select`, `registry_selected`, `registry_update_address` (`crates/phone/src/lib.rs:22::pub use identity::Identity`, `crates/phone/src/lib.rs:32::pub use identity::SavedComputer`, `crates/phone/src/lib.rs:33::pub use identity::{registry_create, …}`) and `Pairing`, `PairingState`, `PairingTarget`, `manual_endpoint`, `parse_pairing_uri` (`crates/phone/src/lib.rs:41::pub use pairing::{Pairing, …}`). Their definitions live in `crates/phone/src/identity.rs` / `pairing.rs`, owned by other subagents; this document only records the Kotlin call sites in §10. [cross-ref]

### 2.10 Callback objects across the boundary

There are **no UniFFI callback-interface traits** in the assigned Rust files: no `#[uniffi::export(callback_interface)]`, no Rust trait with a Kotlin implementation, and no Kotlin interface implemented in Rust appear in `crates/phone/src/lib.rs`, `engine.rs`, `helpers.rs`, `failure.rs`, or `audio.rs`. Status flows Kotlin-ward only by polling: `Engine::changes` blocks on a condvar (`crates/phone/src/engine.rs:298::Engine::changes`) and `SessionViewModel::statusLoop` loops on it (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:540::statusLoop`). The only function-pointer callbacks in the assigned code are the C ABI realtime callbacks (`capture`/`render`/`fault`) between the Oboe adapter and Rust (§5, §7), which never cross into Kotlin.

## 3. Boundary mechanics: copying, threading, errors, panics

- **Copying.** UniFFI records cross by value through JNA on every call: `Settings` is passed by value into `set` (`crates/phone/src/engine.rs:408::Engine::set`); every `StatusUpdate` reply is a fresh clone — `changes` clones the stored status (`crates/phone/src/engine.rs:309::Engine::changes`), the supervisor stores a clone into `Published` (`crates/phone/src/engine.rs:258::Published::offer`) and sends another clone on the request reply channel (`crates/phone/src/engine.rs:1807::run`). Identity byte arrays (`desktop`, `certificate`, `private_key` inside `Identity`) cross as copies on `Engine::new` (`crates/phone/src/engine.rs:281::Engine::new`); Kotlin round-trips them as `ByteArray` via `registryPhone`/`registryCreate` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:153::SessionViewModel::bootstrap`, `android/app/src/test/java/audio/omamic/NativeBridgeTest.kt:26::NativeBridgeTest::theEngineAnswersWithTypedStatus`). Inside Rust, datagram bytes are copied once into the fixed `Packet.data: [u8; MAX_DATAGRAM]` (`crates/phone/src/audio.rs:252::Audio::push_packet`) and encoded packets are copied into `Outbox.packet: [u8; MAX_DATAGRAM]` (`crates/phone/src/engine.rs:639::Outbox`). No pinned/shared buffers cross the UniFFI boundary in the assigned code.
- **Which threads call across.** `Engine::changes` is called only from `Dispatchers.IO` in production (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:544::statusLoop`), but every other `Engine` method is called from `viewModelScope` coroutines launched **without** a dispatcher argument (Main by default) — see Issue C-2 for the exact call sites (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:131::onServiceMute`, `:322::connect`, `:328::refreshRoutes`, `:334::route`, `:430::applyGains`, `:440::stop`, `:456::authorize`, `:474::refreshReadings`). The two correctly-dispatched exceptions are the pairing state loop (`Dispatchers.IO`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:240::SessionViewModel::pair`) and `voiceEdit` (`Dispatchers.IO`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:416::voiceEdit`). `Engine` construction itself is synchronous on the caller's thread (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:319::connect`, reached synchronously from `ensureEngine` at `android/app/src/main/java/audio/omamic/SessionViewModel.kt:482::ensureEngine`).
- **Request/reply mechanics.** `Engine::request` (`crates/phone/src/engine.rs:460::Engine::request`) creates `mpsc::sync_channel(1)` (`crates/phone/src/engine.rs:464::Engine::request`), locks `tx`, clones the sender, `try_send`s into the supervisor channel whose capacity is **2** (`crates/phone/src/engine.rs:423::Engine::start`), then blocks the calling thread in `recv_timeout(Duration::from_secs(30))` (`crates/phone/src/engine.rs:476::Engine::request`), mapping timeout to `Failure::ControlTimeout` (`crates/phone/src/engine.rs:477::Engine::request`). A full channel or a closed engine both map to the identical `Failure::Internal { detail: "engine closed" }` (`crates/phone/src/engine.rs:461::Engine::request`, `crates/phone/src/engine.rs:474::Engine::request`) — congestion is indistinguishable from shutdown at the Kotlin side (Issue M-2).
- **`changes` mechanics.** `Engine::changes(seen)` (`crates/phone/src/engine.rs:298::Engine::changes`) locks `Published.latest`, returns `Internal("engine closed")` if `closed` (`crates/phone/src/engine.rs:301::Engine::changes`), returns immediately if `version > seen` (`crates/phone/src/engine.rs:306::Engine::changes`), else parks on the condvar (`crates/phone/src/engine.rs:314::Engine::changes`). `Published::offer` (`crates/phone/src/engine.rs:248::Published::offer`) increments `version` and `notify_all`s only when the *settled* status differs (§2.5). `Published::close` sets `closed` and notifies all (`crates/phone/src/engine.rs:263::Published::close`).
- **Error policy.** Exported Rust functions return `Result<_, Failure>`; UniFFI surfaces `Failure` as the generated Kotlin `Failure` exception type. The bridge invariant is pinned by `NativeBridgeTest::aRustFailureArrivesAsItsKotlinException`, which asserts a `Failure.Internal` Kotlin exception from `Pairing(...).close()` (`android/app/src/test/java/audio/omamic/NativeBridgeTest.kt:67::NativeBridgeTest::aRustFailureArrivesAsItsKotlinException`). Non-command calls that cannot fail in Rust (`cancel`, `shutdown`, `microphone_level`, `capture_drops`) have no error channel at all.
- **Panic policy.** There is **no `catch_unwind` anywhere in the assigned Rust sources** (grep over `crates/phone/src` finds none; the only `abort` hits are tokio listener aborts in the unassigned `pairing.rs`). Android installs a logging panic hook: `log_panics` (`crates/phone/src/android/mod.rs:164::log_panics`) replaces the hook once (`Once`, `crates/phone/src/android/mod.rs:166::log_panics`), writes `info.to_string()` via `__android_log_write(6, "OmamicNative", …)` (`crates/phone/src/android/mod.rs:179::log_panics`, priority 6 = INFO), then chains to the previous hook (`crates/phone/src/android/mod.rs:181::log_panics`). The hook logs; it does not stop unwinding. Whether the UniFFI 0.32.2 generated wrapper (`Cargo.toml:30::uniffi`) catches panics cannot be verified from the repo because the generated Kotlin/scaffolding is build output, not source (`android/app/build.gradle.kts:368::androidComponents::onVariants`). [UNVERIFIED / AMBIGUOUS] — see Issue M-1 for the reachable panic sites inside exported functions.

## 4. Engine lifecycle

### 4.1 Construction (`Engine::start`)

`Engine::new(identity)` (`crates/phone/src/engine.rs:281::Engine::new`) → `Self::start(identity)` (`crates/phone/src/engine.rs:282::Engine::new`), mapping any startup error through `Failure::of` (`crates/phone/src/engine.rs:284::Engine::new`). `Engine::start` (`crates/phone/src/engine.rs:418::Engine::start`) does, in order:

1. `crate::platform::log_panics()` (`crates/phone/src/engine.rs:419::Engine::start`).
2. Builds a **current-thread** tokio runtime with `enable_all()` (`crates/phone/src/engine.rs:420::Engine::start`).
3. Creates the supervisor channel with capacity **2** (`crates/phone/src/engine.rs:423::Engine::start`).
4. Spawns one OS thread named `"omamic-engine"` with stack size `4 * 1024 * 1024` (`crates/phone/src/engine.rs:430::Engine::start`); that thread first calls `raise_thread_priority()` (`crates/phone/src/engine.rs:434::Engine::start`), which on Android executes `setpriority(PRIO_PROCESS, gettid(), -16)` (`crates/phone/src/android/mod.rs:186::raise_thread_priority`) — nice −16 for the engine thread only.
5. The thread runs `runtime.block_on(run(…))` (`crates/phone/src/engine.rs:442::Engine::start`) under a `ClosePublished` drop guard that closes `Published` when the thread exits (`crates/phone/src/engine.rs:435::Engine::start`).

No other named threads are spawned by the engine itself. The only additional engine-owned thread pool is tokio's blocking pool, used once: audio device opening runs in `tokio::task::spawn_blocking` (`crates/phone/src/engine.rs:987::Connected::apply`) so Oboe `openStream` blocking does not stall the supervisor thread.

### 4.2 Supervisor loop (`run`)

`run` (`crates/phone/src/engine.rs:1779::run`) builds a `Supervisor` (`crates/phone/src/engine.rs:1786::run`), creates the observe interval at `OBSERVE_PERIOD = 1s` (`crates/phone/src/engine.rs:676::OBSERVE_PERIOD`, `crates/phone/src/engine.rs:1787::run`) with `MissedTickBehavior::Delay` (`crates/phone/src/engine.rs:1788::run`), publishes the initial status (`crates/phone/src/engine.rs:1789::run`), then loops on `Supervisor::next` (`crates/phone/src/engine.rs:1791::run`). `next` (`crates/phone/src/engine.rs:1398::Supervisor::next`) is a biased `tokio::select!` over: cancel notification, request channel, handoff connect future, connected-connection events, retry timer, and the 1 s observe tick (observe armed only when connected, not owned, and no handoff in flight, `crates/phone/src/engine.rs:1407::Supervisor::next`).

Per loop iteration after event handling, `run` also: drains `capture_lost` → `stop_listening` (`crates/phone/src/engine.rs:1815::run`), drains `mic_lost` → `stop_microphone` (`crates/phone/src/engine.rs:1821::run`), calls `check_audio_devices` (`crates/phone/src/engine.rs:1827::run`), and re-offers status (`crates/phone/src/engine.rs:1828::run`). Request replies carry the post-command status snapshot (`crates/phone/src/engine.rs:1805::run`).

Command dispatch (`Supervisor::command`, `crates/phone/src/engine.rs:1448::Supervisor::command`) semantics relevant to Android lifecycle:

- `Status` — no-op, reply is current status (`crates/phone/src/engine.rs:1450::Supervisor::command`).
- `Connect` — sets recovery `Automatic`, connects only if not already connected (`crates/phone/src/engine.rs:1461::Supervisor::command`).
- `Forget` — stops wanting audio, best-effort `Unpair` RPC, drops connection (`crates/phone/src/engine.rs:1474::Supervisor::command`).
- `Stop` — stops wanting audio; on release RPC failure the connection is dropped anyway (`crates/phone/src/engine.rs:1502::Supervisor::command`).
- `Disconnect` — stops wanting audio and drops the connection with no RPC (`crates/phone/src/engine.rs:1513::Supervisor::command`).
- `Set` — the only cancellable command: raced against the cancel notification (`crates/phone/src/engine.rs:1562::Supervisor::set`); cancellation calls `shut_down()` which clears desired audio and connection and forces `Recovery::Manual` (`crates/phone/src/engine.rs:1443::Supervisor::shut_down`).

### 4.3 Shutdown and drop

`Engine::cancel` (`crates/phone/src/engine.rs:288::Engine::cancel`) sets the atomic and notifies — callable from any thread including mid-command, per its doc comment (`crates/phone/src/engine.rs:287::Engine::cancel`). `Engine::shutdown` (`crates/phone/src/engine.rs:324::Engine::shutdown`): cancel → close `Published` → take and drop `tx` → skip join if called on the worker thread itself (`crates/phone/src/engine.rs:329::Engine::shutdown`), else take and join the worker (`crates/phone/src/engine.rs:334::Engine::shutdown`). `Drop for Engine` (`crates/phone/src/engine.rs:480::Engine::drop`) repeats the same sequence (cancel, close, drop tx, join unless current thread is the worker, `crates/phone/src/engine.rs:487::Engine::drop`). The Kotlin production code **never calls `shutdown()`** — the only call in the Android tree is the test (`android/app/src/test/java/audio/omamic/NativeBridgeTest.kt:51::NativeBridgeTest::aStatusChangeReachesAWaitingReaderAndShutdownReleasesIt`), and `SessionViewModel::onCleared` does not touch the engine (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:139::SessionViewModel::onCleared`). See Issue M-4.

### 4.4 Reconnect ownership (Rust supervisor)

- Connection loss: `Supervisor::lost` (`crates/phone/src/engine.rs:1348::Supervisor::lost`) computes `Recovery::after(error, retry_anyway)` (FORGOTTEN/`PairAgain`, retryable-or-anyway/`Automatic`, else `Manual`, `crates/phone/src/engine.rs:1263::Recovery::after`) and schedules an automatic retry only if recovery is `Automatic`, `desired.reconnect` is true, and audio is wanted (`crates/phone/src/engine.rs:1352::Supervisor::lost`). First retry is scheduled 500 ms out (`crates/phone/src/engine.rs:1334::Supervisor::retry_soon`).
- Backoff: attempt capped at 5, delay `(500 << attempt).min(15000) + (random u16 % 250) ms` (`crates/phone/src/engine.rs:1770::Supervisor::reconnect`).
- Audio-device recovery budget: in `connection_failed`, an `AudioDiscontinuity` is retried in place by clearing media and re-applying desired settings at most **3 times per 10 s** (`crates/phone/src/engine.rs:1659::Supervisor::connection_failed`); after that it falls through to full loss/reconnect.
- Deliberate closes: `close::MOVED`/`close::FORGOTTEN` stop wanting audio (`crates/phone/src/engine.rs:1678::Supervisor::connection_failed`); FORGOTTEN forces `PairAgain` (`crates/phone/src/engine.rs:1687::Supervisor::connection_failed`); MOVED additionally re-connects as a passive observer (`crates/phone/src/engine.rs:1690::Supervisor::connection_failed`).
- Endpoint handoff: `Supervisor::address` (`crates/phone/src/engine.rs:1522::Supervisor::address`) ignores unreachable endpoints (`pairing::reachable`, `crates/phone/src/engine.rs:1523::Supervisor::address`), stores the new endpoint in identity, and if the live connection is elsewhere spawns a replacement connect future kept in `self.handoff` (`crates/phone/src/engine.rs:1541::Supervisor::address`) while the old connection keeps serving events. `handed_off` (`crates/phone/src/engine.rs:1628::Supervisor::handed_off`) swaps only on success and re-applies desired settings on the replacement (`crates/phone/src/engine.rs:1648::Supervisor::handed_off`). This whole path is unreachable from Kotlin today — Issue H-4.
- Ownership observation: while connected but not owning, `observe` (`crates/phone/src/engine.rs:1700::Supervisor::observe`) issues `GetOwnership` every 1 s with a 1 s RPC budget, discarding failures (`crates/phone/src/engine.rs:1704::Supervisor::observe`).

### 4.5 Kotlin-side lifecycle state machine (engine-facing parts only)

- `SessionViewModel` holds `engine: Engine?` and `pairing: Pairing?` as plain mutable fields with no synchronization (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:70::SessionViewModel`), plus two `@Volatile` statics `instance` and `service` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:57::SessionViewModel` companion).
- `connect()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:315::SessionViewModel::connect`): returns early if no stored identity bytes; builds `registryPhone(stored)` identity; if `engine == null`, constructs `Engine(identity)` **on the calling thread** and starts a fresh `statusLoop` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:318::SessionViewModel::connect`); then launches `engine?.connect()` on `viewModelScope` (Main) and applies the returned status (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:322::SessionViewModel::connect`).
- `ensureEngine()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:482::SessionViewModel::ensureEngine`) is just `if (engine == null) connect()`.
- `statusLoop(engine)` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:540::SessionViewModel::statusLoop`): loops `withContext(Dispatchers.IO) { engine.changes(seen) }`, advances `seen`, calls `applyStatus`. Any `Exception` from `changes` **breaks the loop permanently** — no restart, no log (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:544::SessionViewModel::statusLoop`). This is the loop the bridge test exercises with a raw thread (`android/app/src/test/java/audio/omamic/NativeBridgeTest.kt:48::NativeBridgeTest::aStatusChangeReachesAWaitingReaderAndShutdownReleasesIt`).
- `applyStatus(status)` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:491::SessionViewModel::applyStatus`) is the single funnel that mirrors Rust status into the service shell: it copies `status.desired` into `_view.settings` first (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:496::SessionViewModel::applyStatus`), then (a) holds locks via `service?.holdLocks()` if mic/listening running or state is `RECONNECTING`, else `service?.releaseLocks()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:526::SessionViewModel::applyStatus`); (b) reposts the notification via `service?.notify(...)` when either direction is desired (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:531::SessionViewModel::applyStatus`); (c) has a stop branch that can never fire (Issue H-3). All three service calls go through the instance field `service`, which is never assigned in production (Issue C-1).
- Start path: `authorize(settings)` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:446::SessionViewModel::authorize`) — if an explicit settings object has both directions off, it records prefs and applies gains without starting the service (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:448::SessionViewModel::authorize`); otherwise it calls `ensureEngine()`, launches `engine?.applySettings(next)` on Main, and then unconditionally calls `serviceStart(next)` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:459::SessionViewModel::authorize`). `serviceStart` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:486::SessionViewModel::serviceStart`) sends `Intent(app, SessionService).action=START` with `settings.toBundle()` via `startForegroundService` on API ≥ 26 (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:488::SessionViewModel::serviceStart`).
- Stop path: `stop()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:436::SessionViewModel::stop`) builds `mic=false, playback=false, muted=false`, updates `_view`, and launches `ensureEngine()` + `engine?.applySettings(stopped)` on Main. Note `ensureEngine()` on this path **constructs an Engine and connects** if none exists, just to apply the stopped settings (Issue M-9).
- Mute toggle from the notification: `onServiceMute()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:126::SessionViewModel::onServiceMute`) flips `muted` in `_view.settings` and fire-and-forget launches `engine?.applySettings(...)` on Main, swallowing failures (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:131::SessionViewModel::onServiceMute`).
- `edit(settings)` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:423::SessionViewModel::edit`) updates `_view` and persists `source/playbackGain/reconnect` on IO; it does not call the engine. `applyGains()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:428::SessionViewModel::applyGains`) is the separate path that pushes `_view.settings` into the engine.
- Pair/select/forget engine-adjacent calls: `pair` cancels any previous `Pairing` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:231::SessionViewModel::pair`), constructs `Pairing(identity, endpoint, fingerprint, name, trusted)` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:234::SessionViewModel::pair`), polls `nextState(seen)` on `Dispatchers.IO` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:243::SessionViewModel::pair`), auto-confirms when `trusted` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:254::SessionViewModel::pair`), and on `Accepted` persists via `registryRemember` then calls `connect()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:264::SessionViewModel::pair`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:281::SessionViewModel::pair`). `confirmPair()` calls `pairing?.confirm()` synchronously on the caller's thread (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:302::SessionViewModel::confirmPair`); what `Pairing::confirm` blocks on is defined in the unassigned `pairing.rs`. [UNVERIFIED / AMBIGUOUS] `select()` persists via `registrySelect` then calls `connect()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:307::SessionViewModel::select`). `forget()` persists via `registryForget` and clears `_view` selection/pairing/directions but makes **no engine call** (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:463::SessionViewModel::forget`) — a live engine keeps its old identity endpoint until the next `connect()`/`applySettings` connects elsewhere (contrast `Supervisor::command Forget`, `crates/phone/src/engine.rs:1474::Supervisor::command`, which is never invoked from Kotlin; grep finds no `engine?.forget()` call in `SessionViewModel.kt`).
- `onCleared()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:139::SessionViewModel::onCleared`) cancels `usbScope`, quits the NSD thread, and nulls the `PermissionGate` callbacks. It does **not** call `engine?.shutdown()`/`cancel()`, does not cancel `pairing`, does not clear the `instance` static, and does not unregister the USB broadcast receiver registered in `init` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:111::SessionViewModel::init`).

## 5. Audio capture (Android device path)

### 5.1 Oboe stream construction — verbatim builder settings

There is exactly one stream-builder site, a lambda `make(isInput, id, s)` in `omamic::open` (`crates/phone/src/android/oboe_adapter.cpp:105::omamic::open`). For **both** directions it sets, in order:

| Setting | Value | Citation |
|---|---|---|
| Direction | `Input` or `Output` | `crates/phone/src/android/oboe_adapter.cpp:111::omamic::open::make` |
| Performance mode | `oboe::PerformanceMode::LowLatency` | `crates/phone/src/android/oboe_adapter.cpp:112::omamic::open::make` |
| Sharing mode | `Exclusive`, falling back to `Shared` on open failure | `crates/phone/src/android/oboe_adapter.cpp:113::omamic::open::make`, `crates/phone/src/android/oboe_adapter.cpp:134::omamic::open::make` |
| Format | `oboe::AudioFormat::Float` | `crates/phone/src/android/oboe_adapter.cpp:114::omamic::open::make` |
| Channel count | 1 (input) / 2 (output) | `crates/phone/src/android/oboe_adapter.cpp:115::omamic::open::make` |
| Device id | caller-supplied `id`, via `setDeviceId(id)` | `crates/phone/src/android/oboe_adapter.cpp:116::omamic::open::make` |
| Input preset | `static_cast<oboe::InputPreset>(source)` — set unconditionally, including on the output builder | `crates/phone/src/android/oboe_adapter.cpp:117::omamic::open::make` |
| Usage | `oboe::Usage::Media` (both streams) | `crates/phone/src/android/oboe_adapter.cpp:118::omamic::open::make` |
| Content type | `oboe::ContentType::Music` (both streams) | `crates/phone/src/android/oboe_adapter.cpp:119::omamic::open::make` |
| Error callback | `events` (`AudioStreamErrorCallback` + `AudioStreamRoutingCallback`) | `crates/phone/src/android/oboe_adapter.cpp:120::omamic::open::make` |
| Routing callback | same `events` object | `crates/phone/src/android/oboe_adapter.cpp:121::omamic::open::make` |
| Data callback | `this` unless (input && playback), i.e. duplex input relies on `FullDuplexStream` | `crates/phone/src/android/oboe_adapter.cpp:125::omamic::open` |
| Buffer capacity (input, duplex only) | `output->getBufferCapacityInFrames() * 2` | `crates/phone/src/android/oboe_adapter.cpp:127::omamic::open` |
| Sample rate | unset first (native rate); if `!= 48000`, close and reopen with `setSampleRate(48000)` + `SampleRateConversionQuality::Medium` | `crates/phone/src/android/oboe_adapter.cpp:142::omamic::open::make`, `crates/phone/src/android/oboe_adapter.cpp:145::omamic::open::make` |
| API/backend | never forced; comment states Oboe picks AAudio/OpenSL ES | `crates/phone/src/android/oboe_adapter.cpp:110::omamic::open::make` |
| Frames-per-data-callback | **never set** (no `setFramesPerDataCallback` call in the file) | absence: `crates/phone/src/android/oboe_adapter.cpp:108::omamic::open::make` builder block |

Open order is output first, then input (`crates/phone/src/android/oboe_adapter.cpp:158::omamic::open`), then `setSharedInputStream`/`setSharedOutputStream` when both exist (`crates/phone/src/android/oboe_adapter.cpp:168::omamic::open`). After opening, the stream is rejected with `ErrorInvalidFormat` unless rate == 48000, format == Float, channels match (1 in / 2 out), and (`id == 0` or the opened device id equals the requested id) (`crates/phone/src/android/oboe_adapter.cpp:151::omamic::open::make`). The C ABI is declared in `crates/phone/src/android/oboe_adapter.h:16::omamic_audio_open` with the exact signature `omamic *omamic_audio_open(void *bridge, bool mic, bool playback, int input, int output, int source, OmamicCapture capture, OmamicRender render, OmamicFault fault)` and implemented at `crates/phone/src/android/oboe_adapter.cpp:187::omamic_audio_open`.

### 5.2 Capture source selection (Rust policy feeding `setInputPreset`)

- `Settings.source` must pass `is_capture_source` ∈ {0,1,5,6,7,9,10} or validation fails (`crates/phone/src/engine.rs:59::is_capture_source`, `crates/phone/src/engine.rs:78::Settings::validate`). 0 means "engine chooses" (`crates/phone/src/engine.rs:56::is_capture_source`).
- `capture_source` (`crates/phone/src/engine.rs:87::capture_source`): explicit non-zero source wins; source 0 resolves to **9** when `raw_supported` is true, else **6**.
- `capture_sources` (`crates/phone/src/engine.rs:94::capture_sources`): for source 0 the fallback chain is `[9, 6, 1]` (raw) or `[6, 1]`; for an explicit source the chain is just `[source]`. Fallbacks are attempted in `open_audio` only while opening keeps failing (`crates/phone/src/engine.rs:1075::Connected::open_audio`).
- `raw_supported` is a `Settings` flag defaulting false (`crates/phone/src/engine.rs:37::Settings`) that no assigned Kotlin code ever sets true: the only Kotlin references are the bundle round-trip keys (`android/app/src/main/java/audio/omamic/Preferences.kt:27::Settings.toBundle`, `android/app/src/main/java/audio/omamic/Preferences.kt:42::settingsFrom`). With the assigned Kotlin as written, source 0 always resolves to 6 first. [UNVERIFIED / AMBIGUOUS] whether any out-of-scope Kotlin sets it — grep over `android/app/src/main/java/audio/omamic` finds only those two bundle sites.
- The resolved source handed to Oboe is `capture_source(desired)` at `crates/phone/src/engine.rs:1073::Connected::open_audio`, passed as `Audio::open(mic, playback, input, output, source)` (`crates/phone/src/engine.rs:1070::Connected::open_audio`), then into `Device::open(bridge, mic, playback, input, output, source)` (`crates/phone/src/audio.rs:213::Audio::open`) and the C entry (`crates/phone/src/android/mod.rs:98::Device::open`). The actually-opened preset is read back into `AudioInfo.source` via `getInputPreset()` (`crates/phone/src/android/oboe_adapter.cpp:214::omamic_audio_info`).

### 5.3 Echo cancellation / noise suppression / AGC — absent

No Android media effects are created or attached anywhere in the assigned code: there is no `AcousticEchoCanceler`, `NoiseSuppressor`, `AutomaticGainControl`, `android.media.audiofx` import, or audio-session-id plumbing in `SessionService.kt`, `SessionViewModel.kt`, `MainActivity.kt`, `oboe_adapter.cpp`, or `audio.rs` (grep over `android/` for those symbols returns zero hits). The Oboe builder in §5.1 sets no effect-related option. Whatever echo/noise handling occurs is therefore: (a) the hardware/OS path selected by the input preset value in §5.2, and (b) Rust-side DSP owned by subagent 4. A dedicated "Calls and meetings" mode does not exist as a symbol in the assigned files; the closest code-level facts are the preset numbers 6/7 in the allowed set (`crates/phone/src/engine.rs:60::is_capture_source`) and the `Usage::Media`/`ContentType::Music` pair applied even to the input stream (`crates/phone/src/android/oboe_adapter.cpp:118::omamic::open::make`).

### 5.4 No `AudioRecord` path

No `AudioRecord`, `MediaRecorder`, or `AudioTrack` symbol appears in the assigned Kotlin files (grep over `android/` returns zero hits); the only `AudioManager` use in `SessionService.kt` is fetching the system service (`android/app/src/main/java/audio/omamic/SessionService.kt:47::SessionService::onCreate`) to register/unregister the device callback (§8.3). All capture goes through Oboe §5.1.

### 5.5 Callback threading and realtime contract

- Oboe invokes `omamic::onAudioReady` (`crates/phone/src/android/oboe_adapter.cpp:59::omamic::onAudioReady`) on Oboe's callback thread. Input-only and output-only paths call the Rust function pointers directly: `captureCallback(bridge, data, frames)` (`crates/phone/src/android/oboe_adapter.cpp:69::omamic::onAudioReady`), `renderCallback(bridge, data, frames)` (`crates/phone/src/android/oboe_adapter.cpp:76::omamic::onAudioReady`). Duplex goes through `onBothStreamsReady` (`crates/phone/src/android/oboe_adapter.cpp:80::omamic::onBothStreamsReady`), which calls capture, then drains any remainder with a **non-blocking** `input->read(scratch, min(available, 2048), 0)` into a fixed `std::array<float, 2048> scratch` (`crates/phone/src/android/oboe_adapter.cpp:42::omamic`, `crates/phone/src/android/oboe_adapter.cpp:93::omamic::onBothStreamsReady`) and calls capture a second time for the drained samples (`crates/phone/src/android/oboe_adapter.cpp:99::omamic::onBothStreamsReady`), then render (`crates/phone/src/android/oboe_adapter.cpp:102::omamic::onBothStreamsReady`).
- Rust-side contract as written: "no allocation, lock or log" on device threads (`crates/phone/src/audio.rs:320::device callbacks comment`), capture is 48 kHz mono, render is 48 kHz interleaved stereo, one direction's callbacks are serialized and none runs after device drop (`crates/phone/src/audio.rs:321::device callbacks comment`). `omamic_capture` (`crates/phone/src/audio.rs:333::omamic_capture`) pushes into lock-free rtrb rings chunked at `BLOCK = 2048` (`crates/phone/src/audio.rs:13::BLOCK`, `crates/phone/src/audio.rs:343::omamic_capture`), stamps each block with `Instant::now()` (`crates/phone/src/audio.rs:350::omamic_capture`) — a clock read on the realtime thread — and signals the wake listener (`crates/phone/src/audio.rs:354::omamic_capture`). `omamic_fault` (`crates/phone/src/audio.rs:326::omamic_fault`) only signals the wake (`crates/phone/src/audio.rs:329::omamic_fault`); it is invoked from Oboe's error/routing thread via `Events::fault` (`crates/phone/src/android/oboe_adapter.cpp:20::Events::fault`).
- The render callback violates the "nothing is freed on the realtime thread" claim in one path (retired-receiver drop) — Issue M-6.

## 6. Playback / listen-back path

- The output stream uses the **same** builder block as capture (§5.1): `Usage::Media`, `ContentType::Music`, `LowLatency`, `Exclusive`→`Shared` fallback, Float, 2 channels, device id from `Settings.output`, native rate reopened at 48000 with Medium SRC if needed (`crates/phone/src/android/oboe_adapter.cpp:111::omamic::open::make`). There is no separate playback usage (e.g. voice-communication usage) anywhere in the assigned code.
- Initial output buffer is `framesPerBurst * 2` (`crates/phone/src/android/oboe_adapter.cpp:154::omamic::open::make`). Underrun adaptation is `tuneOutput` (`crates/phone/src/android/oboe_adapter.cpp:50::omamic::tuneOutput`): on each new xrun count it grows the buffer by one burst (`getFramesPerBurst`), capped at buffer capacity. It is called only for the output stream at the top of `onAudioReady` (`crates/phone/src/android/oboe_adapter.cpp:66::omamic::onAudioReady`).
- Silence behavior: if the fault bitmask is non-zero, `onAudioReady` zero-fills output frames and returns `Stop` (`crates/phone/src/android/oboe_adapter.cpp:61::omamic::onAudioReady`). If Rust has silenced the bridge (`active == false`), `omamic_render` zero-fills and returns (`crates/phone/src/audio.rs:366::omamic_render`). `Audio::silence()` (`crates/phone/src/audio.rs:229::Audio::silence`) is invoked by the engine on fault (`crates/phone/src/engine.rs:570::Media::handoffs`) and on `Audio` drop (`crates/phone/src/audio.rs:286::Audio::drop`).
- Routing: explicit device ids only. `Settings.input` / `Settings.output` default 0 = system default (`crates/phone/src/engine.rs:47::Settings::default`), must be ≥ 0 (`crates/phone/src/engine.rs:79::Settings::validate`), and are passed positionally to `setDeviceId` (`crates/phone/src/android/oboe_adapter.cpp:116::omamic::open::make`). Route changes are detected by the routing callback only after `armed` is set at start (`crates/phone/src/android/oboe_adapter.cpp:196::omamic_audio_start`): `onRoutingChanged` faults when armed and (device count ≠ 1, or expected id nonzero and mismatched) (`crates/phone/src/android/oboe_adapter.cpp:28::Events::onRoutingChanged`). Fault bits feed `AudioInfo.error` bit 1 for output (`crates/phone/src/audio.rs:181::AudioInfo`) and engine recovery (§7.3).
- **AudioManager mode / SCO / communication device: absent.** No `MODE_IN_COMMUNICATION`, `setCommunicationDevice`, `startBluetoothSco`/`stopBluetoothSco`, `isSpeakerphoneOn`, or `setSpeakerphoneOn` call exists in the assigned Android code (grep over `android/` returns zero hits). `SessionService` never touches `AudioManager` beyond the device callback (§8.3). Bluetooth/wired/speaker selection is therefore entirely: (a) the explicit device id in `Settings`, else OS default routing for a `Usage::Media` stream; (b) the fault-and-reopen recovery in §7.3. There is no code that leaves an audio mode set after a session, because no mode is ever set. [absence evidence: grep]
- **Audio focus: absent.** No `requestAudioFocus`/`abandonAudioFocus` call exists in the assigned Android code (grep over `android/` returns zero hits), and the manifest declares no focus-related permission beyond the list in §8.1 (`android/app/src/main/AndroidManifest.xml:3::uses-permission` block). See Issue M-8.

## 7. Rust-side audio glue (`audio.rs`) and device open/recovery

### 7.1 Ring buffers and bridge layout

`Bridge::try_new` (`crates/phone/src/audio.rs:127::Bridge::try_new`) allocates, in samples/entries:

- Capture samples ring: `CAPTURE_SAMPLES = 200 * 48000 / 1000 = 9600` (`crates/phone/src/audio.rs:17::CAPTURE_MS`, `crates/phone/src/audio.rs:18::CAPTURE_SAMPLES`, ring at `crates/phone/src/audio.rs:128::Bridge::try_new`).
- Capture block-metadata ring: capacity `CAPTURE_MS = 200` blocks (`crates/phone/src/audio.rs:129::Bridge::try_new`).
- Playback packet ring: `PACKETS = 32` entries of `[u8; MAX_DATAGRAM]` (`crates/phone/src/audio.rs:14::PACKETS`, `crates/phone/src/audio.rs:130::Bridge::try_new`).
- Receiver install ring: capacity 4 (`crates/phone/src/audio.rs:131::Bridge::try_new`).
- Retired receiver ring: capacity 4 (`crates/phone/src/audio.rs:132::Bridge::try_new`).

`Bridge` (`crates/phone/src/audio.rs:88::Bridge`) holds capture/render state behind `UnsafeCell`s (`crates/phone/src/audio.rs:89::Bridge`), a `Wake`, origin instant, and atomics for active/gain/callback_frames/late/concealed/buffer_us/dropped_packets. The code asserts thread-safety by fiat: `unsafe impl Send for Audio` (`crates/phone/src/audio.rs:294::Audio`), `Send`+`Sync` for `Bridge` (`crates/phone/src/audio.rs:297::Bridge`, `crates/phone/src/audio.rs:299::Bridge`) with comments claiming serialized callbacks or single-owner access (`crates/phone/src/audio.rs:295::Bridge Send comment`). `Audio` drops `device` before `bridge` by field order so closing the device joins callbacks while the bridge is still alive (`crates/phone/src/audio.rs:194::Audio`, `crates/phone/src/audio.rs:196::Audio::device`).

### 7.2 Open / start / fault surface

- `Audio::open(mic, playback, input, output, source)` (`crates/phone/src/audio.rs:202::Audio::open`) builds the bridge, takes a stable heap pointer (`crates/phone/src/audio.rs:211::Audio::open`), and calls `Device::open` with the three C callbacks from `audio::callbacks()` (`crates/phone/src/audio.rs:312::callbacks` → `omamic_capture`/`omamic_render`/`omamic_fault`, `crates/phone/src/audio.rs:325::omamic_fault`). Null native handle → `Failure::AudioUnavailable` (`crates/phone/src/audio.rs:214::Audio::open`).
- `Audio::start` (`crates/phone/src/audio.rs:222::Audio::start`) sets `active = true` (`Release`) **before** calling `device.start()`; failure returns `AudioUnavailable` (`crates/phone/src/audio.rs:224::Audio::start`). `omamic_audio_start` sets `armed = true` first, then returns −1 if a requested explicit device id mismatches or a fault is already latched (`crates/phone/src/android/oboe_adapter.cpp:195::omamic_audio_start`), starts duplex via `FullDuplexStream::start()` or single streams via `requestStart()` (`crates/phone/src/android/oboe_adapter.cpp:203::omamic_audio_start`).
- `Device::open` (`crates/phone/src/android/mod.rs:92::Device::open`) resolves the four C symbols once per process through `adapter()` (`crates/phone/src/android/mod.rs:46::adapter`), a `OnceLock<Option<Fns>>` filled by `dlsym(RTLD_DEFAULT, …)` + `transmute_copy` (`crates/phone/src/android/mod.rs:54::adapter::lookup`) for `omamic_audio_open/start/info/close` (`crates/phone/src/android/mod.rs:68::adapter`). A missing symbol permanently caches `None` (`crates/phone/src/android/mod.rs:47::adapter`) — Issue L-1. `Fns` mirrors this ABI (`crates/phone/src/android/mod.rs:28::Fns::open`); `Device::start` returns `fns.start(handle) == 0` (`crates/phone/src/android/mod.rs:121::Device::start`); `Device::info` copies the 12-field `Info` struct (`crates/phone/src/android/mod.rs:8::Info`, matching `omamicInfo` in `crates/phone/src/android/oboe_adapter.h:5::omamicInfo`) into `AudioInfo` (`crates/phone/src/android/mod.rs:127::Device::info`); `Drop for Device` calls close once (`crates/phone/src/android/mod.rs:151::Device::drop`). `Device` is declared `Send`+`Sync` by unsafe impl (`crates/phone/src/android/mod.rs:159::Device`).
- The Oboe destructor stops then closes output before input, with the comment that stop waits for callbacks unlike `requestStop` (`crates/phone/src/android/oboe_adapter.cpp:174::omamic::~omamic`).

### 7.3 Engine-side fault recovery (audio IO aspects only)

- `Audio::fault()` is `info().error != 0` (`crates/phone/src/audio.rs:232::Audio::fault`); `info()` is a live C++ read of rates/modes/buffers/xruns per stream (`crates/phone/src/android/oboe_adapter.cpp:211::omamic_audio_info`).
- Inbound fault (error callback / routing callback) latches bits 1 (input) / 2 (output) via `fetch_or` (`crates/phone/src/android/oboe_adapter.cpp:20::Events::fault`) and signals Rust. `onError` returns `true` (restart) with the comment that the owner stops output before closing a nonblocking input (`crates/phone/src/android/oboe_adapter.cpp:24::Events::onError`); if Oboe restarts the stream with the fault latched, `onAudioReady` immediately returns `Stop` (`crates/phone/src/android/oboe_adapter.cpp:61::omamic::onAudioReady`), so the error callback itself never restarts audio into a bad state.
- Engine reaction, three layers: (1) `Media::handoffs` silences and returns `Ok` on fault (`crates/phone/src/engine.rs:569::Media::handoffs`) — note this **swallows** the fault into the capture-deadline path; (2) if capturing, no captured frame for 3 s raises `AudioDiscontinuity` (`crates/phone/src/engine.rs:710::Connected::event`, deadline armed at `last_capture_at + 3s`, `crates/phone/src/engine.rs:711::Connected::event`), with the same check inside the encode loop (`crates/phone/src/engine.rs:611::Media::handoffs`, `crates/phone/src/engine.rs:621::Media::handoffs`); (3) `Supervisor::check_audio_devices` runs every loop pass (`crates/phone/src/engine.rs:1827::run`) and on any fault bit re-applies desired settings to reopen the device (`crates/phone/src/engine.rs:1708::Supervisor::check_audio_devices`); for an explicitly-pinned device (`input != 0` / `output != 0`) it first disables that direction in desired and stamps `RouteDisconnected` (`crates/phone/src/engine.rs:1720::Supervisor::check_audio_devices`, direction errors at `crates/phone/src/engine.rs:1730::Supervisor::check_audio_devices`); on reopen failure it may set `retry_auto_route` and go through `lost()` (`crates/phone/src/engine.rs:1736::Supervisor::check_audio_devices`).
- Capture overrun behavior: when the capture rings are full the callback drops that chunk and latches `gap = true` on the next surviving block (`crates/phone/src/audio.rs:344::omamic_capture`); the engine resets its partial frame on a gap block (`crates/phone/src/engine.rs:586::Media::handoffs`). Playback packet overrun drops the packet and increments `dropped_packets` (`crates/phone/src/audio.rs:262::Audio::push_packet`), surfaced as `Status.transport_drops` (`crates/phone/src/engine.rs:1394::Supervisor::status`). Listener-install handoff failure is an error return (`"playback handoff full"`, `crates/phone/src/audio.rs:249::Audio::listen`) — by contrast the retired-receiver push failure inside the render callback is silently dropped (Issue M-6).

### 7.4 Wire/engine clock vs device clock

The engine reopens any non-48 kHz device at 48000 with Oboe's Medium-quality software conversion (`crates/phone/src/android/oboe_adapter.cpp:145::omamic::open::make`), and rejects the stream if it still is not 48 kHz/Float/correct channels (§5.1). Rust therefore always sees 48 kHz mono capture and 48 kHz stereo render (`crates/phone/src/audio.rs:321::device callbacks comment`). Capture staleness bounds: blocks older than 40 ms are discarded in `handoffs` (`crates/phone/src/engine.rs:593::Media::handoffs`), and the pending outbound packet is dropped if no capture arrived for > 40 ms (`crates/phone/src/engine.rs:575::Media::handoffs`). Codec internals beyond the device boundary are subagent 4's scope.

## 8. Background execution: service, locks, Doze

### 8.1 Manifest declarations (core-relevant only)

Permissions: `INTERNET`, `ACCESS_LOCAL_NETWORK`, `ACCESS_NETWORK_STATE`, `CHANGE_WIFI_MULTICAST_STATE`, `RECORD_AUDIO`, `POST_NOTIFICATIONS`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_MICROPHONE`, `FOREGROUND_SERVICE_MEDIA_PLAYBACK`, `WAKE_LOCK` (`android/app/src/main/AndroidManifest.xml:3::uses-permission`). The session service is declared `android:name=".SessionService" android:exported="false" android:foregroundServiceType="microphone|mediaPlayback" android:stopWithTask="false"` (`android/app/src/main/AndroidManifest.xml:35::service`). No battery-optimization-exemption permission (`REQUEST_IGNORE_BATTERY_OPTIMIZATIONS`) is declared (absence in the block above), and no other service/receiver relevant to keeping the engine alive is declared in the manifest.

### 8.2 `SessionService` lifecycle and foreground promotion

- `onCreate` (`android/app/src/main/java/audio/omamic/SessionService.kt:45::SessionService::onCreate`): creates the wake lock `PARTIAL_WAKE_LOCK, "omamic:duplex"` with `setReferenceCounted(false)` (`android/app/src/main/java/audio/omamic/SessionService.kt:48::SessionService::onCreate`); creates Wi-Fi locks — `WIFI_MODE_FULL_LOW_LATENCY` ("omamic:low-latency") on API ≥ 29 (`android/app/src/main/java/audio/omamic/SessionService.kt:56::SessionService::onCreate`) and deprecated `WIFI_MODE_FULL_HIGH_PERF` (tag `"omamic:high-perf"`) only below API 34 (`android/app/src/main/java/audio/omamic/SessionService.kt:64::SessionService::onCreate`) — each `setReferenceCounted(false)` (`android/app/src/main/java/audio/omamic/SessionService.kt:73::SessionService::onCreate`); creates the low-importance notification channel on API ≥ 26 (`android/app/src/main/java/audio/omamic/SessionService.kt:74::SessionService::onCreate`); registers the audio-device callback on `mainLooper` (`android/app/src/main/java/audio/omamic/SessionService.kt:83::SessionService::onCreate`); and assigns the **companion** `SessionViewModel.service = this` (`android/app/src/main/java/audio/omamic/SessionService.kt:84::SessionService::onCreate`) — note this is *not* the instance field the ViewModel reads (Issue C-1).
- `onStartCommand` (`android/app/src/main/java/audio/omamic/SessionService.kt:87::SessionService::onStartCommand`) always returns `START_NOT_STICKY` (`android/app/src/main/java/audio/omamic/SessionService.kt:118::SessionService::onStartCommand`): after process death the system does not restart the service with a null intent. Actions: `START` (`"audio.omamic.dx.START"`, `android/app/src/main/java/audio/omamic/SessionService.kt:284::SessionService`) parses the `settings` bundle (`android/app/src/main/java/audio/omamic/SessionService.kt:92::SessionService::onStartCommand`), requires at least one direction (`android/app/src/main/java/audio/omamic/SessionService.kt:95::SessionService::onStartCommand`) and `RECORD_AUDIO` when mic is on (`android/app/src/main/java/audio/omamic/SessionService.kt:96::SessionService::onStartCommand`), then `promote(settings)` and `SessionViewModel.instance?.onServiceStarted(settings)` (`android/app/src/main/java/audio/omamic/SessionService.kt:101::SessionService::onStartCommand`). `MUTE` forwards to `SessionViewModel.instance?.onServiceMute()` (`android/app/src/main/java/audio/omamic/SessionService.kt:111::SessionService::onStartCommand`). `STOP` calls `SessionViewModel.instance?.stop()`, `removeForeground()`, `stopSelf()` in that order (`android/app/src/main/java/audio/omamic/SessionService.kt:112::SessionService::onStartCommand`). Any `Exception` in the START branch is caught and routed to `onServiceStartedFailed` with no `promote`/`stopSelf` (`android/app/src/main/java/audio/omamic/SessionService.kt:103::SessionService::onStartCommand`) — Issue H-2.
- `promote(s)` (`android/app/src/main/java/audio/omamic/SessionService.kt:135::SessionService::promote`): computes types via `serviceTypes` (`android/app/src/main/java/audio/omamic/SessionService.kt:129::SessionService::serviceTypes`): `FOREGROUND_SERVICE_TYPE_MICROPHONE` iff `s.mic && SDK ≥ 30`, `FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK` iff `s.playback`; on API ≥ 29 with nonzero types it calls the typed `startForeground(NOTIFICATION=1, notification, types)`, otherwise the untyped overload (`android/app/src/main/java/audio/omamic/SessionService.kt:138::SessionService::promote`). It sets `foreground`/`foregroundTypes` fields (`android/app/src/main/java/audio/omamic/SessionService.kt:157::SessionService::promote`).
- `removeForeground()` (`android/app/src/main/java/audio/omamic/SessionService.kt:173::SessionService::removeForeground`): `stopForeground(STOP_FOREGROUND_REMOVE)` on API ≥ 24, deprecated `stopForeground(true)` below.
- Notification actions (engine-relevant wiring only): STOP action (`code 1`, `FLAG_IMMUTABLE|FLAG_UPDATE_CURRENT`) is always present (`android/app/src/main/java/audio/omamic/SessionService.kt:260::SessionService::notification`); MUTE action (`code 2`) is added only when the microphone label is `diagnostics_on` (`android/app/src/main/java/audio/omamic/SessionService.kt:270::SessionService::notification`). Content intents target `MainActivity` (`android/app/src/main/java/audio/omamic/SessionService.kt:230::SessionService::notification`).
- `onDestroy` (`android/app/src/main/java/audio/omamic/SessionService.kt:123::SessionService::onDestroy`): `unregisterAudioDeviceCallback(devices)` then `releaseLocks()` then `super.onDestroy()`. It does not call `removeForeground()`, does not clear the companion `SessionViewModel.service`, and does not notify the ViewModel/engine. Teardown-order consequences are in Issues H-3/M-4/M-7.

### 8.3 Audio-device watch

`devices` callback (`android/app/src/main/java/audio/omamic/SessionService.kt:38::SessionService::devices`) overrides only `onAudioDevicesRemoved`, forwarding `removed.map { it.id }` to `SessionViewModel.instance?.onDevicesRemoved(...)` on the main handler (registration at `android/app/src/main/java/audio/omamic/SessionService.kt:83::SessionService::onCreate`). The receiver is a no-op — Issue M-5. `onAudioDevicesAdded` is not overridden, so additions never reach Kotlin; Rust learns of route changes only through Oboe's routing callback (§6).

### 8.4 Locks: types, sites, and the two defects that disable them

- Wake lock: `PARTIAL_WAKE_LOCK` tag `"omamic:duplex"`, reference-counted off (`android/app/src/main/java/audio/omamic/SessionService.kt:50::SessionService::onCreate`). Acquire site: `holdLocks()` — `if (!wake.isHeld) wake.acquire()` with **no timeout** (`android/app/src/main/java/audio/omamic/SessionService.kt:163::SessionService::holdLocks`, annotated `@SuppressLint("WakelockTimeout")`, `android/app/src/main/java/audio/omamic/SessionService.kt:162::SessionService::holdLocks`).
- Wi-Fi locks: `WIFI_MODE_FULL_LOW_LATENCY` on API ≥ 29, `WIFI_MODE_FULL_HIGH_PERF` below API 34 (§8.2), all reference-counted off. Acquire: `wifiLocks.forEach { if (!it.isHeld) it.acquire() }` (`android/app/src/main/java/audio/omamic/SessionService.kt:165::SessionService::holdLocks`).
- Release sites: `SessionService::onDestroy` (§8.2) and `SessionViewModel::applyStatus` else-branch (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:529::SessionViewModel::applyStatus`). Wake release is correctly guarded `if (wake.isHeld) wake.release()` (`android/app/src/main/java/audio/omamic/SessionService.kt:169::SessionService::releaseLocks`). The Wi-Fi release guard is **inverted**: `wifiLocks.forEach { if (!it.isHeld) it.release() }` (`android/app/src/main/java/audio/omamic/SessionService.kt:170::SessionService::releaseLocks`) — releases only locks that are *not* held, so a held Wi-Fi lock is never released by this path (Issue H-1).
- `holdLocks()` has exactly one caller in the assigned Kotlin: `applyStatus` when mic/listening is running or state is `RECONNECTING` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:526::SessionViewModel::applyStatus`). That caller reads the ViewModel's **instance** field `private var service: SessionService? = null` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:74::SessionViewModel`), settable only via `setService(s)` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:147::SessionViewModel::setService`). Grep over `android/` finds **no call to `setService` anywhere**; `SessionService.onCreate` instead writes the *companion* field (`android/app/src/main/java/audio/omamic/SessionService.kt:84::SessionService::onCreate`), which no assigned code reads. Result as shipped: `holdLocks()`, `releaseLocks()`, `notify()` and `removeForeground()` calls in `applyStatus` are all no-ops through a null receiver (Issue C-1).

### 8.5 What keeps the device awake — and what does not

As wired in the assigned code, screen-off/Doze survival of an active session rests on exactly one mechanism: the foreground service itself (`microphone|mediaPlayback` types, §8.1–8.2; `stopWithTask=false`, `android/app/src/main/AndroidManifest.xml:37::service`, so swiping the task away does not stop it; `START_NOT_STICKY`, `android/app/src/main/java/audio/omamic/SessionService.kt:118::SessionService::onStartCommand`, so the system will not resurrect it after kill). The wake lock and Wi-Fi low-latency locks that exist to defeat Wi-Fi power-save batching (the stated purpose at `android/app/src/main/java/audio/omamic/SessionService.kt:32::SessionService::wifiLocks` comment: "~100 ms beacon bursts") are never acquired in production because of Issue C-1, and would leak if acquired because of Issue H-1. There is no battery-optimization exemption request, no `AlarmManager`/`WorkManager` keepalive, and no multicast lock in the assigned Kotlin (the `CHANGE_WIFI_MULTICAST_STATE` manifest permission at `android/app/src/main/AndroidManifest.xml:6::uses-permission` has no corresponding `WifiManager.MulticastLock` create/acquire site in `SessionService.kt`; multicast reception for discovery is subagent 2's scope). Once locks *are* wired, the hold condition also has a gap: during initial connect (state `Authenticated`/`Idle` with audio desired but nothing running yet) `applyStatus` takes the release branch (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:526::SessionViewModel::applyStatus`), so the first connect RPCs run unprotected; and holding during `RECONNECTING` with a no-timeout wake lock (§8.4) has no upper bound in code other than the supervisor eventually leaving that state (§4.4).

## 9. Networking ownership

- **Rust owns all sockets/QUIC.** The only connect implementation in the assigned files is `connect(identity, rms)` (`crates/phone/src/engine.rs:1155::connect`): binds `0.0.0.0:0` for IPv4 identity endpoints, `[::]:0` otherwise (`crates/phone/src/engine.rs:1156::connect`); builds the client endpoint with the pinned desktop certificate and phone key (`crates/phone/src/engine.rs:1162::connect`); connects to `identity.endpoint` with server name `"omamic.local"` under a **5 s** timeout mapped to `Failure::ConnectTimeout` (`crates/phone/src/engine.rs:1167::connect`); maps Quinn `NO_COMMON_PROTOCOL` transport errors to `Failure::ProtocolMismatch` (`crates/phone/src/engine.rs:1174::connect`); verifies the peer leaf equals the pinned certificate (`crates/phone/src/engine.rs:1183::connect`); opens the control stream (`crates/phone/src/engine.rs:1186::connect`); then `GetState` (Unauthorized → `Revoked`, `crates/phone/src/engine.rs:1206::connect`), `GetOwnership`, `refresh_routes` (`crates/phone/src/engine.rs:1212::connect`). Endpoint lifetime is held by `Connected._endpoint` (`crates/phone/src/engine.rs:679::Connected`) and the connection is closed on `Connected` drop via `media.clear()` + `connection.close(close::ENDED, b"phone stopped")` (`crates/phone/src/engine.rs:700::Connected::drop`).
- **Kotlin holds no sockets in the assigned files.** `SessionViewModel`'s only network-adjacent objects are the two `NearbyDiscovery` NSD wrappers (subagent 2) on a dedicated `HandlerThread("omamic-nsd")` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:76::SessionViewModel`), and the Rust `Pairing` object (§4.5). No `Socket`, `DatagramSocket`, or `HttpURLConnection` appears in `SessionViewModel.kt`, `SessionService.kt`, or `MainActivity.kt`.
- **Discovery → Rust crossing: absent (stubbed).** The reconnect-discovery lambda resolves a matching fingerprint and calls `onDiscovered(fingerprint, endpoint)` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:85::SessionViewModel::reconnectDiscovery`), whose body is empty with comment `// simplified` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:564::SessionViewModel::onDiscovered`). `Engine::address(endpoint)` therefore has zero Kotlin callers (grep `\.address\(` over `android/app/src/main/java/audio/omamic/SessionViewModel.kt` finds none), so the supervisor's endpoint-handoff machinery (`crates/phone/src/engine.rs:1522::Supervisor::address`, §4.4) is unreachable from the Android app as written. The screen-discovery path only updates UI state (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:555::SessionViewModel::onDiscoveryResults`). The only ways a new endpoint reaches Rust are `select()` → `registrySelect` + `connect()` using the *stored* identity endpoint (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:305::SessionViewModel::select`) and pairing acceptance → `registryRemember` + `connect()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:263::SessionViewModel::pair`).
- **USB detection crossing: absent (stubbed).** `init` registers a `BroadcastReceiver` for `android.net.conn.TETHER_STATE_CHANGED` and `android.hardware.usb.action.USB_STATE` with `RECEIVER_EXPORTED` on API ≥ 33 (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:95::SessionViewModel::usbReceiver`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:107::SessionViewModel::init`); the receiver calls `checkUsb()` → `usbChecks.trySend(Unit)` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:582::SessionViewModel::checkUsb`); `usbLoop` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:570::SessionViewModel::usbLoop`) receives, delays 1000 ms, and calls `followUsb()` — whose body is empty with comment `// simplified: no-op for now` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:578::SessionViewModel::followUsb`). Consequently the exported Rust helpers `classify_link` and `prefer_endpoints` (`crates/phone/src/helpers.rs:132::classify_link`, `crates/phone/src/helpers.rs:118::prefer_endpoints`) have no Kotlin caller in the assigned files (grep finds no `classifyLink`/`preferEndpoints` call in `SessionViewModel.kt`), and USB-tether endpoint preference never reaches the engine. `onPermissionOutcome` is likewise an empty stub (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:551::SessionViewModel::onPermissionOutcome`), and `reconnect_if_idle()` unconditionally returns `false` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:568::SessionViewModel::reconnect_if_idle`), which makes `visible(true)` a no-op (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:194::SessionViewModel::visible`). See Issue H-4.

## 10. Preferences values fed into the engine

- Bootstrap merge: `bootstrap()` loads `preferences.load()` on IO (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:176::SessionViewModel::bootstrap`) and copies only `source`, `playbackGain`, `reconnect` (when non-null) into `_view.settings`, plus `trusted` into both `_view` and `trustedMode` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:177::SessionViewModel::bootstrap`). `load()` returns the raw stored nullable values with **no validation** (`android/app/src/main/java/audio/omamic/Preferences.kt:104::Preferences::load`).
- The validated reader `Preferences::read()` — gain finite-checked and coerced to `0f..2f` (default 1f), source filtered through Rust `isCaptureSource` (default 0), reconnect default true (`android/app/src/main/java/audio/omamic/Preferences.kt:80::Preferences::read`) — is **never called** from the assigned Kotlin (grep `preferences.read(` over `android/` finds no caller). As written, corrupt stored values flow unchecked into `_view.settings` and are rejected only later by Rust `Settings::validate` (`crates/phone/src/engine.rs:74::Settings::validate`), surfacing as a generic failure swallowed per Issue H-5. Issue M-10.
- Writes: `edit()` persists `settings.source/playbackGain/reconnect` via `preferences.write(...)` on IO (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:425::SessionViewModel::edit`, `android/app/src/main/java/audio/omamic/Preferences.kt:115::Preferences::write`); `setTrusted()` persists the trusted flag the same way (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:342::SessionViewModel::setTrusted`). `writeChanged`/`trustedMode()`/`writeTrusted()` (`android/app/src/main/java/audio/omamic/Preferences.kt:89::Preferences::writeChanged`, `android/app/src/main/java/audio/omamic/Preferences.kt:97::Preferences::trustedMode`, `android/app/src/main/java/audio/omamic/Preferences.kt:100::Preferences::writeTrusted`) have no callers in `SessionViewModel.kt`.
- Service bundle round-trip: `Settings.toBundle()` writes all ten fields (`mic`, `playback`, `muted`, `playback_gain`, `input`, `source`, `output`, `reconnect`, optional `takeover`, `raw_supported`) (`android/app/src/main/java/audio/omamic/Preferences.kt:16::Settings.toBundle`); `settingsFrom(bundle)` reconstructs with hand-written defaults — gain default `1f`, reconnect default `true`, takeover present iff the key exists (`android/app/src/main/java/audio/omamic/Preferences.kt:30::settingsFrom`). This bundle is the *only* settings channel into `SessionService` (`android/app/src/main/java/audio/omamic/SessionService.kt:92::SessionService::onStartCommand`); the service uses it solely for `promote()` type selection and permission checks, then discards it after copying into `_view` via `onServiceStarted` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:118::SessionViewModel::onServiceStarted`).

## 11. `MainActivity` glue (lifecycle/permission only)

- ViewModel acquisition and pairing-intent first delivery: `val vm = ViewModelProvider(this)[SessionViewModel::class.java]`, then `intent?.dataString?.let { vm.handlePairingUri(it) }` (`android/app/src/main/java/audio/omamic/MainActivity.kt:29::MainActivity::onCreate`); `onNewIntent` repeats both (`android/app/src/main/java/audio/omamic/MainActivity.kt:101::MainActivity::onNewIntent`).
- Permission-gate wiring: a `RequestMultiplePermissions` launcher whose result computes `granted = pending.all { checkSelfPermission(it) == PERMISSION_GRANTED }` and calls `PermissionGate.answered(granted)` (`android/app/src/main/java/audio/omamic/MainActivity.kt:34::MainActivity::onCreate`), installed into `PermissionGate.launcher` from `LaunchedEffect(Unit)` (`android/app/src/main/java/audio/omamic/MainActivity.kt:45::MainActivity::onCreate`). The launcher assignment is never cleared when the composition leaves (no `DisposableEffect` cleanup for it in the assigned part, `android/app/src/main/java/audio/omamic/MainActivity.kt:57::MainActivity::onCreate`); `PermissionGate` itself is outside the assigned file set. [UNVERIFIED / AMBIGUOUS] whether a stale launcher can be invoked after leaving — depends on the unassigned `PermissionGate` object.
- Lifecycle visibility: a `LifecycleEventObserver` calls `vm.visible(true)` on `ON_START` and `vm.visible(false)` on `ON_STOP` (`android/app/src/main/java/audio/omamic/MainActivity.kt:58::MainActivity::onCreate`), removed in `onDispose` together with a final `vm.visible(false)` (`android/app/src/main/java/audio/omamic/MainActivity.kt:66::MainActivity::onCreate`). With `reconnect_if_idle()` stubbed false (§9), both directions are currently no-ops in the ViewModel (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:194::SessionViewModel::visible`).
- Engine-facing screen callbacks passed down: `start = vm::authorize`, `stop = { vm.stop() }`, `connect = { vm.authorize(null) }` (`android/app/src/main/java/audio/omamic/MainActivity.kt:71::MainActivity::onCreate`). Note `authorize(null)` with both directions off in current settings still reaches `serviceStart` unconditionally (§4.5) after the `settings != null` guard at `android/app/src/main/java/audio/omamic/SessionViewModel.kt:448::SessionViewModel::authorize` — feeding Issue H-2.

## 12. Bridge invariants under test (`NativeBridgeTest.kt`)

`NativeBridgeTest` (`android/app/src/test/java/audio/omamic/NativeBridgeTest.kt:23::NativeBridgeTest`, doc: "Calls the real Rust library, built for this machine, through the generated bindings") pins exactly these invariants; anything not listed here is untested at the bridge level:

1. Offline engine answers typed status: `Engine(phone.copy(desktop = phone.certificate, endpoint = "127.0.0.1:9")).use { … }` (`android/app/src/test/java/audio/omamic/NativeBridgeTest.kt:28::NativeBridgeTest::theEngineAnswersWithTypedStatus`); `engine.set(Settings(mic = true, reconnect = false))` yields `status.microphone.running == false` and non-null `status.error` (lines 29–31); `engine.stop()` yields `desired.mic == false` and `state == SessionState.IDLE` (lines 32–34).
2. `changes` wait/release contract: a first `changes(0)` returns immediately (`android/app/src/test/java/audio/omamic/NativeBridgeTest.kt:42::NativeBridgeTest::aStatusChangeReachesAWaitingReaderAndShutdownReleasesIt`); after `set`, `changes(first.version)` returns a strictly greater version with non-null error (lines 43–46); a reader parked on `changes(ULong.MAX_VALUE)` in a raw thread is released by `engine.shutdown()` within a 5 s join with a `Failure.Internal` (lines 47–54).
3. Protocol constants come from Rust: `PROTOCOL_VERSION == "1"`, `defaultPort() == 47165`, `mdnsHost("a"×64) == "omamic-aaa….local"` (64 a's), `manualEndpoint("192.168.1.10") == "192.168.1.10:47165"`, `manualEndpoint("224.0.0.251") == null`, `isCaptureSource(7) == true`, `isCaptureSource(2) == false` (`android/app/src/test/java/audio/omamic/NativeBridgeTest.kt:57::NativeBridgeTest::theAppReadsItsProtocolRulesFromTheEngine`).
4. Rust failure arrives as a typed Kotlin exception: `Pairing(...).close()` throws `Failure.Internal` (`android/app/src/test/java/audio/omamic/NativeBridgeTest.kt:67::NativeBridgeTest::aRustFailureArrivesAsItsKotlinException`).

Notably untested: lock hold/release behavior, `Engine` construction off the main thread, `address()` handoff, voice-helper short-`eq` inputs, and any Oboe path (host tests run without the Android adapter; `Device::open` there resolves through the host `platform` module, `crates/phone/src/lib.rs:19::host`).

## 13. Dead / stubbed / ambiguous inventory and contradictions

### 13.1 Stubs and dead code (assigned files)

| Item | Location | Status |
|---|---|---|
| `onDiscovered(fingerprint, endpoint)` empty body | `android/app/src/main/java/audio/omamic/SessionViewModel.kt:564::SessionViewModel::onDiscovered` | [STUB] — discovery/endpoint handoff into Rust is cut (§9) |
| `followUsb()` empty body | `android/app/src/main/java/audio/omamic/SessionViewModel.kt:578::SessionViewModel::followUsb` | [STUB] — USB/tether loop receives events and discards them |
| `onPermissionOutcome(granted, localNetwork)` empty body | `android/app/src/main/java/audio/omamic/SessionViewModel.kt:551::SessionViewModel::onPermissionOutcome` | [STUB] |
| `reconnect_if_idle()` returns `false` | `android/app/src/main/java/audio/omamic/SessionViewModel.kt:568::SessionViewModel::reconnect_if_idle` | [STUB] — `visible()` no-ops |
| `onDevicesRemoved(ids)` empty body | `android/app/src/main/java/audio/omamic/SessionViewModel.kt:135::SessionViewModel::onDevicesRemoved` | [STUB] — Issue M-5 |
| `applyStatus` stop branch (lines 534–537) | `android/app/src/main/java/audio/omamic/SessionViewModel.kt:534::SessionViewModel::applyStatus` | [DEAD CODE] — condition impossible after line 496 assigns `settings = desired`; Issue H-3 |
| `setService()` never called; companion `SessionViewModel.service` never read by assigned code | `android/app/src/main/java/audio/omamic/SessionViewModel.kt:147::SessionViewModel::setService`, `android/app/src/main/java/audio/omamic/SessionService.kt:84::SessionService::onCreate` | [DEAD CODE] as wired — Issue C-1 |
| `Engine::address` / `classify_link` / `prefer_endpoints` — no Kotlin callers | `crates/phone/src/engine.rs:382::Engine::address`, `crates/phone/src/helpers.rs:132::classify_link`, `crates/phone/src/helpers.rs:118::prefer_endpoints` | [DEAD CODE] from Android (reachable from Rust UI via `crates/phone/src/lib.rs:25::re-exports`) |
| `Preferences.read()` validated path unused | `android/app/src/main/java/audio/omamic/Preferences.kt:80::Preferences::read` | [DEAD CODE] from assigned Kotlin — Issue M-10 |
| `Engine::status_snapshot` alias duplicates `status` | `crates/phone/src/engine.rs:338::Engine::status_snapshot` | Duplicate export, no distinct behavior |
| `forget()` makes no engine call | `android/app/src/main/java/audio/omamic/SessionViewModel.kt:463::SessionViewModel::forget` | Missing crossing; `Command::Forget` (`crates/phone/src/engine.rs:141::Command`) unreachable from Kotlin |

### 13.2 Contradictions (comments/docs vs code)

- **C-1 (code vs code):** `android/mod.rs` comments present the adapter as possibly living in its own shared object `libomamic_audio.so` loaded before audio opens (`crates/phone/src/android/mod.rs:25::adapter comment`, `crates/phone/src/android/mod.rs:66::adapter comment`), but CMake links `oboe_adapter.cpp` and the Rust archive into the single `libomamic_phone` shared library (`crates/phone/src/android/CMakeLists.txt:17::add_library`, `crates/phone/src/android/CMakeLists.txt:24::target_link_libraries`). The `dlsym(RTLD_DEFAULT)` lookup (`crates/phone/src/android/mod.rs:57::adapter::lookup`) works for either layout; the separate-object narrative is not what ships.
- **C-2 (comment vs code):** `audio.rs` states the render handoff design ensures "nothing is allocated or freed on the realtime thread" (`crates/phone/src/audio.rs:75::Render comment`), but `omamic_render` drops a replaced `Box<Receiver>` on the callback thread when the retired ring (capacity 4, `crates/phone/src/audio.rs:132::Bridge::try_new`) rejects the push (`crates/phone/src/audio.rs:374::omamic_render`). Issue M-6.
- **C-3 (comment vs code):** `SessionService.holdLocks` is documented "Held for exactly as long as audio flows" (`android/app/src/main/java/audio/omamic/SessionService.kt:161::SessionService::holdLocks`), but the sole caller also holds during `RECONNECTING` when no audio flows (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:526::SessionViewModel::applyStatus`) — and, as shipped, holds never at all (Issue C-1).
- **C-4 (comment vs code):** `SessionService`'s class doc says "the engine lives there too [in the core]" (`android/app/src/main/java/audio/omamic/SessionService.kt:25::SessionService`), but the `Engine` object is owned by `SessionViewModel` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:70::SessionViewModel`), the service holds no engine reference, and service destruction does not stop the engine (§8.2, Issue M-7).

## Issues & Risks Found

- **[CRITICAL] Wake/Wi-Fi locks and service notifications are never driven because the ViewModel's service field is never set** (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:527::SessionViewModel::applyStatus`)
  - **Severity:** CRITICAL
  - **What happens:** `applyStatus` calls `service?.holdLocks()` / `service?.releaseLocks()` / `service?.notify(...)` / `service?.removeForeground()` through the instance field `private var service: SessionService? = null` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:74::SessionViewModel`). The only setter, `setService()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:147::SessionViewModel::setService`), has no callers (grep over `android/`). `SessionService.onCreate` instead assigns the companion static `SessionViewModel.service = this` (`android/app/src/main/java/audio/omamic/SessionService.kt:84::SessionService::onCreate`), which no assigned code reads. Every `service?.` call in `applyStatus` therefore no-ops.
  - **Trigger / Impact:** Every active session. The PARTIAL_WAKE_LOCK and Wi-Fi low-latency/high-perf locks (§8.4) are never acquired, so on screen-off/Doze the CPU can suspend between audio bursts and Wi-Fi power-save batches inbound packets (~100 ms, per `android/app/src/main/java/audio/omamic/SessionService.kt:32::SessionService::wifiLocks`), producing muted/garbled listen-back and delayed control traffic. The foreground-service notification also never updates from `applyStatus` (only the initial `promote()` notification exists).

- **[CRITICAL] Blocking engine calls run on the main thread (30 s reply wait)** (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:456::SessionViewModel::authorize`)
  - **Severity:** CRITICAL
  - **What happens:** `viewModelScope` launches without a dispatcher argument at `onServiceMute` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:131::SessionViewModel::onServiceMute`), `connect` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:322::SessionViewModel::connect`), `refreshRoutes` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:328::SessionViewModel::refreshRoutes`), `route` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:334::SessionViewModel::route`), `applyGains` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:430::SessionViewModel::applyGains`), `stop` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:440::SessionViewModel::stop`), `authorize` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:456::SessionViewModel::authorize`), and `refreshReadings` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:474::SessionViewModel::refreshReadings`) inherit the Main dispatcher. Each body calls `Engine.request`, which blocks the calling thread up to `recv_timeout(30s)` (`crates/phone/src/engine.rs:476::Engine::request`) while the supervisor performs connect (5 s timeout, `crates/phone/src/engine.rs:1167::connect`), blocking audio open (`crates/phone/src/engine.rs:987::Connected::apply`), and sequential 5 s RPCs (`crates/phone/src/engine.rs:773::Connected::rpc`). `Engine` construction is also synchronous on the caller thread (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:319::SessionViewModel::connect`) via `authorize` ← `MainActivity` start callback (`android/app/src/main/java/audio/omamic/MainActivity.kt:73::MainActivity::onCreate`). The correctly-dispatched counterexamples (`statusLoop` IO at `android/app/src/main/java/audio/omamic/SessionViewModel.kt:544::SessionViewModel::statusLoop`, pairing IO at `android/app/src/main/java/audio/omamic/SessionViewModel.kt:240::SessionViewModel::pair`, voice IO at `android/app/src/main/java/audio/omamic/SessionViewModel.kt:416::SessionViewModel::voiceEdit`) prove the pattern was known and not applied here.
  - **Trigger / Impact:** Every Start/Stop/Mute/Route/Refresh tap, worst on slow/unreachable desktops: the UI thread freezes for the full command duration (ANR after 5 s of input dispatch), and queued Main coroutines serialize behind each other compounding the freeze.

- **[HIGH] Wi-Fi lock release guard is inverted — held Wi-Fi locks can never be released** (`android/app/src/main/java/audio/omamic/SessionService.kt:170::SessionService::releaseLocks`)
  - **Severity:** HIGH
  - **What happens:** Wake release is `if (wake.isHeld) wake.release()` (`android/app/src/main/java/audio/omamic/SessionService.kt:169::SessionService::releaseLocks`), but Wi-Fi release is `wifiLocks.forEach { if (!it.isHeld) it.release() }` (`android/app/src/main/java/audio/omamic/SessionService.kt:170::SessionService::releaseLocks`): it releases only locks that are *not* held (a no-op) and skips every held lock. Locks are reference-counted off (`android/app/src/main/java/audio/omamic/SessionService.kt:73::SessionService::onCreate`), so there is no counter to drain either.
  - **Trigger / Impact:** Currently masked by the CRITICAL above (locks are never acquired). The moment the service wiring is fixed, the first `WIFI_MODE_FULL_LOW_LATENCY`/`FULL_HIGH_PERF` acquisition leaks for the life of the service — permanent Wi-Fi power-save suppression and battery drain, surviving every stop/release path including `onDestroy` (`android/app/src/main/java/audio/omamic/SessionService.kt:125::SessionService::onDestroy`).

- **[HIGH] Failed foreground-service START leaves a started service that never promotes** (`android/app/src/main/java/audio/omamic/SessionService.kt:103::SessionService::onStartCommand`)
  - **Severity:** HIGH
  - **What happens:** The START branch `catch (e: Exception)` only forwards `onServiceStartedFailed(settings)` (`android/app/src/main/java/audio/omamic/SessionService.kt:108::SessionService::onStartCommand`); it never calls `promote()`, `stopForeground()`, or `stopSelf()`. Reachable failures inside the try: missing `settings` extra (`error("Missing settings")`, `android/app/src/main/java/audio/omamic/SessionService.kt:92::SessionService::onStartCommand`), `require(settings.mic || settings.playback)` (`android/app/src/main/java/audio/omamic/SessionService.kt:95::SessionService::onStartCommand`), missing `RECORD_AUDIO` (`android/app/src/main/java/audio/omamic/SessionService.kt:98::SessionService::onStartCommand`), or `promote()` itself throwing (typed `startForeground`, `android/app/src/main/java/audio/omamic/SessionService.kt:139::SessionService::promote`). The `authorize(null)` → `serviceStart` path with both directions off in current settings reaches START without the both-off early return (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:448::SessionViewModel::authorize`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:460::SessionViewModel::authorize`).
  - **Trigger / Impact:** A permission revoked between the UI check and service start, a both-directions-off `authorize(null)`, or a typed-foreground rejection: the service was started via `startForegroundService` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:488::SessionViewModel::serviceStart`) but never calls `startForeground`, so Android kills the app for failing to start in time; the Kotlin catch cannot recover because promotion already failed or was skipped. Independently, the service instance lingers created-but-not-foreground if the system does not kill it first.

- **[HIGH] Engine-initiated stop can never dismiss the foreground service (dead branch)** (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:534::SessionViewModel::applyStatus`)
  - **Severity:** HIGH
  - **What happens:** `applyStatus` first assigns `_view.settings = desired` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:496::SessionViewModel::applyStatus`), then tests `if (!desired.mic && !desired.playback && (_view.value.settings.mic || _view.value.settings.playback))` before `removeForeground()` + `engine?.stop()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:534::SessionViewModel::applyStatus`). Because `_view.value.settings` was just set to `desired`, the second conjunct is `desired.mic || desired.playback` — the negation of the first — so the branch is unreachable. `onDestroy` also never calls `removeForeground()` (`android/app/src/main/java/audio/omamic/SessionService.kt:123::SessionService::onDestroy`), and nothing else stops the service when the *engine* clears desired audio (e.g. `Failure::Refused` path `stop_wanting_audio`, `crates/phone/src/engine.rs:1578::Supervisor::set`).
  - **Trigger / Impact:** Desktop refuses all directions, route disconnect disables the last direction, or any other engine-side stop while the user did not press Stop: audio stops in Rust but the `microphone|mediaPlayback` foreground service (with `stopWithTask=false`) and its stale notification persist indefinitely, holding foreground-service standing with no audio flowing.

- **[HIGH] Discovery/USB endpoint handoff into Rust is stubbed out; supervisor handoff machinery is unreachable** (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:564::SessionViewModel::onDiscovered`)
  - **Severity:** HIGH
  - **What happens:** `onDiscovered` is empty (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:564::SessionViewModel::onDiscovered`); `followUsb` is empty (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:578::SessionViewModel::followUsb`); `reconnect_if_idle()` is constant `false` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:568::SessionViewModel::reconnect_if_idle`). Grep confirms zero Kotlin callers of `engine.address(...)`, `classifyLink(...)`, and `preferEndpoints(...)`. Rust's half is complete: `Supervisor::address` + handoff swap (`crates/phone/src/engine.rs:1522::Supervisor::address`), `classify_link` (`crates/phone/src/helpers.rs:132::classify_link`), `prefer_endpoints` (`crates/phone/src/helpers.rs:118::prefer_endpoints`).
  - **Trigger / Impact:** Wi-Fi→USB-tether handoff, idle re-discovery on foreground, and USB-state-driven reconnect never happen in the Android app. A session pinned to a dying Wi-Fi endpoint stays on the loss/reconnect backoff path (§4.4) instead of handing off; tether appearance is observed by the broadcast receiver (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:107::SessionViewModel::init`) and discarded.

- **[HIGH] Engine failures are silently swallowed and the status loop dies permanently on first exception** (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:544::SessionViewModel::statusLoop`)
  - **Severity:** HIGH
  - **What happens:** Every command launch uses `runCatching { engine?.…() }.getOrNull()?.let { applyStatus(…) }` — failures (including `Failure.ControlTimeout` from the 30 s receive, `crates/phone/src/engine.rs:477::Engine::request`) vanish with no log, no state change, and no user-visible error at `onServiceMute` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:131::SessionViewModel::onServiceMute`), `connect` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:323::SessionViewModel::connect`), `refreshRoutes` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:329::SessionViewModel::refreshRoutes`), `route` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:335::SessionViewModel::route`), `voiceEdit` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:417::SessionViewModel::voiceEdit`), `applyGains` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:432::SessionViewModel::applyGains`), `stop` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:442::SessionViewModel::stop`), `authorize` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:457::SessionViewModel::authorize`), and `refreshReadings` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:476::SessionViewModel::refreshReadings`). Settings are written optimistically to `_view` before the call (e.g. `android/app/src/main/java/audio/omamic/SessionViewModel.kt:454::SessionViewModel::authorize`), so UI state diverges from engine state invisibly. Separately, `statusLoop` breaks on the first `Exception` from `changes` with no restart (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:544::SessionViewModel::statusLoop`) — including the `Failure.Internal("engine closed")` that `changes` legitimately returns at shutdown (`crates/phone/src/engine.rs:302::Engine::changes`) and any panic-converted exception (Issue M-1).
  - **Trigger / Impact:** Any timeout, channel congestion (Issue M-2), or engine close: the app keeps showing optimistic settings, the notification/locks stop tracking reality, and — once `statusLoop` breaks — no future Rust status ever reaches the UI or service shell again for that Engine's lifetime, with zero diagnostics.

- **[MEDIUM] Panic sites inside exported functions with no catch_unwind in assigned sources** (`crates/phone/src/helpers.rs:181::voice_to_settings`)
  - **Severity:** MEDIUM
  - **What happens:** Exported Rust reachable from Kotlin contains unconditional indexing and lock unwraps: `draft.eq[0..2]` (`crates/phone/src/helpers.rs:181::voice_to_settings`), `draft.eq[band]` loop (`crates/phone/src/helpers.rs:215::voice_rebase`), `draft.eq[band] = …` (`crates/phone/src/helpers.rs:263::voice_apply_edit`); `Published.latest.lock().unwrap()` / condvar `wait().unwrap()` (`crates/phone/src/engine.rs:249::Published::offer`, `crates/phone/src/engine.rs:299::Engine::changes`, `crates/phone/src/engine.rs:314::Engine::changes`); `tx`/`worker` lock unwraps in `request`/`shutdown`/`Drop` (`crates/phone/src/engine.rs:467::Engine::request`, `crates/phone/src/engine.rs:327::Engine::shutdown`, `crates/phone/src/engine.rs:485::Engine::drop`). `VoiceDraft.eq` is an unconstrained `Vec<i8>` (`crates/phone/src/helpers.rs:74::VoiceDraft::eq`), so any JNA caller passing fewer than 3 elements panics; a poisoned `Published` mutex (panic while held in `offer`, which clones/compares status under the lock at `crates/phone/src/engine.rs:250::Published::offer`) makes every later `changes`/`offer` panic. The Android panic hook only logs (`crates/phone/src/android/mod.rs:179::log_panics`); no `catch_unwind` exists in the assigned Rust, and whether UniFFI 0.32.2's generated wrapper (`Cargo.toml:30::uniffi`) catches is [UNVERIFIED / AMBIGUOUS] because generated code is not in the repo (`android/app/build.gradle.kts:368::androidComponents::onVariants`).
  - **Trigger / Impact:** Short EQ vectors (reachable via `voiceRebase` on every status with routes, `android/app/src/main/java/audio/omacic/SessionViewModel.kt:519::SessionViewModel::applyStatus`, if the UI draft were ever short) or mutex poisoning. Best case the Kotlin side receives a panic exception that the `runCatching` swallows (Issue H-5) or that kills `statusLoop`; worst case (no generated catch) the process aborts across the FFI boundary.

- **[MEDIUM] Supervisor channel capacity 2 turns congestion into a fake "engine closed" and diverges caller from engine** (`crates/phone/src/engine.rs:423::Engine::start`)
  - **Severity:** MEDIUM
  - **What happens:** The request channel is created with capacity 2 (`crates/phone/src/engine.rs:423::Engine::start`). `request` uses `try_send` and maps **both** full-channel and closed-receiver to `Failure::Internal { detail: "engine closed" }` (`crates/phone/src/engine.rs:461::Engine::request`, `crates/phone/src/engine.rs:474::Engine::request`). Independently, a command that legitimately takes > 30 s (connect 5 s + audio open blocking + multiple 5 s RPCs, §4.2/Issue C-2) times out caller-side as `ControlTimeout` (`crates/phone/src/engine.rs:477::Engine::request`) while the supervisor keeps executing it and later sends the reply into a dropped receiver (`let _ = request.reply.send(…)`, `crates/phone/src/engine.rs:1807::run`).
  - **Trigger / Impact:** Rapid taps (mute toggle + apply-gains + authorize each launch commands, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:131::SessionViewModel::onServiceMute`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:432::SessionViewModel::applyGains`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:457::SessionViewModel::authorize`) overflow the 2-slot channel: callers see "engine closed" on a healthy engine (swallowed per Issue H-5), and slow commands produce timeout-then-applied-anyway divergence between UI settings and engine desired state.

- **[MEDIUM] Unsynchronized Engine construction can create two engines and drop-join one on the calling thread** (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:318::SessionViewModel::connect`)
  - **Severity:** MEDIUM
  - **What happens:** `connect()` checks `if (engine == null)` then constructs and assigns with no lock and a plain (non-volatile) field (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:70::SessionViewModel::engine`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:318::SessionViewModel::connect`). Callers reach it from the main thread (`authorize`→`ensureEngine`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:455::SessionViewModel::authorize`; `select`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:311::SessionViewModel::select`) and from `Dispatchers.IO` (pairing accepted, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:281::SessionViewModel::pair`). Two racing callers can both observe null, construct two `Engine`s (two `"omagic-engine"` threads, `crates/phone/src/engine.rs:431::Engine::start`), and start two `statusLoop`s; the loser is dropped when the field is overwritten, and Rust `Drop` joins its worker **on the overwriting thread** (`crates/phone/src/engine.rs:490::Engine::drop`) — potentially the main thread.
  - **Trigger / Impact:** Pair acceptance racing a user Start tap. Extra worker/network endpoint churn, interleaved `applyStatus` from two loops (lock/notification flapping), and a possible main-thread join stall during the loser's shutdown.

- **[MEDIUM] Engine, pairing, receiver, and statics leak across ViewModel/service teardown** (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:139::SessionViewModel::onCleared`)
  - **Severity:** MEDIUM
  - **What happens:** `onCleared` cancels only `usbScope`, the NSD thread, and `PermissionGate` callbacks (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:141::SessionViewModel::onCleared`). It never calls `engine?.shutdown()`/`cancel()` (the only production-tree `shutdown()` call is the bridge test, `android/app/src/test/java/audio/omamic/NativeBridgeTest.kt:51::NativeBridgeTest::aStatusChangeReachesAWaitingReaderAndShutdownReleasesIt`), never cancels `pairing`, never clears the `instance` static (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:58::SessionViewModel` companion), and never unregisters the USB `BroadcastReceiver` registered at `android/app/src/main/java/audio/omamic/SessionViewModel.kt:112::SessionViewModel::init`. `SessionService.onDestroy` likewise never clears its companion assignment (`android/app/src/main/java/audio/omamic/SessionService.kt:84::SessionService::onCreate`) and never detaches the device callback's target ViewModel. Re-pairing overwrites `pairing` after only `cancel()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:231::SessionViewModel::pair`, field at `android/app/src/main/java/audio/omamic/SessionViewModel.kt:71::SessionViewModel::pairing`), never closing the previous Rust object.
  - **Trigger / Impact:** Activity finish / ViewModel clear leaves the Rust worker thread, QUIC endpoint, and audio device (if streaming) alive in a process whose UI is gone; the stale `instance` keeps receiving service callbacks (`android/app/src/main/java/audio/omamic/SessionService.kt:41::SessionService::devices`); repeated pair attempts accumulate unclosed `Pairing` objects. Today the singleton-in-practice usage (`instance = this` in `init`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:100::SessionViewModel::init`) masks most of this until the process dies.

- **[MEDIUM] STOP action tears down the service before the async engine stop runs** (`android/app/src/main/java/audio/omamic/SessionService.kt:112::SessionService::onStartCommand`)
  - **Severity:** MEDIUM
  - **What happens:** STOP handling is `SessionViewModel.instance?.stop()` → `removeForeground()` → `stopSelf()` synchronously (`android/app/src/main/java/audio/omamic/SessionService.kt:113::SessionService::onStartCommand`). But `stop()` only *launches* a Main coroutine that later runs `ensureEngine()` + `applySettings(stopped)` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:440::SessionViewModel::stop`). Meanwhile `onDestroy` unregisters the device callback and releases locks (`android/app/src/main/java/audio/omamic/SessionService.kt:124::SessionService::onDestroy`) while the engine may still be capturing/streaming until that coroutine executes; the ViewModel's null `service` field (Issue C-1) means nothing re-holds anything, but the race exists regardless: lock release and foreground removal precede the engine's `Command::Set` processing. If that apply then fails, the failure is swallowed (Issue H-5) with the service already gone.
  - **Trigger / Impact:** Notification Stop tap during active streaming. A window where the mic device is still open in Rust with no foreground service and no locks; if the process is then trimmed/killed in that window, the session dies without the orderly release RPCs (`Connected::release`, `crates/phone/src/engine.rs:924::Connected::release`).

- **[MEDIUM] Render callback can drop a Receiver on the realtime thread when the retired ring is full** (`crates/phone/src/audio.rs:374::omamic_render`)
  - **Severity:** MEDIUM
  - **What happens:** Each install popped in `omamic_render` replaces the current receiver and pushes the old one to the retired ring: `let _ = r.retired.push(old); released = true;` (`crates/phone/src/audio.rs:374::omamic_render`). The retired ring capacity is 4 (`crates/phone/src/audio.rs:132::Bridge::try_new`) and is drained only by the engine thread in `Audio::collect` (`crates/phone/src/audio.rs:266::Audio::collect`, called from `handoffs`, `crates/phone/src/engine.rs:573::Media::handoffs`). On push failure the `Box<Receiver>` is dropped at the end of the `if let` block — allocation-free design intent at `crates/phone/src/audio.rs:75::Render` notwithstanding — i.e. deallocation runs on Oboe's callback thread. (`released = true` is set regardless of push success at `crates/phone/src/audio.rs:376::omamic_render`, so the wake signal does not distinguish the cases.)
  - **Trigger / Impact:** More than 4 receiver installs (route/config changes via `Audio::listen`, `crates/phone/src/audio.rs:241::Audio::listen`) landing between two engine `handoffs` passes → heap free (and any `Receiver` drop side effects) on the realtime thread: priority-inversion/audio-glitch risk, and a direct contradiction of the stated realtime contract (C-2).

- **[MEDIUM] Audio-device removal forwarding is a no-op; recovery depends solely on Oboe fault bits** (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:135::SessionViewModel::onDevicesRemoved`)
  - **Severity:** MEDIUM
  - **What happens:** `SessionService` registers `AudioDeviceCallback` on the main looper (`android/app/src/main/java/audio/omamic/SessionService.kt:83::SessionService::onCreate`) and forwards removed device ids (`android/app/src/main/java/audio/omamic/SessionService.kt:41::SessionService::devices`), but `onDevicesRemoved` has an empty body with comment `// Simplified: no-op for now.` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:135::SessionViewModel::onDevicesRemoved`). Additions are never forwarded (no `onAudioDevicesAdded` override). Rust recovery therefore relies entirely on Oboe: routing callback faults armed mismatches (`crates/phone/src/android/oboe_adapter.cpp:28::Events::onRoutingChanged`) → fault bits → `check_audio_devices` reopen/disable (`crates/phone/src/engine.rs:1708::Supervisor::check_audio_devices`).
  - **Trigger / Impact:** Unplug of the *default* (id 0) device, or any removal Oboe does not surface as a routing/error fault on an open stream: Kotlin learns of it and does nothing, and the session keeps capturing/rendering on a dead or silently-rerouted device until the 3 s capture deadline or an unrelated fault trips (§7.3). Explicit-device removals are the case Oboe does fault (§6), so impact concentrates on default-device and silent-reroute cases.

- **[MEDIUM] No audio-focus request/abandon anywhere; playback uses Media/Music unducked** (`android/app/src/main/java/audio/omamic/SessionService.kt:47::SessionService::onCreate`)
  - **Severity:** MEDIUM
  - **What happens:** `SessionService` obtains `AudioManager` only for the device callback (`android/app/src/main/java/audio/omamic/SessionService.kt:47::SessionService::onCreate`); grep over `android/` finds no `requestAudioFocus`/`abandonAudioFocus`. The output stream is `Usage::Media`/`ContentType::Music` (§5.1). No code ducks, pauses, or yields on focus loss, incoming calls, or navigation prompts.
  - **Trigger / Impact:** Listen-back plays over calls/other media (or is played over by them) with no app-level reconciliation; combined with the absence of any `AudioManager` mode handling (§6), call-adjacent routing is entirely OS-default for a media stream.

- **[MEDIUM] `stop()` constructs an Engine and connects just to apply stopped settings** (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:441::SessionViewModel::stop`)
  - **Severity:** MEDIUM
  - **What happens:** `stop()` launches `ensureEngine()` before `applySettings(stopped)` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:441::SessionViewModel::stop`), and `ensureEngine` → `connect()` constructs `Engine(identity)`, starts a `statusLoop`, and enqueues a `Command::Connect` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:482::SessionViewModel::ensureEngine`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt:318::SessionViewModel::connect`). The same double-connect enqueuing happens on the start path: `authorize` calls `ensureEngine()` (which connects) and then `applySettings` (which connects again inside `apply_settings`, `crates/phone/src/engine.rs:1619::Supervisor::apply_settings`) — two commands into the capacity-2 channel (Issue M-2).
  - **Trigger / Impact:** Pressing Stop (UI stop lambda `MainActivity.kt:74::MainActivity::onCreate`, or any future caller) before ever connecting spawns the Rust worker, opens a QUIC connection to the desktop, then immediately releases it — surprising network activity, extra latency on the stop path (compounding Issue M-7's race), and channel pressure on every start.

- **[MEDIUM] Stored preferences bypass the validated reader and reach Rust unvalidated** (`android/app/src/main/java/audio/omamic/Preferences.kt:104::Preferences::load`)
  - **Severity:** MEDIUM
  - **What happens:** `bootstrap` merges `preferences.load()` — raw nullable stored values, no validation (`android/app/src/main/java/audio/omamic/Preferences.kt:105::Preferences::load`) — directly into `_view.settings` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:177::SessionViewModel::bootstrap`). The validating reader `read()` (gain finite + `0f..2f` clamp, source through `isCaptureSource`, reconnect default true, `android/app/src/main/java/audio/omamic/Preferences.kt:80::Preferences::read`) has no callers in the assigned Kotlin. `edit()` also persists whatever `Settings` object it is handed without validation (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:423::SessionViewModel::edit`).
  - **Trigger / Impact:** Corrupt/legacy stored values (e.g. gain = NaN/out-of-range, source ∉ {0,1,5,6,7,9,10}) surface only as Rust `Settings::validate` rejection (`crates/phone/src/engine.rs:74::Settings::validate`) on the next apply — which the Kotlin side swallows (Issue H-5), leaving the app apparently ignoring the user's Start/gain actions with no diagnostic. The bounds exist in two places (`Preferences.read` and Rust `validate`) and production uses neither on the load path.

- **[LOW] Adapter symbol lookup caches failure forever; separate-.so narrative contradicts shipped linkage** (`crates/phone/src/android/mod.rs:46::adapter`)
  - **Severity:** LOW
  - **What happens:** `adapter()` memoizes `OnceLock<Option<Fns>>` forever (`crates/phone/src/android/mod.rs:47::adapter`); if the first `Device::open` runs before the adapter symbols are resolvable via `dlsym(RTLD_DEFAULT)` (`crates/phone/src/android/mod.rs:57::adapter::lookup`), `None` is cached for the process life and every audio open returns `AudioUnavailable` (`crates/phone/src/audio.rs:214::Audio::open`). The comments assume the adapter "may live in its own shared object (`libomamic_audio.so`)" loaded beforehand (`crates/phone/src/android/mod.rs:25::adapter comment`), but CMake ships adapter + Rust in one `.so` (C-1, `crates/phone/src/android/CMakeLists.txt:17::add_library`), where symbols exist from load time — so the failure mode is latent for this build.
  - **Trigger / Impact:** Only if the linkage is ever split as the comment describes, or the lookup runs in a shell without the adapter: permanent silent audio unavailability until process restart, with the failure indistinguishable from a real device-open failure at `AudioInfo` (`crates/phone/src/audio.rs:169::AudioInfo` stays default).

Skipped (ponytail): codec/DSP internals, wire protocol bytes, and discovery/USB internals per subagent assignment; no device/emulator verification of Doze behavior (code-path analysis only). Risk: severity of C-1's Doze impact and H-2's system kill rest on Android platform behavior for foreground services/wake locks — mechanisms are code-verified, magnitudes are device-dependent.
