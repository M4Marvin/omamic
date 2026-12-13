# 01 — Workspace and Desktop Daemon

Scope: workspace manifests, desktop CLI/dispatch, daemon startup and
shutdown, persistent state files, logging, `settings.json`, `ui_state`,
settings/update/notification helpers, `doctor`, and the Windows tray and
pairing window. Other subsystems are cited only where this layer calls them.

Method: code only. Line numbers below were read from the current files named
in each citation. Where a comment or help string conflicts with code, the
code behaviour is documented and the conflict is logged in Issues.

Conventions: `path:LINE::symbol`. `[DEAD CODE]`, `[STUB]`, and
`[UNVERIFIED / AMBIGUOUS]` are explicit markers required by the audit brief.

---

## 1. Workspace layout and crate graph

Toolchain: `rust-toolchain.toml:1::toolchain` pins channel `1.99.0`,
profile `minimal`, components `rustfmt`, `clippy`, `llvm-tools`
(`rust-toolchain.toml:1`-`4`).

Workspace root: `Cargo.toml:1::workspace` declares
`members = ["crates/*"]`, `default-members = ["crates/core", "crates/desktop"]`,
`resolver = "3"` (`Cargo.toml:1`-`4`). The default build therefore excludes
`crates/phone`, `crates/drvinst`, and `crates/uniffi-bindgen`
(`Cargo.toml:3::workspace`).

Shared package metadata: version `0.7.0`, edition `2024`,
`rust-version = "1.99"`, license `GPL-3.0-or-later` (`Cargo.toml:6`-`10`).

Workspace lints: only two Clippy lints are denied workspace-wide,
`undocumented_unsafe_blocks = "deny"` and
`multiple_unsafe_ops_per_block = "deny"` (`Cargo.toml:12`-`14`). Each crate
inherits them through `[lints] workspace = true`, e.g.
`crates/core/Cargo.toml:30::lints`, `crates/desktop/Cargo.toml:81::lints`,
`crates/phone/Cargo.toml:26::lints`, `crates/drvinst/Cargo.toml:12::lints`,
`crates/uniffi-bindgen/Cargo.toml:12::lints`. No `[workspace.lints.rust]`
table exists in `Cargo.toml:12`-`14`.

Workspace dependencies (exact pins, `Cargo.toml:16`-`30`): `pipewire =0.10.1`
feature `v1_0_0` (`Cargo.toml:17::workspace.dependencies`), `rtrb =0.4.1`
(`Cargo.toml:18::workspace.dependencies`), `quinn =0.11.12` no default
features, features `runtime-tokio`, `rustls-ring` (`Cargo.toml:19::workspace.dependencies`),
`rustls =0.23.46` no default features, features `std`, `ring`
(`Cargo.toml:20::workspace.dependencies`), `tokio =1.54.1` features
`rt`, `macros`, `time`, `io-util`, `sync`, `net` (`Cargo.toml:21::workspace.dependencies`),
`serde =1.0.229` feature `derive` (`Cargo.toml:22::workspace.dependencies`),
`serde_json =1.0.154` (`Cargo.toml:23::workspace.dependencies`),
`rcgen =0.14.10` (`Cargo.toml:24::workspace.dependencies`),
`sha2 =0.11.1` (`Cargo.toml:25::workspace.dependencies`),
`getrandom =0.4.3` (`Cargo.toml:26::workspace.dependencies`),
`bytes =1.12.2` (`Cargo.toml:27::workspace.dependencies`),
`opusic-c =1.6.1` feature `dred` (`Cargo.toml:28::workspace.dependencies`),
`rubato =5.1.0` no default features (`Cargo.toml:29::workspace.dependencies`),
`uniffi =0.32.2` no default features (`Cargo.toml:30::workspace.dependencies`).

Profiles:

- `dist`: inherits `release`, `lto = "thin"`, `codegen-units = 1`
  (`Cargo.toml:32`-`35::profile.dist`).
- Developer-build overrides, comment at `Cargo.toml:37::profile.dev.package`
  ("DSP dependencies must meet real-time deadlines in developer builds too"):
  `[profile.dev.package."*"]` sets `opt-level = 2` and
  `debug = "line-tables-only"` for every package (`Cargo.toml:38`-`40::profile.dev.package`).
- `tract-core` exception, comment at `Cargo.toml:42`-`44::profile.dev.package.tract-core`
  (Tract 0.21.4 debug node-name check rejects its own generated `Conv.bias`
  names for DFN3): `[profile.dev.package.tract-core]` sets
  `opt-level = 2` (`Cargo.toml:46::profile.dev.package.tract-core`) and
  `debug-assertions = false` (`Cargo.toml:47::profile.dev.package.tract-core`).
  The comment states omamic's own assertions stay enabled
  (`Cargo.toml:44::profile.dev.package.tract-core`); that is a comment claim,
  the setting itself only disables assertions for the `tract-core` package
  built under the `dev` profile (`Cargo.toml:45`-`47::profile.dev.package.tract-core`).

Crate tree (path dependencies are the only inter-crate edges in the
manifests read):

```text
workspace (Cargo.toml:1)
├── omamic-core            crates/core/Cargo.toml:2
│   owns: media, pairing_uri, pcm, protocol, session, transport, wake
│         (crates/core/src/lib.rs:1-7) plus helper optional()
│         (crates/core/src/lib.rs:11::optional)
│   deps: rtrb, quinn, rustls, tokio, serde, serde_json, bytes, opusic-c,
│         rubato, audioadapter-buffers =5.2.0, sha2
│         (crates/core/Cargo.toml:9-20)
│   target linux|android only: libc =0.2.191
│         (crates/core/Cargo.toml:22-23)
│   dev-deps: rcgen, time =0.3.47 (std,parsing), proptest =1.12.0
│         (crates/core/Cargo.toml:25-28)
│
├── omamic                 crates/desktop/Cargo.toml:2   [bin: src/main.rs]
│   owns: daemon CLI/dispatch, audio backends, server glue, doctor,
│         settings, logging, Windows tray/pairing
│         (crates/desktop/src/main.rs:1-19)
│   └── omamic-core via path = "../core" (crates/desktop/Cargo.toml:13)
│   deps: quinn, tokio, serde, serde_json, rcgen, getrandom, rtrb, sha2,
│         nnnoiseless =0.5.2, ndarray =0.15.6,
│         deep_filter git Rikorose/DeepFilterNet rev
│         d375b2d8309e0935d165700c91da9de862a99c31 (feature tract),
│         tract-onnx =0.21.4, rustfft =6.4.1, mdns-sd =0.22.0
│         (crates/desktop/Cargo.toml:14-27)
│   target linux only: pipewire (workspace), libpulse-binding =2.30.1,
│         libc =0.2.191, zbus =6.3.0 (tokio,proxy),
│         futures-lite =2.6.1 (crates/desktop/Cargo.toml:29-34)
│   target windows only: wasapi =0.27.0, qrcode =0.15.0,
│         windows-sys =0.61.2 (23 features, lines 39-63),
│         windows-core =0.62.2, windows =0.62.2 (13 features, lines 65-79)
│         (crates/desktop/Cargo.toml:36-79)
│   second bin: omamicw from src/bin/omamicw.rs (auto-discovered bin;
│         subsystem attr at crates/desktop/src/bin/omamicw.rs:1)
│
├── omamic-phone           crates/phone/Cargo.toml:2     [lib]
│   crate-type = ["staticlib", "rlib"] (crates/phone/Cargo.toml:9-10)
│   └── omamic-core via path = "../core" (crates/phone/Cargo.toml:13)
│   deps: tokio, quinn, rcgen, getrandom, rtrb, serde, serde_json, uniffi
│         (crates/phone/Cargo.toml:14-21)
│   target android only: libc =0.2.191 (crates/phone/Cargo.toml:23-24)
│
├── omamic-drvinst         crates/drvinst/Cargo.toml:2
│   no non-Windows dependencies at all (crates/drvinst/Cargo.toml:9)
│   target windows only: windows-sys =0.61.2 features
│         Win32_Devices_DeviceAndDriverInstallation, Win32_Foundation
│         (crates/drvinst/Cargo.toml:9-10)
│   main.rs not in this audit's territory (subagent 5)
│
└── uniffi-bindgen         crates/uniffi-bindgen/Cargo.toml:2
    deps: uniffi workspace with features ["cli", "cargo-metadata"]
          (crates/uniffi-bindgen/Cargo.toml:10)
```

No `[lib]` or `[[bin]]` table exists in `crates/desktop/Cargo.toml:1`-`82`;
the two binaries are therefore the auto-discovered `src/main.rs` (`omamic`,
module list at `crates/desktop/src/main.rs:1`-`19`) and
`src/bin/omamicw.rs` (`omamicw`, `crates/desktop/src/bin/omamicw.rs:1`-`35`).

Workspace surface of `omamic-core`: the module list is exactly
`pub mod media; pub mod pairing_uri; pub mod pcm; pub mod protocol;
pub mod session; pub mod transport; pub mod wake;`
(`crates/core/src/lib.rs:1`-`7`) plus one free function:

```rust
pub async fn optional<F: Future>(future: Option<F>) -> F::Output
```

(`crates/core/src/lib.rs:11::optional`; body maps `None` to
`std::future::pending().await`, `crates/core/src/lib.rs:12`-`15::optional`).
Constants and types consumed by this layer and verified in core:
`pub const PORT: u16 = 47165` (`crates/core/src/protocol.rs:9::PORT`),
`pub enum Route { Mirror { name: Option<String> } }`
(`crates/core/src/protocol.rs:231`-`236::Route` — the only variant),
`pub struct VoiceSettings` (`crates/core/src/protocol.rs:317::VoiceSettings`,
fields at `crates/core/src/protocol.rs:317`-`329`).

## 2. Feature flags and platform switches

`crates/desktop/Cargo.toml` declares exactly one feature:
`test-tone = []` (`crates/desktop/Cargo.toml:9`-`10::features`). No other
crate manifest read declares a feature (`crates/core/Cargo.toml:9`-`28`,
`crates/phone/Cargo.toml:12`-`24`, `crates/drvinst/Cargo.toml:9`-`10`,
`crates/uniffi-bindgen/Cargo.toml:9`-`10` have no `[features]` table).

Every `#[cfg(feature = "test-tone")]` use site in the desktop crate:

- CLI mutable tone flag: `#[cfg(feature = "test-tone")] let mut tone = false;`
  vs `#[cfg(not(feature = "test-tone"))] let tone = false;`
  (`crates/desktop/src/cli.rs:43`-`46::parse`).
- CLI flag acceptance: `#[cfg(feature = "test-tone")] "--test-tone" if !tone => tone = true,`
  (`crates/desktop/src/cli.rs:61`-`62::parse`). Without the feature,
  `--test-tone` falls into the catch-all error arm
  (`crates/desktop/src/cli.rs:63::parse`); the test asserts this
  (`crates/desktop/src/cli.rs:106`-`113::tests`).
- Fixture module gate: `#[cfg(all(feature = "test-tone", target_os = "linux"))] mod tone;`
  (`crates/desktop/src/audio/mod.rs:7`-`8`).
- Fixture type alias: `#[cfg(feature = "test-tone")] type Fixture = Option<super::tone::Fixture>;`
  vs `#[cfg(not(feature = "test-tone"))] type Fixture = ();`
  (`crates/desktop/src/audio/pipewire/mod.rs:163`-`166`).
- Fixture start: `#[cfg(feature = "test-tone")] if tone { ... return Ok(Started { network: None, ... }) }`
  (`crates/desktop/src/audio/pipewire/mod.rs:182`-`191::start`), followed by
  `let _ = tone;` (`crates/desktop/src/audio/pipewire/mod.rs:192::start`) so
  the non-fixture build does not warn. Semantics cross-reference: with the
  fixture active the network is never started (`network: None`,
  `crates/desktop/src/audio/pipewire/mod.rs:186`-`190::start`).

Platform switches that change daemon behaviour, exhaustively for the
assigned files (cross-referenced audio/server gates included because they
are the same behaviour boundary):

- `crates/desktop/src/main.rs:9`-`10`: `notification` module exists only on
  `target_os = "linux"`.
- `crates/desktop/src/main.rs:18`-`19`: `windows` module (tray + pairing
  window) exists only on `target_os = "windows"`.
- `crates/desktop/src/main.rs:41`-`44::run`: `#[cfg(windows)]` early return
  on first argument `-ToastActivated` (see §7).
- `crates/desktop/src/platform.rs:8`-`13::directory`: state base differs
  (`LOCALAPPDATA` on Windows; `XDG_STATE_HOME` else `$HOME/.local/state`
  otherwise) — verbatim in §3.
- `crates/desktop/src/platform.rs:19`-`45::raise_thread_priority`: Linux
  variant (nice −11 via `setpriority`, fallback RealtimeKit D-Bus).
- `crates/desktop/src/platform.rs:46`-`49::raise_thread_priority`: Windows
  variant, body is one call `pro_audio_thread();`.
- `crates/desktop/src/platform.rs:51`-`65::pro_audio_thread`: Windows-only
  MMCSS `AvSetMmThreadCharacteristicsW("Pro Audio")`.
- `crates/desktop/src/platform.rs:83`-`87::create_directory`: Unix-only
  `0o700` chmod after `create_dir_all`.
- `crates/desktop/src/platform.rs:93`-`97::private_options`: Unix-only
  mode `0o600`.
- `crates/desktop/src/platform.rs:104`-`110::private_file`: Unix-only
  group/other-bits check.
- `crates/desktop/src/platform.rs:114`-`124::sync_parent`: Unix opens the
  directory and `sync_all()`s it; Windows body is
  `let _ = path; Ok(())` (a no-op, comment at lines 118-119).
- `crates/desktop/src/platform.rs:143`-`168::replace`: non-Windows
  `fs::rename`; Windows `MoveFileExW` with
  `MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`.
- `crates/desktop/src/platform.rs:171`-`186::protect`/`unprotect`:
  non-Windows copies bytes unchanged; Windows calls DPAPI `crypt()`.
- `crates/desktop/src/log.rs:40`-`64::journal`/`names`: Unix journal-stream
  detection; non-Unix `journal()` is constant `false`
  (`crates/desktop/src/log.rs:54`-`57::journal`).
- `crates/desktop/src/doctor/mod.rs:1`-`24::run`: Linux module, Windows
  module (`pub mod windows`), else-branch stub printing a warning and
  returning `ExitCode::SUCCESS` (`crates/desktop/src/doctor/mod.rs:19`-`24::run`).
- `crates/desktop/src/update_check.rs:94`-`108::check_once_if_due` and
  `crates/desktop/src/update_check.rs:110`-`212::fetch_latest_release_winhttp`:
  both `#[cfg(windows)]` only; no Linux function exists under that name.
- `crates/desktop/src/bin/omamicw.rs:1`: `#![cfg_attr(windows, windows_subsystem = "windows")]`.
- `crates/desktop/src/bin/omamicw.rs:4`-`14::main`: the entire spawn body is
  `#[cfg(windows)]`; on every other target `main` returns `Ok(())`
  (`crates/desktop/src/bin/omamicw.rs:15::main`). [STUB] off Windows.
- Backend selection (cross-reference): Linux chooses Pulse first unless the
  tone flag is set, else PipeWire (`crates/desktop/src/audio/mod.rs:39`-`47::run`);
  Windows always calls `wasapi::run` (`crates/desktop/src/audio/mod.rs:48`-`49::run`)
  which rejects the tone flag (`crates/desktop/src/audio/wasapi/mod.rs:484`-`486::run`).
- Signal mechanisms (cross-reference): PipeWire TERM/INT
  (`crates/desktop/src/audio/pipewire/mod.rs:39`-`44::run`), Pulse
  SIGTERM/SIGINT via `libc::signal` (`crates/desktop/src/audio/pulse/mod.rs:367`-`376::run`),
  WASAPI `SetConsoleCtrlHandler` (`crates/desktop/src/audio/wasapi/mod.rs:492::run`).

`#[cfg(test)]` blocks exist in `crates/desktop/src/cli.rs:73`,
`crates/desktop/src/log.rs:123`, `crates/desktop/src/settings.rs:77`,
`crates/desktop/src/update_check.rs:214`,
`crates/desktop/src/doctor/windows.rs:459`; none of them change release
behaviour. `#[cfg_attr(windows, allow(dead_code))]` on
`Check::rank` (`crates/desktop/src/doctor/common.rs:51::Check::rank`) is the
only `cfg_attr` in the assigned set.

## 3. Persistent paths and file primitives (`platform.rs`)

State directory resolution, verbatim logic of
`pub fn directory() -> io::Result<PathBuf>` (`crates/desktop/src/platform.rs:7::directory`):

```rust
#[cfg(windows)]
let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
#[cfg(not(windows))]
let base = std::env::var_os("XDG_STATE_HOME")
    .map(PathBuf::from)
    .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")));
base.map(|p| p.join("omamic"))
    .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "User state directory unavailable"))
```

(`crates/desktop/src/platform.rs:7`-`16::directory`). Consequences traced
from that code alone: Windows requires `LOCALAPPDATA` to be present
(`crates/desktop/src/platform.rs:8`-`9::directory`); non-Windows requires
`XDG_STATE_HOME` or `HOME` (`crates/desktop/src/platform.rs:10`-`13::directory`);
the final component appended is always `omamic`
(`crates/desktop/src/platform.rs:14::directory`). `identity::directory()`
is a pure forward to it (`crates/desktop/src/identity.rs:23`-`25::directory`),
so every path below derives from this one function.

Files placed directly in that directory by this layer (all cross-referenced
writers/readers):

- `settings.json` — `crate::identity::directory()?.join("settings.json")`
  (`crates/desktop/src/settings.rs:52`-`54::load`,
  `crates/desktop/src/settings.rs:65`-`70::save`).
- `last_update_check` — `dir.join("last_update_check")`
  (`crates/desktop/src/update_check.rs:99`-`100::check_once_if_due`).
- `welcomed` — `directory.join("welcomed")`
  (`crates/desktop/src/notification.rs:12`-`14::welcome`,
  `crates/desktop/src/notification.rs:35`-`36::welcome`).
- `identity.json`, `agent.lock` — owned by the identity/server layer,
  cited here only because `daemon_running`, `forget`, and `claim` resolve
  through the same directory (`crates/desktop/src/identity.rs:61`-`73::agent_lock`,
  `crates/desktop/src/server.rs:143`-`151::claim`).

Bounded read, `pub fn read_limited(path: &Path, limit: usize) -> io::Result<Vec<u8>>`
(`crates/desktop/src/platform.rs:67::read_limited`): opens the file, reads
at most `limit + 1` bytes via `Read::take(limit as u64 + 1)`
(`crates/desktop/src/platform.rs:70`-`72::read_limited`), and returns
`ErrorKind::InvalidData` ("Stored file exceeds its size limit") when the
`limit + 1`-th byte exists (`crates/desktop/src/platform.rs:73`-`78::read_limited`).

Directory/file privacy helpers:

- `pub fn create_directory(path: &Path)` (`crates/desktop/src/platform.rs:81::create_directory`):
  `fs::create_dir_all(path)?` then, on Unix only, `0o700`
  (`crates/desktop/src/platform.rs:82`-`88::create_directory`). On Windows
  the chmod block does not exist (`crates/desktop/src/platform.rs:83::create_directory`).
- `pub fn private_options() -> fs::OpenOptions` (`crates/desktop/src/platform.rs:90::private_options`):
  sets `write(true)` always (`crates/desktop/src/platform.rs:91`-`92::private_options`);
  `mode(0o600)` only `#[cfg(unix)]` (`crates/desktop/src/platform.rs:93`-`97::private_options`).
- `pub fn private_file(metadata: &fs::Metadata) -> bool` (`crates/desktop/src/platform.rs:100::private_file`):
  false for non-files (`crates/desktop/src/platform.rs:101`-`103::private_file`);
  on Unix false when `mode & 0o077 != 0` (`crates/desktop/src/platform.rs:104`-`110::private_file`);
  otherwise true (`crates/desktop/src/platform.rs:111::private_file`).
- `pub fn sync_parent(path: &Path)` (`crates/desktop/src/platform.rs:113::sync_parent`):
  Unix `fs::File::open(path)?.sync_all()` (`crates/desktop/src/platform.rs:114`-`117::sync_parent`);
  Windows `let _ = path; Ok(())` (`crates/desktop/src/platform.rs:120`-`124::sync_parent`) —
  i.e. a reported success with no syscall.

Atomic write, `pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()>`:

```rust
let mut nonce = [0; 8];
getrandom::fill(&mut nonce).map_err(io::Error::other)?;
let temp = path.with_extension(format!("{:016x}.new", u64::from_ne_bytes(nonce)));
let mut file = private_options().create_new(true).open(&temp)?;
let result = file.write_all(bytes)
    .and_then(|()| file.sync_all())
    .and_then(|()| replace(&temp, path));
if result.is_err() { let _ = fs::remove_file(&temp); }
result
```

(`crates/desktop/src/platform.rs:126`-`140::write_atomic`). Facts: the temp
suffix is 16 lowercase hex digits from 8 random bytes
(`crates/desktop/src/platform.rs:128`-`130::write_atomic`); `with_extension`
replaces the original extension, so `settings.json` becomes
`settings.<16hex>.new` (`crates/desktop/src/platform.rs:130::write_atomic`);
the temp is created with `create_new` (`crates/desktop/src/platform.rs:131::write_atomic`);
the file is `sync_all()`ed before the rename
(`crates/desktop/src/platform.rs:132`-`135::write_atomic`); on error the
temp removal result is discarded (`let _ = fs::remove_file(&temp)`,
`crates/desktop/src/platform.rs:136`-`138::write_atomic`).

`fn replace(from: &Path, to: &Path)` (`crates/desktop/src/platform.rs:142::replace`):
non-Windows `fs::rename(from, to)` (`crates/desktop/src/platform.rs:143`-`146::replace`);
Windows builds NUL-terminated UTF-16 vectors and calls `MoveFileExW` with
`MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`
(`crates/desktop/src/platform.rs:147`-`168::replace`), returning
`io::Error::last_os_error()` when the call returns 0
(`crates/desktop/src/platform.rs:162`-`167::replace`).

DPAPI helpers: `pub fn protect(bytes: &[u8]) -> io::Result<Vec<u8>>` and
`pub fn unprotect(...)` are copies on non-Windows
(`crates/desktop/src/platform.rs:171`-`178`) and calls to `crypt` on Windows
(`crates/desktop/src/platform.rs:179`-`186`); `crypt`
(`crates/desktop/src/platform.rs:188::crypt`) rejects inputs that do not fit
`u32` with `"Identity too large"` (`crates/desktop/src/platform.rs:195`-`199::crypt`),
calls `CryptProtectData`/`CryptUnprotectData` with
`CRYPTPROTECT_UI_FORBIDDEN` (`crates/desktop/src/platform.rs:206`-`234::crypt`),
copies the output with `from_raw_parts(...).to_vec()`
(`crates/desktop/src/platform.rs:238`-`240::crypt`), and frees it once with
`LocalFree` (`crates/desktop/src/platform.rs:241`-`243::crypt`).

## 4. `settings.json`: schema, defaults, load/save

Schema, verbatim (`crates/desktop/src/settings.rs:14`-`29::Settings`):

```rust
#[derive(Serialize, Deserialize)]
pub struct Settings {
    pub revision: u64,
    pub route: Option<Route>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub voice: omamic_core::protocol::VoiceSettings,
    #[serde(default = "default_trusted")]
    pub trusted: bool,
    #[serde(default = "default_check_updates")]
    pub check_updates: bool,
}
```

Defaults: `fn default_trusted() -> bool { false }`
(`crates/desktop/src/settings.rs:6`-`8::default_trusted`),
`fn default_check_updates() -> bool { true }`
(`crates/desktop/src/settings.rs:10`-`12::default_check_updates`),
`impl Default for Settings` sets `revision: 0`, `route: None`,
`label: None`, `voice: Default::default()`, `trusted: false`,
`check_updates: true` (`crates/desktop/src/settings.rs:30`-`41::Settings::default`).
Field requirements on deserialize: `revision` and `route` have no
`#[serde(default)]` (`crates/desktop/src/settings.rs:16`-`17::Settings`),
so a JSON object missing either field fails to parse; `label`, `voice`,
`trusted`, `check_updates` all have defaults
(`crates/desktop/src/settings.rs:18`-`28::Settings`). The doc comment on
`trusted` states disabled-by-default with a per-run `--trusted`/
`--untrusted` override (`crates/desktop/src/settings.rs:22`-`24::Settings`);
the comment on `check_updates` states "Poll GitHub Releases at most once
per 24 hours in release builds" (`crates/desktop/src/settings.rs:26`-`28::Settings`).

Load, `pub fn load() -> Result<Settings, Box<dyn std::error::Error>>`
(`crates/desktop/src/settings.rs:52::load`) delegating to
`fn read(path: &Path)` (`crates/desktop/src/settings.rs:55::read`):

- Reads at most 4096 bytes: `crate::platform::read_limited(path, 4096)`
  (`crates/desktop/src/settings.rs:56::read`).
- Parse success → the parsed value (`crates/desktop/src/settings.rs:57::read`).
- Parse failure → `warning!("ignoring unreadable settings.json: {error}")`
  and `Settings::default()` (`crates/desktop/src/settings.rs:57`-`60::read`).
- `ErrorKind::NotFound` → `Settings::default()`
  (`crates/desktop/src/settings.rs:61::read`).
- Any other IO error (including the >4096 `InvalidData` from
  `read_limited`) → propagated as `Err` (`crates/desktop/src/settings.rs:62::read`).

Save, `pub fn save(settings: &Settings)` (`crates/desktop/src/settings.rs:65::save`)
delegating to `fn write(path: &Path, settings: &Settings)`
(`crates/desktop/src/settings.rs:71::write`):
`serde_json::to_vec(settings)?` → `platform::write_atomic(path, ...)?` →
`platform::sync_parent(path.parent().ok_or("settings parent")?)?`
(`crates/desktop/src/settings.rs:71`-`75::write`). There is no file lock, no
`revision` compare, and no read-modify-write inside this module; the whole
`Settings` value handed in is serialized
(`crates/desktop/src/settings.rs:72::write`).

Startup readers (each audio serve iteration re-reads the file):
PipeWire `let saved = crate::settings::load()?;`
(`crates/desktop/src/audio/pipewire/mod.rs:78::serve`), Pulse
(`crates/desktop/src/audio/pulse/mod.rs:413::serve`), WASAPI
(`crates/desktop/src/audio/wasapi/mod.rs:494::run`). The resolved route and
trusted flag are `cli_route.or(saved.route)` / `trusted.unwrap_or(saved.trusted)`
on PipeWire (`crates/desktop/src/audio/pipewire/mod.rs:79`-`83::serve`),
Pulse (`crates/desktop/src/audio/pulse/mod.rs:414`-`418::serve`,
`crates/desktop/src/audio/pulse/mod.rs:472::serve_connected`), and WASAPI
(`crates/desktop/src/audio/wasapi/mod.rs:495`-`498::run`,
`crates/desktop/src/audio/wasapi/mod.rs:548::run`); the WASAPI fallback
discards any saved non-`Mirror` route
(`crates/desktop/src/audio/wasapi/mod.rs:495`-`498::run` — `Route` has only
the `Mirror` variant in core, §1, so this arm is currently unreachable for
parsed values).

Save call sites (mutation of the persisted file from the stream layer —
internals belong to another audit; cited as mutation points only):
`crate::settings::save(&saved).map_err(|e| e.to_string())` at
`crates/desktop/src/stream.rs:385` and
`crates/desktop/src/stream.rs:780`. Both run inside
`tokio::task::spawn_blocking` closures (`crates/desktop/src/stream.rs:384`,
`crates/desktop/src/stream.rs:779`).

`label_of`: returns the stored label only when the queried route equals the
stored route (`crates/desktop/src/settings.rs:44`-`50::Settings::label_of`).

Tests that pin current behaviour: fresh install `trusted == false` including
after deserializing `{"revision":0,"route":null}`
(`crates/desktop/src/settings.rs:83`-`87::tests`); round-trip through
`write` leaves exactly one file in the directory
(`crates/desktop/src/settings.rs:109`-`114::tests`); a malformed
`{"revision":"old",...}` document reads back as full defaults
(`crates/desktop/src/settings.rs:119`-`135::tests`).

## 5. Logging (`log.rs`)

Levels are syslog priorities as `u8` discriminants:
`Error = 3, Warning = 4, Info = 6, Debug = 7`
(`crates/desktop/src/log.rs:11`-`17::Level`). Output sink selection is
computed once in a `OnceLock` (`crates/desktop/src/log.rs:25`-`35::sink`):

```rust
struct Sink { journal: bool, timed: bool, debug: bool }
journal = journal()
timed   = !journal && !std::io::stderr().is_terminal()
debug   = std::env::var_os("OMAMIC_LOG").is_some_and(|level| level == "debug")
```

(`crates/desktop/src/log.rs:19`-`33::Sink`/`sink`). `OMAMIC_LOG` is therefore
read once per process and only the exact value `debug` enables Debug lines
(`crates/desktop/src/log.rs:32::sink`).

Journal detection (`#[cfg(unix)] fn journal() -> bool`,
`crates/desktop/src/log.rs:40`-`53::journal`): requires `JOURNAL_STREAM` to
be set (`crates/desktop/src/log.rs:44`-`46::journal`), clones stderr's fd
(`crates/desktop/src/log.rs:47`-`49::journal`), and compares the cloned
file's `(st_dev, st_ino)` against the `dev:ino` pair parsed by `names`
(`crates/desktop/src/log.rs:50`-`52::journal`,
`crates/desktop/src/log.rs:59`-`64::names`). Any failure in that chain
yields `false` (`crates/desktop/src/log.rs:47`-`49::journal`).

Line formats in `pub fn write(level: Level, line: Arguments)`
(`crates/desktop/src/log.rs:66::write`): Debug is dropped unless enabled
(`crates/desktop/src/log.rs:67`-`70::write`); journal lines are
`<{level}>{line}` via `eprintln!` (`crates/desktop/src/log.rs:71`-`72::write`);
timed (file) lines are `{utc} omamic: {line}` via `eprintln!`
(`crates/desktop/src/log.rs:73`-`77::write`); terminal lines are
`omamic: {line}` via `eprintln!` (`crates/desktop/src/log.rs:78`-`80::write`).
All three branches write to stderr with `eprintln!`; there is no other sink,
no buffering layer, and no rotation in this module.
`fn utc(seconds: u64) -> String` (`crates/desktop/src/log.rs:85::utc`)
implements Howard Hinnant's days-to-civil algorithm
(`crates/desktop/src/log.rs:86`-`107::utc`) with known-value tests
(`crates/desktop/src/log.rs:137`-`143::tests`).

Macros: `error!`, `warning!`, `info!`, `debug!` all expand to
`log::write(Level::X, format_args!(...))`
(`crates/desktop/src/log.rs:109`-`121`), exported `pub(crate)`.

Rotation exists only in the Windows wrapper: when the existing
`%LOCALAPPDATA%\omamic\omamic.log` exceeds `1 << 20` bytes it is renamed to
`omamic.old.log` before opening in append mode
(`crates/desktop/src/bin/omamicw.rs:22`-`35::log`). No rotation code exists
on Linux in this layer; the journal branch defers retention to systemd
(`crates/desktop/src/log.rs:71`-`72::write`).

## 6. Daemon startup sequence, thread by thread

Entry: `fn main() -> std::process::ExitCode` (`crates/desktop/src/main.rs:21::main`)
maps `run()` errors to `log::error!("{error}")` + `ExitCode::FAILURE`
(`crates/desktop/src/main.rs:22`-`28::main`). `fn run()` first collects
`std::env::args_os().skip(1)` requiring valid Unicode per argument, error
string `"Arguments must be valid Unicode"` (`crates/desktop/src/main.rs:32`-`38::run`),
then the Windows `-ToastActivated` early return (§7,
`crates/desktop/src/main.rs:41`-`44::run`), then
`cli::parse(args)?` (`crates/desktop/src/main.rs:45::run`) and dispatch:
`Help` prints `cli::HELP` (`crates/desktop/src/main.rs:46`-`48::run`),
`Devices`/`Forget`/`ForgetAll` call into the devices layer
(`crates/desktop/src/main.rs:49`-`51::run`, internals subagent 2),
`Version` prints `omamic {CARGO_PKG_VERSION}`
(`crates/desktop/src/main.rs:52`-`54::run`), `Doctor` returns
`doctor::run()` directly bypassing the trailing success
(`crates/desktop/src/main.rs:55`-`56::run`), `Run` calls
`audio::run(tone, route, trusted)?` (`crates/desktop/src/main.rs:57`-`62::run`),
and every non-Doctor success path falls through to
`Ok(ExitCode::SUCCESS)` (`crates/desktop/src/main.rs:63::run`).

There is no `#[tokio::main]` anywhere in the desktop entry path. The single
network runtime is built inside the server layer (cross-reference):
`tokio::runtime::Builder::new_current_thread().enable_all().build()?`
(`crates/desktop/src/server.rs:163`-`165::start`) on a named OS thread
`std::thread::Builder::new().name("omamic-engine")`
(`crates/desktop/src/server.rs:167`-`169::start`), running
`runtime.block_on(listen(...))` (`crates/desktop/src/server.rs:171::start`).
The engine thread is the only Tokio runtime thread for serving;
`enable_all` enables IO and time drivers
(`crates/desktop/src/server.rs:163`-`165::start`).

Startup order per platform (this layer's steps; inner serve logic cited):

1. Single-instance claim first, before any sound server is touched:
   `let claim = crate::server::claim()?;` (`crates/desktop/src/audio/mod.rs:38::run`),
   which creates the state directory and takes `agent.lock`, failing with
   `"omamic is already running"` when held
   (`crates/desktop/src/server.rs:143`-`151::claim`).
2. Backend selection: Linux runs Pulse when `!tone && pulse::serves_audio()`,
   logging "using PulseAudio", else PipeWire logging "using PipeWire"
   (`crates/desktop/src/audio/mod.rs:39`-`47::run`); Windows runs WASAPI
   (`crates/desktop/src/audio/mod.rs:48`-`49::run`).
3. Each backend's serve iteration loads settings (PipeWire
   `crates/desktop/src/audio/pipewire/mod.rs:78::serve`, Pulse
   `crates/desktop/src/audio/pulse/mod.rs:413::serve`, WASAPI
   `crates/desktop/src/audio/wasapi/mod.rs:494::run`), resolves
   route/trusted (§4), builds `Ports` including a fresh
   `UiState::new(true)` on Linux
   (`crates/desktop/src/audio/pipewire/mod.rs:116::serve`,
   `crates/desktop/src/audio/pulse/mod.rs:473::serve_connected`) or
   `UiState::new(render.is_some())` on Windows
   (`crates/desktop/src/audio/wasapi/mod.rs:531::run`), then starts the
   engine via `server::start(claim, ports, failed)?`
   (`crates/desktop/src/audio/pipewire/mod.rs:194::start`,
   `crates/desktop/src/audio/pulse/mod.rs:475::serve_connected`,
   `crates/desktop/src/audio/wasapi/mod.rs:532`-`552::run`).
4. Thread priority is raised inside the engine async entry, not at process
   start: `crate::platform::raise_thread_priority().await;` is the first
   statement of `listen` (`crates/desktop/src/server.rs:189::listen`).
   Linux: `const NICE: i32 = -11`, `libc::gettid()`,
   `setpriority(PRIO_PROCESS, tid, -11)`; on failure a D-Bus call
   `MakeThreadHighPriority(thread=u64, priority=NICE)` to
   `org.freedesktop.RealtimeKit1`, whose error is only a `warning!`
   (`crates/desktop/src/platform.rs:19`-`45::raise_thread_priority`).
   Windows: `pro_audio_thread()` (`crates/desktop/src/platform.rs:46`-`49::raise_thread_priority`),
   i.e. MMCSS `AvSetMmThreadCharacteristicsW("Pro Audio", &mut task)` with a
   null-handle warning (`crates/desktop/src/platform.rs:51`-`65::pro_audio_thread`).
   WASAPI `run` additionally calls `pro_audio_thread()` on the main/audio
   thread before the loop (`crates/desktop/src/audio/wasapi/mod.rs:489::run`).
5. Engine startup continues (cross-reference, one line each): endpoint bind
   (`crates/desktop/src/server.rs:190`-`192::listen`), devices socket task
   `tokio::spawn(crate::devices::serve(hub))`
   (`crates/desktop/src/server.rs:201`-`208::listen`), mDNS `Publisher::start`
   (`crates/desktop/src/server.rs:229`-`230::listen`), welcome notification
   `#[cfg(target_os = "linux")] tokio::spawn(crate::notification::welcome())`
   (`crates/desktop/src/server.rs:233`-`234::listen`).
6. Windows-only threads from `wasapi::run`: tray handle `_tray`
   (`crates/desktop/src/audio/wasapi/mod.rs:553`-`554::run`, tray thread
   named `omamic-tray` at `crates/desktop/src/windows/tray.rs:108`-`110::start`)
   and device thread `omamic-devices`
   (`crates/desktop/src/audio/wasapi/mod.rs:564`-`576::run`). The audio loop
   itself is the main thread blocking in
   `WaitForMultipleObjects(..., INFINITE)`
   (`crates/desktop/src/audio/wasapi/mod.rs:662`-`664::run`).
   Linux has no tray thread: PipeWire's `mainloop.run()` executes on the
   main thread (`crates/desktop/src/audio/pipewire/mod.rs:143::serve`) and
   Pulse's `pump` loops `step(&mut server.mainloop, None)?` on the main
   thread (`crates/desktop/src/audio/pulse/mod.rs:527`-`528::pump`).
7. Restart loops: PipeWire `while !stopped.get() { serve(...); ... backoff }`
   with backoff reset after 30 s served
   (`crates/desktop/src/audio/pipewire/mod.rs:46`-`66::run`); Pulse same
   shape with `poll()` on the stop eventfd for the backoff delay
   (`crates/desktop/src/audio/pulse/mod.rs:377`-`404::run`); WASAPI has no
   restart loop — a finished device thread returns
   `Err("the device thread stopped")`
   (`crates/desktop/src/audio/wasapi/mod.rs:666`-`671::run`).

Blocking-call placement at this boundary: settings load and identity
load/create run synchronously on the audio/main thread during serve setup
(`crates/desktop/src/audio/pipewire/mod.rs:78::serve`,
`crates/desktop/src/server.rs:161::start`); stream-layer settings saves run
in `spawn_blocking` (`crates/desktop/src/stream.rs:384`, `:779`); the welcome
notification's filesystem work runs in `spawn_blocking`
(`crates/desktop/src/notification.rs:11::welcome`,
`crates/desktop/src/notification.rs:21::welcome`,
`crates/desktop/src/notification.rs:34::welcome`); the update check runs on
its own named OS thread (§11, `crates/desktop/src/windows/tray.rs:99`-`105::start`).
No `std::fs`, `std::thread::sleep`, or child-process wait was found inside an
async function in the assigned files; the one synchronous socket rebind on
resume lives in the server layer (§7 cross-reference,
`crates/desktop/src/server.rs:260::listen`).

## 7. Shutdown, signals, and orphan processes

Per-platform termination mechanisms (verified code paths):

- PipeWire: `add_signal_local(pw::loop_::Signal::TERM, on_signal())` and the
  `INT` equivalent (`crates/desktop/src/audio/pipewire/mod.rs:39`-`44::run`);
  the closure sets `stopped` and calls `mainloop.quit()`
  (`crates/desktop/src/audio/pipewire/mod.rs:31`-`38::run`). Serve then drops
  the microphone and finishes the network
  (`crates/desktop/src/audio/pipewire/mod.rs:143`-`147::serve`).
- Pulse: process statics `STOPPED: AtomicBool`, `STOP_WAKE: AtomicI32`
  (`crates/desktop/src/audio/pulse/mod.rs:342`-`343`); handler
  `extern "C" fn stop` stores the flag and writes 8 bytes to the eventfd
  (`crates/desktop/src/audio/pulse/mod.rs:345`-`354::stop`); installed for
  both `SIGTERM` and `SIGINT` via `libc::signal`
  (`crates/desktop/src/audio/pulse/mod.rs:367`-`376::run`). The pump loop
  checks `stopped()` each iteration
  (`crates/desktop/src/audio/pulse/mod.rs:527::pump`); on stop the run loop
  discards the serve error and returns `Ok(())`
  (`crates/desktop/src/audio/pulse/mod.rs:381`-`383::run`,
  `crates/desktop/src/audio/pulse/mod.rs:401`-`403::run`).
- WASAPI: `SetConsoleCtrlHandler(Some(shutdown), 1)`
  (`crates/desktop/src/audio/wasapi/mod.rs:492::run`);
  `unsafe extern "system" fn shutdown(_: u32) -> i32 { stop(); 1 }`
  (`crates/desktop/src/audio/wasapi/mod.rs:42`-`45::shutdown`);
  `fn stop()` sets `STOP` and `SetEvent`s the loop's signal handle when
  non-null (`crates/desktop/src/audio/wasapi/mod.rs:34`-`41::stop`). The main
  loop condition is `while !STOP.load(...) && !devices.is_finished()`
  (`crates/desktop/src/audio/wasapi/mod.rs:581::run`), after which
  `STOP_SIGNAL` is cleared and `network.finish()?` joins the engine
  (`crates/desktop/src/audio/wasapi/mod.rs:666`-`667::run`).
- Tray Quit: `CMD_QUIT` invokes the stored `on_quit` closure then
  `DestroyWindow(hwnd)` (`crates/desktop/src/windows/tray.rs:409`-`413::wnd_proc`);
  the closure passed from WASAPI is the same `stop` function
  (`crates/desktop/src/audio/wasapi/mod.rs:551`-`554::run` passes `stop` as
  both engine-failure callback and tray `on_quit`).
- Engine stop channel: `Network::finish` sends on the oneshot and joins,
  mapping a panicked engine thread to `Err("the secure engine panicked")`
  (`crates/desktop/src/server.rs:89`-`98::Network::finish`); `Drop` does the
  same send + join discarding the result (`crates/desktop/src/server.rs:100`-`109::Network::drop`).
  The listen loop breaks on stop, aborts the devices task, closes the
  endpoint with `close::ENDED`, and awaits worker shutdown
  (`crates/desktop/src/server.rs:239`-`241::listen`,
  `crates/desktop/src/server.rs:314`-`316::listen`).
- Failure callback: `FailureCallback` runs `failed` on drop unless disarmed
  after a clean `block_on` return
  (`crates/desktop/src/server.rs:111`-`133::FailureCallback`,
  `crates/desktop/src/server.rs:169`-`176::start`) — this is also the
  panic-unwind path named in its comment
  (`crates/desktop/src/server.rs:111`-`112::FailureCallback`).

What is flushed on a clean signal-driven stop, from code: settings are
already persisted synchronously per save (§4, no buffered writer exists in
`settings.rs`); identity/trust persistence is per-mutation in the identity
layer (subagent 2) — no shutdown flush call exists in the assigned files;
log lines are unbuffered `eprintln!` (§5); the update-check stamp is written
before the fetch (§11). What is not flushed: the detached `welcome()`
task is never awaited (spawned at
`crates/desktop/src/server.rs:233`-`234::listen`), so a stop during its
`spawn_blocking` marker write can lose that write; `UiState` is in-memory
only (`crates/desktop/src/ui_state.rs:11`-`27::UiState`).

No signal handler is installed for `SIGHUP` in the PipeWire or Pulse paths
installed above (only TERM/INT respectively,
`crates/desktop/src/audio/pipewire/mod.rs:41`-`44::run`,
`crates/desktop/src/audio/pulse/mod.rs:367::run`); [UNVERIFIED / AMBIGUOUS]
whether the surrounding service manager relies on default SIGHUP
termination — no code in the assigned files handles it.

Windows wrapper `omamicw` (orphan surface), verbatim core
(`crates/desktop/src/bin/omamicw.rs:3`-`16::main`):

```rust
fn main() -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let stderr = log().map_or_else(|_| std::process::Stdio::null(), Into::into);
        std::process::Command::new(std::env::current_exe()?.with_file_name("omamic.exe"))
            .args(std::env::args_os().skip(1))
            .creation_flags(CREATE_NO_WINDOW)
            .stderr(stderr)
            .spawn()?;
    }
    Ok(())
}
```

Facts: the child is `omamic.exe` beside the wrapper executable with all
arguments forwarded (`crates/desktop/src/bin/omamicw.rs:9`-`10::main`);
creation flag is exactly `CREATE_NO_WINDOW = 0x0800_0000`
(`crates/desktop/src/bin/omamicw.rs:7::main`); only stderr is redirected
(to the log file, or `Stdio::null()` when `log()` fails,
`crates/desktop/src/bin/omamicw.rs:8::main`) — stdout is not configured in
the call (`crates/desktop/src/bin/omamicw.rs:9`-`13::main`); the returned
`Child` handle is dropped immediately by `spawn()?;`
(`crates/desktop/src/bin/omamicw.rs:13::main`), i.e. no `wait`, no job
object, no handle retention anywhere in the file
(`crates/desktop/src/bin/omamicw.rs:1`-`35`); `main` then returns `Ok(())`
unconditionally (`crates/desktop/src/bin/omamicw.rs:15::main`). The wrapper
log path is `%LOCALAPPDATA%\omamic\omagic.log` spelled `omamic.log`
(`crates/desktop/src/bin/omamicw.rs:23`-`27::log`), directory created with
`create_dir_all` (`crates/desktop/src/bin/omamicw.rs:26::log`), rotation by
rename when `len > 1 << 20` with the rename result discarded
(`let _ = std::fs::rename(...)`, `crates/desktop/src/bin/omamicw.rs:28`-`30::log`),
opened with `create(true).append(true)`
(`crates/desktop/src/bin/omamicw.rs:31`-`35::log`). The comment states the
intent ("A log that cannot be written never keeps omamic from starting",
`crates/desktop/src/bin/omamicw.rs:18`-`20::log`); the code matches it via
`map_or_else(Stdio::null)` (`crates/desktop/src/bin/omamicw.rs:8::main`).

`-ToastActivated`: on Windows, if the first argument is exactly
`-ToastActivated`, `run` returns `ExitCode::SUCCESS` before parsing
(`crates/desktop/src/main.rs:41`-`44::run`); the adjacent comment says COM
starts omamic this way when a pairing notification outlives the daemon and
"that request is already gone" (`crates/desktop/src/main.rs:39`-`40::run`).
No other COM activation arguments are inspected in `main.rs`
(`crates/desktop/src/main.rs:31`-`64::run`). [UNVERIFIED / AMBIGUOUS]
whether COM ever passes additional arguments; the code only exempts the
exact first-argument match.

## 8. CLI surface: parsing, dispatch, exit codes

Help text verbatim (`crates/desktop/src/cli.rs:3`-`12::HELP`):

```text
omamic — omamic background agent
  omamic [--mirror NAME|default] [--trusted|--untrusted]
        run the agent; --mirror overrides the saved output and
        --trusted/--untrusted pairs phones without asking, for one run
  omamic devices                   list paired phones
  omamic doctor                    check the desktop setup and print fixes
  omamic forget NAME|ID            unpair a phone
  omamic forget --all              unpair every phone
  omamic --version
Phones pair by tapping this computer in the omamic app, then allowing the prompt on this computer. With trusted mode on, they pair without the prompt.
```

(`crates/desktop/src/cli.rs:3`-`12::HELP`). Note `--first-run` and
`--test-tone` are accepted by the parser (below) but absent from this text
(`crates/desktop/src/cli.rs:3`-`12::HELP` vs `crates/desktop/src/cli.rs:60`-`62::parse`).

Command enum verbatim (`crates/desktop/src/cli.rs:14`-`26::Command`):

```rust
pub enum Command {
    Help,
    Version,
    Doctor,
    Devices,
    Forget(String),
    ForgetAll,
    Run {
        tone: bool,
        route: Option<Route>,
        trusted: Option<bool>,
    },
}
```

Parser signature: `pub fn parse(args: Vec<String>) -> Result<Command, &'static str>`
(`crates/desktop/src/cli.rs:28::parse`). Hand trace of `parse`:

1. Exact-arity matches first (`crates/desktop/src/cli.rs:29`-`39::parse`):
   single arg `--help`/`-h` → `Help`; `--version`/`-V` → `Version`;
   `doctor` → `Doctor`; `devices` → `Devices`;
   `["forget", "--all"]` → `ForgetAll`;
   `["forget", phone]` with `phone` non-empty → `Forget(phone.clone())`.
   The `--all` pattern precedes the generic forget pattern
   (`crates/desktop/src/cli.rs:34`-`37::parse`), so a phone literally named
   `--all` cannot be addressed by name through this parser.
2. Everything else falls into the daemon-flag loop
   (`crates/desktop/src/cli.rs:40`-`71::parse`):
   - `--mirror NAME`: accepted only while `route.is_none()`
     (`crates/desktop/src/cli.rs:49::parse`); the next token must exist, be
     non-empty, and not start with `-`, else
     `Err("--mirror requires a stable name or default")`
     (`crates/desktop/src/cli.rs:50`-`53::parse`); `NAME == "default"` maps
     to `Route::Mirror { name: None }`, any other name to
     `Some(name)` (`crates/desktop/src/cli.rs:54`-`56::parse`).
   - `--trusted` / `--untrusted`: accepted only while `trusted.is_none()`,
     setting `Some(true)`/`Some(false)` (`crates/desktop/src/cli.rs:58`-`59::parse`);
     a second trust flag of either kind fails the guard and hits the
     catch-all error.
   - `--first-run`: arm with empty body, no guard
     (`crates/desktop/src/cli.rs:60::parse`) — accepted any number of times,
     value discarded, `Command::Run` has no field for it
     (`crates/desktop/src/cli.rs:21`-`25::Command`).
   - `--test-tone`: only `#[cfg(feature = "test-tone")]`, only while
     `!tone` (`crates/desktop/src/cli.rs:61`-`62::parse`); without the
     feature it is an unknown argument.
   - Anything else, including duplicates that fail a guard above and any
     positional token (so `doctor extra`, `devices extra`, `forget` with no
     operand, and `--help extra` all land here): `Err("unknown or conflicting agent argument; see --help")`
     (`crates/desktop/src/cli.rs:63::parse`).
3. Clean exhaustion of the token iterator yields `Command::Run`
   (`crates/desktop/src/cli.rs:66`-`71::parse`), including the zero-argument
   invocation, which yields `tone: false, route: None, trusted: None`
   (asserted at `crates/desktop/src/cli.rs:84`-`91::tests`).

Error/exit mapping: any `Err` from `parse`, argument decoding, or a
dispatched command propagates with `?` in `run`
(`crates/desktop/src/main.rs:38::run`, `crates/desktop/src/main.rs:45::run`,
`crates/desktop/src/main.rs:49`-`51::run`, `crates/desktop/src/main.rs:61::run`)
to `main`, which logs the error string as an error line and returns
`ExitCode::FAILURE` (1) (`crates/desktop/src/main.rs:22`-`28::main`). No
usage text is printed on a parse error; the only output is that one log
line (`crates/desktop/src/main.rs:24`-`26::main`). Success paths return
`ExitCode::SUCCESS` (0) (`crates/desktop/src/main.rs:63::run`), except
Doctor, which returns whatever `doctor::run()` returns
(`crates/desktop/src/main.rs:56::run`): `FAILURE` iff any check is `Fail`,
else `SUCCESS` (Linux `crates/desktop/src/doctor/linux.rs:17`-`21::run`,
Windows `crates/desktop/src/doctor/windows.rs:81`-`85::run`).

What each non-daemon command mutates (cited boundary only; internals are
subagent 2's territory): `devices` lists via daemon IPC when a daemon
answers and falls back to the saved trust store otherwise
(`crates/desktop/src/devices.rs:71`-`90::list`); `forget NAME|ID` removes
one phone via IPC or, offline, through the lock-holding saved-store path
(`crates/desktop/src/devices.rs:92`-`101::forget`,
`crates/desktop/src/devices.rs:136`-`143::forget_saved`,
`crates/desktop/src/devices.rs:158`-`169::change_saved` — note the offline
path takes `agent_lock` and errors `"omamic is starting; try again shortly"`
when it is held, `crates/desktop/src/devices.rs:164::change_saved`);
`forget --all` empties the store
(`crates/desktop/src/devices.rs:103`-`119::forget_all`,
`crates/desktop/src/devices.rs:145`-`154::forget_all_saved`).
`daemon_running()` is `connect().is_ok_and(|stream| stream.is_some())`
(`crates/desktop/src/devices.rs:123`-`126::daemon_running`); on Linux the
client connect sets a 10 s read timeout
(`crates/desktop/src/devices.rs:242`-`247::connect`) and maps
`NotFound`/`ConnectionRefused` to "no daemon"
(`crates/desktop/src/devices.rs:248`-`257::connect`).

`--first-run` is accepted and discarded as traced above
(`crates/desktop/src/cli.rs:60::parse`); no field carries it into `Run`
(`crates/desktop/src/cli.rs:21`-`25::Command`). Whoever passes it (packaging
is outside this audit) receives no behavioural difference from this parser.

## 9. `doctor`: shared types, then every check

Shared types (`crates/desktop/src/doctor/common.rs:3`-`16::Check`):

```rust
pub struct Check {
    pub label: &'static str,
    pub verdict: Verdict,
    pub detail: String,
    pub fix: Option<String>,
}
pub enum Verdict { Pass, Warn, Fail }
```

Constructors: `pass` (no fix), `warn` (fix attached), `fail` (fix attached)
(`crates/desktop/src/doctor/common.rs:19`-`44::Check`); `failed()` is true
only for `Fail` (`crates/desktop/src/doctor/common.rs:46`-`48::Check::failed`);
`rank()` orders Pass 0 < Warn 1 < Fail 2
(`crates/desktop/src/doctor/common.rs:52`-`58::Check::rank`); `print()`
emits `[OK]`/`[WARN]`/`[FAIL]`, the label/detail line, and a `Fix:` line
when present (`crates/desktop/src/doctor/common.rs:113`-`123::Check::print`).

Models check `Check::models()` (`crates/desktop/src/doctor/common.rs:60::Check::models`):
parses the compile-time-embedded `packaging/models.json` with
`.expect("packaging/models.json is valid")`
(`crates/desktop/src/doctor/common.rs:69`-`71::Check::models`); for each
manifest entry it resolves `crate::audio::voice::model_file(&spec.file)`
(`crates/desktop/src/doctor/common.rs:74::Check::models`); a readable file
whose SHA-256 hex equals `spec.sha256` counts present
(`crates/desktop/src/doctor/common.rs:75`-`80::Check::models`), a readable
file with a different hash **or any read error** (`unwrap_or(false)`,
`crates/desktop/src/doctor/common.rs:76`-`78::Check::models`) counts corrupt;
an unresolvable path counts missing
(`crates/desktop/src/doctor/common.rs:84`-`86::Check::models`). Any corrupt →
`Fail`; else any missing → `Warn` ("only RNNoise is available"); else
`Pass` (`crates/desktop/src/doctor/common.rs:88`-`111::Check::models`); every
branch's fix is the same string "reinstall omamic from the release page; it
bundles the verified models" (`crates/desktop/src/doctor/common.rs:68::Check::models`).
The hash is computed over `std::fs::read` of the whole file
(`crates/desktop/src/doctor/common.rs:76::Check::models`,
`crates/desktop/src/doctor/common.rs:126`-`132::sha256_hex`).

Dispatch: `pub fn run() -> Result<ExitCode, Box<dyn std::error::Error>>`
(`crates/desktop/src/doctor/mod.rs:10::run`); other platforms print
`[WARN] doctor only diagnoses Linux and Windows desktop setups.` and return
`SUCCESS` (`crates/desktop/src/doctor/mod.rs:19`-`24::run`).

### 9.1 Linux checks (every check, probe, verdict, fix)

`run()` executes exactly `[service(), audio(), Check::models(), firewall(), discovery()]`
(`crates/desktop/src/doctor/linux.rs:9::run`); `broken` is any `Fail`
(`crates/desktop/src/doctor/linux.rs:10::run`); exit `FAILURE` iff broken,
else `SUCCESS` with the closing line "everything checks out: open the
omamic app on your phone and tap this computer"
(`crates/desktop/src/doctor/linux.rs:14`-`21::run`). Helper
`fn output(program, args) -> Option<Output>` is `Command::output().ok()`
(`crates/desktop/src/doctor/linux.rs:24`-`26::output`) — spawn failure and
non-zero exit both arrive as values the callers must interpret;
`fn plain(out)` trims lossy stdout (`crates/desktop/src/doctor/linux.rs:28`-`30::plain`);
`fn unit_active(unit)` is `systemctl is-active <unit>` exit-success
(`crates/desktop/src/doctor/linux.rs:32`-`34::unit_active`).

1. `service()` — label "systemd user service"
   (`crates/desktop/src/doctor/linux.rs:36`-`37::service`):
   - Probe 1: `systemctl --user is-enabled omamic`; `installed = plain != "not-found"`;
     spawn failure (`None`) sets `installed = false`
     (`crates/desktop/src/doctor/linux.rs:38`-`41::service`). Exit code of
     `is-enabled` is not consulted (`crates/desktop/src/doctor/linux.rs:38::service`).
   - Probe 2: `crate::devices::daemon_running()`
     (`crates/desktop/src/doctor/linux.rs:42::service`).
   - (installed, running) → `Pass "active (running)"`
     (`crates/desktop/src/doctor/linux.rs:43::service`).
   - (installed, !running): re-probes `systemctl --user is-active omamic`;
     stdout exactly `active` → `Pass "active (running)"`, otherwise
     `Fail "installed but not running"`, fix `systemctl --user enable --now omamic`
     (`crates/desktop/src/doctor/linux.rs:44`-`51::service`).
   - (!installed, running) → `Warn "running in the foreground; it stops when this terminal closes"`,
     same enable fix (`crates/desktop/src/doctor/linux.rs:52`-`56::service`).
   - (!installed, !running) → `Fail "not installed"`, fix
     `follow https://m4marvin.github.io/omamic/install.html`
     (`crates/desktop/src/doctor/linux.rs:57`-`61::service`).
2. `audio()` — label "audio backend" (`crates/desktop/src/doctor/linux.rs:65`-`66::audio`):
   - `pactl info` spawn failure → `Fail "pactl is missing; no sound server can be reached"`,
     fix `sudo pacman -S --needed pipewire-pulse libpulse`
     (`crates/desktop/src/doctor/linux.rs:67`-`73::audio`).
   - `pactl info` exit non-success → `Fail "no PulseAudio/PipeWire server is running"`,
     fix `systemctl --user enable --now pipewire pipewire-pulse`
     (`crates/desktop/src/doctor/linux.rs:74`-`80::audio`).
   - Backend name: first `Server Name: ` line, stripped of
     `"PulseAudio (on "` prefix and `)` suffix, default `"unknown sound server"`
     (`crates/desktop/src/doctor/linux.rs:81`-`87::audio`).
   - Mic probe: `pactl list sources` stdout (exit status not consulted)
     contains a line whose trim starts with `Description: omamic Microphone`
     (`crates/desktop/src/doctor/linux.rs:88`-`92::audio`).
   - Mic present → `Pass "{backend} (omamic Microphone ready)"`
     (`crates/desktop/src/doctor/linux.rs:93`-`94::audio`).
   - Mic absent + `daemon_running()` → `Fail "{backend} is running but omamic Microphone is missing"`,
     fix `systemctl --user restart omamic`
     (`crates/desktop/src/doctor/linux.rs:95`-`100::audio`).
   - Mic absent + daemon not running → `Pass "{backend} (omamic Microphone appears once omamic runs)"`
     — an unconditional Pass (`crates/desktop/src/doctor/linux.rs:101`-`105::audio`).
3. `Check::models()` — as §9 preamble
   (`crates/desktop/src/doctor/linux.rs:9::run`).
4. `firewall()` (`crates/desktop/src/doctor/linux.rs:109::firewall`): for
   each of units `ufw`, `firewalld`, `nftables` where `unit_active` holds,
   push the matching sub-check; the result is the maximum by `rank()`
   (Pass < Warn < Fail), or, when no unit is active,
   `Pass "none of ufw, firewalld or nftables is active; UDP {PORT} is reachable"`
   with `PORT` = 47165 (`crates/desktop/src/doctor/linux.rs:110`-`128::firewall`,
   `crates/core/src/protocol.rs:9::PORT`).
   - `ufw()`: reads `/etc/ufw/user.rules` directly
     (`crates/desktop/src/doctor/linux.rs:134::ufw`); allows iff any line
     contains all three substrings: the port digits, `"udp"`, and `"allow"`
     (`crates/desktop/src/doctor/linux.rs:136`-`138::ufw`) → `Pass "ufw allows UDP {PORT}"`
     (`crates/desktop/src/doctor/linux.rs:139`-`140::ufw`); otherwise
     `Fail "UDP {PORT} appears blocked by ufw"`, fix `sudo ufw allow {PORT}`
     (`crates/desktop/src/doctor/linux.rs:141`-`147::ufw`); read error →
     `Warn "ufw is active but its rules are not readable; UDP {PORT} may be blocked"`,
     same fix (`crates/desktop/src/doctor/linux.rs:149`-`153::ufw`).
   - `firewalld()`: runs `firewall-cmd --query-port {PORT}/udp` (no `--zone`
     argument) (`crates/desktop/src/doctor/linux.rs:159`-`162::firewalld`);
     exit success → `Pass`; spawned-but-failed → `Fail "appears blocked"`;
     spawn failure → `Warn "firewall-cmd is missing"`; fix in both non-pass
     branches: `sudo firewall-cmd --permanent --add-port={PORT}/udp && sudo firewall-cmd --reload`
     (`crates/desktop/src/doctor/linux.rs:162`-`176::firewalld`).
   - `nft()`: runs `nft list ruleset`; exit success + stdout contains the
     literal `udp dport {PORT}` → `Pass "nftables accepts UDP {PORT}"`;
     exit success without the substring → `Fail "appears blocked"`, fix
     `sudo nft add rule inet filter input udp dport {PORT} accept`;
     exit failure → `Warn` with fix
     `sudo nft list ruleset | grep -F "udp dport {PORT}" || sudo nft add rule ...`;
     spawn failure → `Warn "nft is missing"`, same add-rule fix
     (`crates/desktop/src/doctor/linux.rs:179`-`205::nft`).
5. `discovery()` — label "mDNS discovery"
   (`crates/desktop/src/doctor/linux.rs:207`-`208::discovery`):
   - `unit_active("avahi-daemon")` → `Pass "avahi is running; omamic publishes _omamic._udp.local."`
     (`crates/desktop/src/doctor/linux.rs:209`-`214::discovery`) — the probe
     is the unit only; omamic's own publication is not probed.
   - Else `UdpSocket::bind(("0.0.0.0", 5353))`: success → socket dropped,
     `Pass "UDP 5353 is open; omamic publishes _omamic._udp.local. itself"`
     (`crates/desktop/src/doctor/linux.rs:215`-`222::discovery`); `AddrInUse`
     → `Pass "UDP 5353 is already serving mDNS"`
     (`crates/desktop/src/doctor/linux.rs:223`-`225::discovery`) — any holder
     of the port, mDNS or not, takes this branch; any other error → `Warn`
     with fix `pair by IP: enter this computer's address in the omamic app`
     (`crates/desktop/src/doctor/linux.rs:226`-`231::discovery`).

### 9.2 Windows checks (every check, probe, verdict, fix)

`run()` executes exactly `[service(), autostart(), virtual_mic(), mic_privacy(), Check::models(), firewall(), network_profile()]`
(`crates/desktop/src/doctor/windows.rs:65`-`73::run`); `broken` is any
`Fail` (`crates/desktop/src/doctor/windows.rs:74::run`); exit `FAILURE` iff
broken, else `SUCCESS` with closing line "everything checks out: open the
omamic app on your phone and scan the QR code"
(`crates/desktop/src/doctor/windows.rs:78`-`85::run`).
`pub(crate) fn run()` at `crates/desktop/src/doctor/windows.rs:63::run` is
the entry; `pub fn readiness()` (below) reuses two of the checks.

1. `service()` — label "background agent"
   (`crates/desktop/src/doctor/windows.rs:164`-`165::service`):
   `daemon_running()` → `Pass "running"`; otherwise
   `Warn "not running right now"`, fix
   "launch omamic from the Start menu or run `omamicw.exe`"
   (`crates/desktop/src/doctor/windows.rs:166`-`174::service`). There is no
   `Fail` branch in this check.
2. `autostart()` — label "sign-in autostart"
   (`crates/desktop/src/doctor/windows.rs:177`-`178::autostart`): reads
   HKCU `Software\Microsoft\Windows\CurrentVersion\Run` value `omamic`
   (`crates/desktop/src/doctor/windows.rs:27::RUN_SUBKEY`,
   `crates/desktop/src/doctor/windows.rs:179::autostart`); any non-empty
   trimmed string → `Pass "enabled ({cmd})"` with the raw command echoed
   (`crates/desktop/src/doctor/windows.rs:180::autostart`) — the path in the
   string is never resolved or existence-checked; otherwise `Warn "not registered in HKCU Run"`,
   fix "re-run the omamic installer to restore automatic startup"
   (`crates/desktop/src/doctor/windows.rs:181`-`186::autostart`).
3. `virtual_mic()` — label "virtual microphone"
   (`crates/desktop/src/doctor/windows.rs:329`-`330::virtual_mic`), driven by
   `pub fn check_omamic_vad_health() -> VadHealth`
   (`crates/desktop/src/doctor/windows.rs:259::check_omamic_vad_health`),
   `VadHealth::{Healthy, Problem{code, disabled}, Missing}`
   (`crates/desktop/src/doctor/windows.rs:195`-`200::VadHealth`):
   - Health probe: enumerate ROOT device IDs via
     `CM_Get_Device_ID_List_SizeW`/`CM_Get_Device_ID_ListW` with filter
     `"ROOT"` and `CM_GETIDLIST_FILTER_ENUMERATOR`
     (`crates/desktop/src/doctor/windows.rs:260`-`282::check_omamic_vad_health`);
     any API failure or `len <= 1` → `Missing`
     (`crates/desktop/src/doctor/windows.rs:266`-`268::check_omamic_vad_health`,
     `crates/desktop/src/doctor/windows.rs:280`-`282::check_omamic_vad_health`).
     For each ID, `CM_Locate_DevNodeW` then hardware IDs via
     `CM_Get_DevNode_PropertyW(DEVPKEY_Device_HardwareIds)` matched
     case-insensitively against `ROOT\omamic_vad`
     (`crates/desktop/src/doctor/windows.rs:28::OMAMIC_VAD_HWID`,
     `crates/desktop/src/doctor/windows.rs:284`-`301::check_omamic_vad_health`,
     `crates/desktop/src/doctor/windows.rs:202`-`239::devnode_hardware_ids`).
     Problem code: `DEVPKEY_Device_ProblemCode` property, else
     `CM_Get_DevNode_Status` + `DN_HAS_PROBLEM`
     (`crates/desktop/src/doctor/windows.rs:241`-`257::devnode_problem_code`,
     `crates/desktop/src/doctor/windows.rs:302`-`314::check_omamic_vad_health`).
     Non-zero code → record `Problem` (disabled iff code 22) and continue;
     zero/no code (`_`) → `return Healthy` immediately
     (`crates/desktop/src/doctor/windows.rs:315`-`323::check_omamic_vad_health`).
     Loop end → recorded problem or `Missing`
     (`crates/desktop/src/doctor/windows.rs:326::check_omamic_vad_health`).
   - `Healthy` + `crate::audio::wasapi::vad_interface_present()` →
     `Pass "omamic Microphone (ROOT\omamic_vad) active and ready"`
     (`crates/desktop/src/doctor/windows.rs:331`-`337::virtual_mic`).
   - `Healthy` without the audio interface → `Warn` "...audio interface is
     not active yet", fix
     ``re-run `omamic-drvinst.exe install "C:\Program Files\omamic\driver\omamic-vad.inf"` as administrator``
     (`crates/desktop/src/doctor/windows.rs:338`-`344::virtual_mic`) — the
     INF path is a literal in the fix string.
   - `Problem { code: 10 }` → `Fail` "failed to start (Code 10)", fix
     uninstall-then-reinstall (`crates/desktop/src/doctor/windows.rs:346`-`350::virtual_mic`).
   - `Problem { disabled: true }` (code 22) → `Fail` "disabled in Device
     Manager (Code 22)", fix `start ms-settings:sound`
     (`crates/desktop/src/doctor/windows.rs:351`-`355::virtual_mic`).
   - Other `Problem { code }` → `Fail` with the numeric code, fix
     administrator reinstall (`crates/desktop/src/doctor/windows.rs:356`-`360::virtual_mic`).
   - `Missing` + `crate::audio::wasapi::vbcable_present()` → `Warn`
     "using VB-CABLE fallback", fix reinstall native driver
     (`crates/desktop/src/doctor/windows.rs:361`-`367::virtual_mic`).
   - `Missing` otherwise → `Fail` "not installed", fix administrator
     installer / `omamic-drvinst.exe install ...`
     (`crates/desktop/src/doctor/windows.rs:368`-`374::virtual_mic`).
4. `mic_privacy()` — label "microphone privacy"
   (`crates/desktop/src/doctor/windows.rs:189`-`193::mic_privacy`): reads
   HKCU `...CapabilityAccessManager\ConsentStore\microphone` `Value`
   (`crates/desktop/src/doctor/windows.rs:24`-`25::MIC_CONSENT_SUBKEY`) and
   the `NonPackaged` subkey `Value`
   (`crates/desktop/src/doctor/windows.rs:26::MIC_NONPACKAGED_SUBKEY`) via
   `read_hkcu_string` (`crates/desktop/src/doctor/windows.rs:108::read_hkcu_string`),
   then `pub fn evaluate_mic_privacy(main, non_packaged)`
   (`crates/desktop/src/doctor/windows.rs:90::evaluate_mic_privacy`): either
   value, trimmed and case-insensitively equal to `"Deny"`, → `Fail` with
   fix `start ms-settings:privacy-microphone`
   (`crates/desktop/src/doctor/windows.rs:92`-`98::evaluate_mic_privacy`);
   **every other outcome including `(None, None)`** →
   `Pass "desktop apps are allowed to access microphones"`
   (`crates/desktop/src/doctor/windows.rs:99`-`101::evaluate_mic_privacy`).
   The unit test pins `None/None → Pass`
   (`crates/desktop/src/doctor/windows.rs:468`-`469::tests`).
   `read_hkcu_string` implementation facts: opens with
   `RegOpenKeyExW(HKCU, KEY_READ)` (`crates/desktop/src/doctor/windows.rs:112`-`117::read_hkcu_string`);
   sizes with a null-buffer `RegQueryValueExW`, accepting types via the
   nested condition (`reg_type != RRF_RT_REG_SZ`, then re-check
   `reg_type != 1 && reg_type != 2`)
   (`crates/desktop/src/doctor/windows.rs:119`-`139::read_hkcu_string`);
   allocates `div_ceil(bytes,2)` u16s and re-queries
   (`crates/desktop/src/doctor/windows.rs:141`-`153::read_hkcu_string`);
   any non-success second query returns `None`
   (`crates/desktop/src/doctor/windows.rs:154`-`158::read_hkcu_string`).
5. `Check::models()` — as §9 preamble
   (`crates/desktop/src/doctor/windows.rs:70::run`).
6. `firewall()` — label "firewall"
   (`crates/desktop/src/doctor/windows.rs:379`-`380::firewall`): runs
   `netsh advfirewall firewall show rule name=omamic (UDP 47165)` — the rule
   name is a string literal containing `47165`, not formatted from `PORT`
   (`crates/desktop/src/doctor/windows.rs:381`-`390::firewall`);
   `.output().is_ok_and(|out| out.status.success())` → `Pass "Windows Firewall rule allows UDP {PORT}"`
   (`crates/desktop/src/doctor/windows.rs:390`-`392::firewall`); otherwise
   `Warn "scoped rule \"omamic (UDP {PORT})\" not found"` — note the
   remediation and this detail *do* format `PORT`
   (`crates/desktop/src/doctor/windows.rs:393`-`400::firewall`) — with fix
   `netsh advfirewall firewall add rule name="omamic (UDP {PORT})" dir=in action=allow program="C:\Program Files\omamic\omamic.exe" protocol=UDP localport={PORT} profile=private,domain`
   (`crates/desktop/src/doctor/windows.rs:397`-`399::firewall`) — the
   `program=` path is a literal. There is no `Fail` branch.
   [UNVERIFIED / AMBIGUOUS]: whether `netsh ... show rule` for a missing
   rule exits non-zero; the code treats spawn errors and non-success exits
   identically (`crates/desktop/src/doctor/windows.rs:389`-`390::firewall`).
7. `network_profile()` — label "network profile"
   (`crates/desktop/src/doctor/windows.rs:404`-`405::network_profile`):
   calls `is_public_network_active()`
   (`crates/desktop/src/doctor/windows.rs:421::is_public_network_active`) —
   `CoInitializeEx(COINIT_MULTITHREADED)` with a `CoUninitialize` guard only
   when init succeeded (`crates/desktop/src/doctor/windows.rs:422`-`432::is_public_network_active`),
   `CoCreateInstance(NetworkListManager)`, `GetNetworks(NLM_ENUM_NETWORK_CONNECTED)`,
   any connected network with `GetCategory() == NLM_NETWORK_CATEGORY_PUBLIC`
   → `Ok(true)` (`crates/desktop/src/doctor/windows.rs:434`-`456::is_public_network_active`).
   `Ok(true)` → `Warn` "active network profile is Public...", fix
   `start ms-settings:network-wifi`
   (`crates/desktop/src/doctor/windows.rs:406`-`411::network_profile`);
   `Ok(false)` — including the zero-connected-networks case, where the loop
   simply never returns true — → `Pass "Private/Domain network profile active"`
   (`crates/desktop/src/doctor/windows.rs:412::network_profile`,
   `crates/desktop/src/doctor/windows.rs:440`-`456::is_public_network_active`);
   `Err` → `Warn "could not inspect network profile ({error})"`, same fix
   (`crates/desktop/src/doctor/windows.rs:413`-`417::network_profile`). No
   `Fail` branch.

`pub fn readiness() -> Readiness` (`crates/desktop/src/doctor/windows.rs:38::readiness`)
reuses only `virtual_mic()` and `network_profile()`
(`crates/desktop/src/doctor/windows.rs:39`-`40::readiness`) and maps verdicts:
mic Pass → `"omamic Microphone ready"`, Warn → `"Using fallback mic"`,
other → `"Driver issue"` (`crates/desktop/src/doctor/windows.rs:41`-`48::readiness`)
— the Warn label is emitted for *both* Warn branches of `virtual_mic`
(VB-CABLE present, and device-node-present-but-interface-inactive,
`crates/desktop/src/doctor/windows.rs:338`-`344::virtual_mic` vs
`crates/desktop/src/doctor/windows.rs:361`-`367::virtual_mic`); network Pass
→ `"Network ready"`, anything else → `"Public Wi-Fi"`
(`crates/desktop/src/doctor/windows.rs:49`-`54::readiness`). `Readiness`
fields are `mic_ready/mic_label/network_ready/network_label`
(`crates/desktop/src/doctor/windows.rs:30`-`36::Readiness`).

## 10. `ui_state.rs`: fields, writers, readers

Struct verbatim (`crates/desktop/src/ui_state.rs:11`-`27::UiState`):

```rust
pub struct UiState {
    connected_phone: Mutex<Option<String>>,
    rtt_ms: AtomicU32,
    muted: AtomicBool,
    mic_level_bits: AtomicU32,
    mic_available: AtomicBool,
    paired_empty: AtomicBool,
    qr_pairing_active: AtomicBool,
    just_paired_phone: Mutex<Option<String>>,
    pairing_uri: Mutex<Option<String>>,
    pairing_endpoint: Mutex<Option<String>>,
    update_version: Mutex<Option<String>>,
    suspended: AtomicBool,
    power_tx: mpsc::UnboundedSender<PowerEvent>,
    power_rx: Mutex<Option<mpsc::UnboundedReceiver<PowerEvent>>>,
    refresh_cb: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}
```

`pub enum PowerEvent { Suspend, Resume }`
(`crates/desktop/src/ui_state.rs:5`-`9::PowerEvent`).
Constructor `pub fn new(mic_available: bool) -> Arc<Self>`
(`crates/desktop/src/ui_state.rs:30::UiState::new`) creates the unbounded
power channel and initialises `rtt_ms = u32::MAX` (the "no RTT" sentinel),
`mic_level_bits = 0.0f32.to_bits()`, `power_rx = Some(rx)`
(`crates/desktop/src/ui_state.rs:31`-`49::UiState::new`).
`rtt_ms()` maps the sentinel back to `None`
(`crates/desktop/src/ui_state.rs:98`-`101::UiState::rtt_ms`);
`set_rtt_ms` stores `unwrap_or(u32::MAX)`
(`crates/desktop/src/ui_state.rs:92`-`96::UiState::set_rtt_ms`).
`is_suspended()` carries `#[allow(dead_code)]`
(`crates/desktop/src/ui_state.rs:73`-`76::UiState::is_suspended`) and has no
caller in `crates/desktop/src` (grep: only the definition) — [DEAD CODE].

Writers and their call sites (verified by grep over `crates/desktop/src`):

- `set_connected` (`crates/desktop/src/ui_state.rs:78::UiState::set_connected`):
  server connection open/close
  (`crates/desktop/src/server.rs:384`, `crates/desktop/src/server.rs:389`).
- `set_rtt_ms`: server (`crates/desktop/src/server.rs:385`).
- `set_just_paired_phone`: pairing window clear on open
  (`crates/desktop/src/windows/pairing_window.rs:65::show_or_focus`) and the
  server pairing path (`crates/desktop/src/server.rs:575`).
- `set_pairing_info(uri, endpoint)` (`crates/desktop/src/ui_state.rs:166`):
  server listen (`crates/desktop/src/server.rs:223`-`226::listen`).
- `set_qr_pairing_active`: pairing window open/create-fail/destroy
  (`crates/desktop/src/windows/pairing_window.rs:66::show_or_focus`,
  `crates/desktop/src/windows/pairing_window.rs:141::show_or_focus`,
  `crates/desktop/src/windows/pairing_window.rs:300::wnd_proc`).
- `set_mic_level`: stream layer
  (`crates/desktop/src/stream.rs:985`, `crates/desktop/src/stream.rs:988`).
- `set_mic_available`: WASAPI device events
  (`crates/desktop/src/audio/wasapi/mod.rs:613::run`,
  `crates/desktop/src/audio/wasapi/mod.rs:647::run`).
- `set_update_version`: tray update thread only
  (`crates/desktop/src/windows/tray.rs:102`-`104::start`).
- `toggle_muted` (`crates/desktop/src/ui_state.rs:107::UiState::toggle_muted`):
  tray menu (`crates/desktop/src/windows/tray.rs:401`-`403::wnd_proc`).
- `send_power_event` (`crates/desktop/src/ui_state.rs:65::UiState::send_power_event`):
  tray `WM_POWERBROADCAST` (`crates/desktop/src/windows/tray.rs:431`-`434::wnd_proc`);
  stores the `suspended` atomic first, then `let _ = self.power_tx.send(event);`
  (`crates/desktop/src/ui_state.rs:65`-`71::UiState::send_power_event`).
  The receiver is claimed once via `take_power_rx()`
  (`crates/desktop/src/ui_state.rs:61`-`63::UiState::take_power_rx`) by the
  engine listen loop (`crates/desktop/src/server.rs:228::listen`).
- `set_refresh_callback` (`crates/desktop/src/ui_state.rs:51`): tray start
  (`crates/desktop/src/windows/tray.rs:87`-`95::start`). `notify_ui()` locks
  `refresh_cb`, and **invokes the callback while that guard is still live**
  (`crates/desktop/src/ui_state.rs:55`-`59::UiState::notify_ui`); the
  installed callback posts `WM_TRAY_REFRESH` and calls
  `pairing_window::notify_if_open()`
  (`crates/desktop/src/windows/tray.rs:88`-`95::start`).

Readers: tray tooltip/menu (`format_tooltip` reads `mic_available`,
`connected_phone`, `is_muted`, `rtt_ms`,
`crates/desktop/src/windows/tray.rs:42`-`57::format_tooltip`), pairing paint
(`mic_level`, `just_paired_phone`, `pairing_uri`, `pairing_endpoint`,
`crates/desktop/src/windows/pairing_window.rs:462::paint_window`,
`:487::paint_window`, `:562::paint_window`, `:603`-`606::paint_window`),
and the WASAPI tray-argument evaluation `ui.paired_empty()`
(`crates/desktop/src/audio/wasapi/mod.rs:553`-`554::run`).

Every `Mutex` access in this file unwraps:
`refresh_cb` (lines 52, 56), `power_rx` (62), `connected_phone` (79, 80, 89),
`just_paired_phone` (158, 163), `pairing_uri`/`pairing_endpoint` (167, 168,
173, 178), `update_version` (181, 186) — all `.lock().unwrap()` in
`crates/desktop/src/ui_state.rs` (grep-verified line list in §10 header
tracing). `set_connected` locks `connected_phone` twice in sequence
(`crates/desktop/src/ui_state.rs:79`-`80::UiState::set_connected`).
`toggle_muted` is a non-atomic load-then-store
(`crates/desktop/src/ui_state.rs:107`-`110::UiState::toggle_muted`).
`set_mic_level` clamps to `[0.0, 1.0]` and forces 0.0 while muted
(`crates/desktop/src/ui_state.rs:118`-`126::UiState::set_mic_level`).

## 11. Update check (`update_check.rs`)

Constants: `CHECK_INTERVAL = 24 * 60 * 60` seconds
(`crates/desktop/src/update_check.rs:5::CHECK_INTERVAL`), host
`api.github.com` (`crates/desktop/src/update_check.rs:6::RELEASES_API_HOST`),
path `/repos/M4Marvin/omamic/releases/latest`
(`crates/desktop/src/update_check.rs:7::RELEASES_API_PATH`),
`pub const RELEASES_PAGE_URL = "https://github.com/M4Marvin/omamic/releases/latest"`
(`crates/desktop/src/update_check.rs:8::RELEASES_PAGE_URL`).

Types: `pub struct UpdateInfo { pub version: String, pub url: String }`
(`crates/desktop/src/update_check.rs:10`-`14::UpdateInfo`); private
`struct GitHubRelease { tag_name: String, html_url: String (default),
prerelease: bool (default), draft: bool (default) }`
(`crates/desktop/src/update_check.rs:16`-`25::GitHubRelease`).

Parsing: `pub fn parse_semver(raw: &str) -> Option<(u64,u64,u64)>`
(`crates/desktop/src/update_check.rs:29::parse_semver`) trims, strips one
leading `v`, rejects any `-` (pre-release), requires exactly three
dot-separated `u64` parts (`crates/desktop/src/update_check.rs:30`-`42::parse_semver`).
`pub fn is_newer(candidate, current) -> bool` is strict tuple `>` with
parse failure → false (`crates/desktop/src/update_check.rs:45`-`50::is_newer`).
`pub fn parse_release_json(body: &[u8], current_version: &str) -> Option<UpdateInfo>`
(`crates/desktop/src/update_check.rs:52::parse_release_json`): JSON parse
failure → `None`; `draft || prerelease` → `None`; not newer → `None`;
version = tag minus one `v`; URL = `html_url` iff it starts with
`https://`, else the constant releases page
(`crates/desktop/src/update_check.rs:52`-`72::parse_release_json`).

Scheduling: `fn should_check_now(stamp_path, now_secs) -> bool`
(`crates/desktop/src/update_check.rs:74::should_check_now`) returns true on
any read failure or parse failure of the stamp file
(`crates/desktop/src/update_check.rs:75`-`80::should_check_now`), else
`now.saturating_sub(last) >= CHECK_INTERVAL.as_secs()`
(`crates/desktop/src/update_check.rs:81::should_check_now`).
`fn record_check(stamp_path, now_secs)` is
`let _ = std::fs::write(stamp_path, now_secs.to_string());`
(`crates/desktop/src/update_check.rs:84`-`86::record_check`) — non-atomic,
result discarded. `fn unix_now()` maps pre-epoch clocks to 0
(`crates/desktop/src/update_check.rs:88`-`92::unix_now`).

Windows-only entry `#[cfg(windows)] pub fn check_once_if_due(enabled: bool) -> Option<UpdateInfo>`
(`crates/desktop/src/update_check.rs:94`-`95::check_once_if_due`):

1. `cfg!(debug_assertions) || !enabled` → `None`
   (`crates/desktop/src/update_check.rs:96`-`98::check_once_if_due`).
2. Stamp path from `identity::directory()`; `directory()` error → `None`
   via `.ok()?` (`crates/desktop/src/update_check.rs:99`-`100::check_once_if_due`).
3. Not due → `None` (`crates/desktop/src/update_check.rs:102`-`104::check_once_if_due`).
4. `record_check(&stamp, now)` **before** fetching
   (`crates/desktop/src/update_check.rs:105::check_once_if_due`).
5. `fetch_latest_release_winhttp()?` then
   `parse_release_json(&body, env!("CARGO_PKG_VERSION"))`
   (`crates/desktop/src/update_check.rs:106`-`107::check_once_if_due`).

Fetch (`#[cfg(windows)] fn fetch_latest_release_winhttp() -> Option<Vec<u8>>`,
`crates/desktop/src/update_check.rs:110`-`111::fetch_latest_release_winhttp`):
WinHTTP session (`WINHTTP_ACCESS_TYPE_DEFAULT_PROXY`), connect to
`RELEASES_API_HOST` on literal port `443`
(`crates/desktop/src/update_check.rs:150::fetch_latest_release_winhttp`),
request flags exactly `WINHTTP_FLAG_SECURE`
(`crates/desktop/src/update_check.rs:156`-`166::fetch_latest_release_winhttp`),
no custom headers or body (`crates/desktop/src/update_check.rs:172::fetch_latest_release_winhttp`),
no timeout calls anywhere in the function
(`crates/desktop/src/update_check.rs:110`-`212::fetch_latest_release_winhttp`);
every failure returns `None`; handles are RAII-closed by `HandleGuard`
(`crates/desktop/src/update_check.rs:119`-`127::fetch_latest_release_winhttp`);
response body accumulated until `available == 0`, returning `None` if the
cumulative size would exceed `256 * 1024` bytes
(`crates/desktop/src/update_check.rs:182`-`212::fetch_latest_release_winhttp`).
HTTP status is never queried in this function
(`crates/desktop/src/update_check.rs:110`-`212::fetch_latest_release_winhttp`) —
the body is parsed as JSON regardless of status, and only the JSON shape
decides (`crates/desktop/src/update_check.rs:52`-`53::parse_release_json`).

Caller: only the tray update thread, gated on `Settings.check_updates`
being passed in by WASAPI run (§13, `crates/desktop/src/windows/tray.rs:97`-`106::start`).
No Linux caller exists: `check_once_if_due`'s only caller in the tree is
the Windows tray (`crates/desktop/src/windows/tray.rs:102::start`), and the
function itself is `#[cfg(windows)]`
(`crates/desktop/src/update_check.rs:94::check_once_if_due`) — while
`Settings.check_updates` defaults to `true` on all platforms
(`crates/desktop/src/settings.rs:27`-`28::Settings`).

## 12. First-run notification (`notification.rs`, Linux only)

Module gate: compiled only on `target_os = "linux"`
(`crates/desktop/src/main.rs:9`-`10`). Entry
`pub async fn welcome()` (`crates/desktop/src/notification.rs:10::welcome`)
steps, all filesystem work inside `tokio::task::spawn_blocking`:

1. Compute the marker path `platform::directory()/welcomed` in a blocking
   task (`crates/desktop/src/notification.rs:11`-`15::welcome`); directory
   error → `warning!("cannot record the omamic welcome: {error}")` and
   return (`crates/desktop/src/notification.rs:16`-`20::welcome`); task
   panic/join error → `warning!("welcome marker task failed: {error}")` and
   return (`crates/desktop/src/notification.rs:19`-`20::welcome`).
2. Existence check in a second blocking task moving the marker path
   (`crates/desktop/src/notification.rs:21::welcome`); exists → return
   silently (`crates/desktop/src/notification.rs:22`-`24::welcome`).
3. `notify().await`; on error →
   `warning!("no desktop notification ({error}); open the omamic app on your phone and tap this computer")`
   and return **without writing the marker**
   (`crates/desktop/src/notification.rs:27`-`31::welcome`) — so the welcome
   is retried on the next start, matching the doc comment's claim
   (`crates/desktop/src/notification.rs:7`-`9::welcome`).
4. Only after a successful notify: a third blocking task recomputes the
   directory and `std::fs::write(directory.join("welcomed"), b"")`
   (`crates/desktop/src/notification.rs:34`-`38::welcome`); errors are
   warnings (`crates/desktop/src/notification.rs:39`-`43::welcome`).
   `write` truncates/creates directly — not `write_atomic`, no
   `create_directory` call in this file (`crates/desktop/src/notification.rs:10`-`44::welcome`);
   the directory's existence at this point depends on the earlier
   `server::claim` `create_dir_all` (`crates/desktop/src/server.rs:145::claim`).

`async fn notify() -> zbus::Result<()>` (`crates/desktop/src/notification.rs:46::notify`):
opens a fresh `Connection::session()` (`crates/desktop/src/notification.rs:51::notify`),
builds a proxy for `org.freedesktop.Notifications` at
`/org/freedesktop/Notifications` (`crates/desktop/src/notification.rs:52`-`58::notify`),
and calls `Notify` with arguments exactly
`("omamic", 0u32, "audio-input-microphone", "omamic ready", "Open the app on your phone and tap this computer.", [], {}, -1i32)`
(`crates/desktop/src/notification.rs:63`-`77::notify`) — expire timeout
`-1` (server default) as the last argument
(`crates/desktop/src/notification.rs:74::notify`). No timeout wrapper
appears in this file (`crates/desktop/src/notification.rs:46`-`79::notify`).
Trigger: exactly one spawned call per engine start, Linux only, after the
endpoint is listening (`crates/desktop/src/server.rs:233`-`234::listen`),
and only until the marker exists (§12 step 2). The task is spawned detached
and never awaited (`crates/desktop/src/server.rs:234::listen`).

## 13. Windows tray and pairing window lifecycle

Module surface is exactly two files (`crates/desktop/src/windows/mod.rs:1`-`2`):
`pub mod pairing_window; pub mod tray;`.

### 13.1 Tray (`tray.rs`)

Constants: message IDs `WM_TRAY_ICON = WM_APP+1`, `WM_TRAY_REFRESH = WM_APP+2`,
`WM_TRAY_QUIT = WM_APP+3` (`crates/desktop/src/windows/tray.rs:25`-`27`),
`TRAY_UID = 1` (`crates/desktop/src/windows/tray.rs:28`), menu commands
`CMD_MUTE 1001, CMD_PAIR_QR 1002, CMD_DOCTOR 1003, CMD_UPDATE 1004, CMD_QUIT 1005`
(`crates/desktop/src/windows/tray.rs:30`-`34`), power codes
`PBT_APMSUSPEND 4`, `PBT_APMRESUMESUSPEND 7`, `PBT_APMRESUMEAUTOMATIC 18`
(`crates/desktop/src/windows/tray.rs:21`-`23`). `static TRAY_HWND: AtomicIsize = 0`
(`crates/desktop/src/windows/tray.rs:36::TRAY_HWND`).

Start: `pub fn start(ui: Arc<UiState>, open_initial_qr: bool, check_updates: bool, on_quit: impl Fn() + Send + 'static) -> TrayHandle`
(`crates/desktop/src/windows/tray.rs:81`-`86::start`):

1. Installs the refresh callback **before** spawning the tray thread; the
   callback loads `TRAY_HWND` and posts `WM_TRAY_REFRESH` if non-zero, then
   calls `pairing_window::notify_if_open()`
   (`crates/desktop/src/windows/tray.rs:87`-`95::start`).
2. If `check_updates`: spawns thread `omamic-update` running
   `check_once_if_due(true)` and, on `Some`, `ui.set_update_version(...)`;
   the spawn result is discarded with `let _ =`
   (`crates/desktop/src/windows/tray.rs:97`-`106::start`).
   Note the literal `true`: the `enabled` argument is not the passed
   `check_updates` value forwarded per-call — gating is by whether this
   block runs at all (`crates/desktop/src/windows/tray.rs:97::start`,
   `crates/desktop/src/windows/tray.rs:102::start`).
3. Spawns thread `omamic-tray` running `run_loop`; spawn failure logs
   `warning!("Windows tray thread failed to start: {error}")` and yields
   `TrayHandle { thread: None }` (`crates/desktop/src/windows/tray.rs:108`-`115::start`).

`TrayHandle` (`crates/desktop/src/windows/tray.rs:64`-`66::TrayHandle`) drop:
loads `TRAY_HWND`; if non-zero posts `WM_TRAY_QUIT`; then joins the thread
discarding the join result (`let _ = thread.join();`)
(`crates/desktop/src/windows/tray.rs:68`-`79::impl Drop for TrayHandle`).
There is no timeout on that join (`crates/desktop/src/windows/tray.rs:75`-`77::impl Drop for TrayHandle`).

`fn run_loop(ui, open_initial_qr, on_quit)` (`crates/desktop/src/windows/tray.rs:117::run_loop`):
registers class `"omamicTrayWindow"` ignoring the `RegisterClassExW` result
(`crates/desktop/src/windows/tray.rs:118`-`138::run_loop`); leaks `TrayState`
via `Box::into_raw` (`crates/desktop/src/windows/tray.rs:140`-`143::run_loop`);
creates the hidden window with that pointer as `lpParam`
(`crates/desktop/src/windows/tray.rs:146`-`161::run_loop`); on null hwnd
reclaims the box and returns silently
(`crates/desktop/src/windows/tray.rs:162`-`166::run_loop`); stores
`TRAY_HWND` (`crates/desktop/src/windows/tray.rs:168::run_loop`); adds the
icon (`add_or_update_tray(hwnd, &ui, true)`,
`crates/desktop/src/windows/tray.rs:169::run_loop`); if `open_initial_qr`
calls `pairing_window::show_or_focus(&ui)`
(`crates/desktop/src/windows/tray.rs:171`-`173::run_loop`); then pumps
`GetMessageW`/`TranslateMessage`/`DispatchMessageW` until `ret <= 0`
(`crates/desktop/src/windows/tray.rs:175`-`186::run_loop`).

Icon handling: `fn add_or_update_tray(hwnd, ui, add)` builds
`NOTIFYICONDATAW` with `NIF_MESSAGE | NIF_ICON | NIF_TIP`, default icon
`IDI_APPLICATION`, tooltip from `format_tooltip` truncated to 127 chars
(`crates/desktop/src/windows/tray.rs:42`-`57::format_tooltip`,
`crates/desktop/src/windows/tray.rs:189`-`208::add_or_update_tray`), and
calls `Shell_NotifyIconW(NIM_ADD|NIM_MODIFY)` discarding the return value
(`crates/desktop/src/windows/tray.rs:209`-`212::add_or_update_tray`).
`fn remove_tray` calls `NIM_DELETE` discarding the result
(`crates/desktop/src/windows/tray.rs:214`-`223::remove_tray`). Message
`WM_TRAY_REFRESH` re-adds with `NIM_MODIFY`
(`crates/desktop/src/windows/tray.rs:355`-`369::wnd_proc`). No
`TaskbarCreated` broadcast handling exists in this file
(`crates/desktop/src/windows/tray.rs:333`-`474::wnd_proc` handles only
`WM_CREATE`, `WM_TRAY_REFRESH`, `WM_TRAY_ICON`, `WM_COMMAND`,
`WM_POWERBROADCAST`, `WM_TRAY_QUIT`, `WM_DESTROY`).

`wnd_proc` (`crates/desktop/src/windows/tray.rs:333::wnd_proc`):
`WM_CREATE` stores `TrayState*` in `GWLP_USERDATA`
(`crates/desktop/src/windows/tray.rs:340`-`354::wnd_proc`);
`WM_TRAY_ICON` with `WM_LBUTTONUP` or `WM_RBUTTONUP` in the low word of
`lparam` opens the context menu (`crates/desktop/src/windows/tray.rs:370`-`387::wnd_proc`);
`WM_COMMAND` dispatches Mute (`ui.toggle_muted()`), Pair-QR
(`show_or_focus`), Doctor, Update, Quit
(`crates/desktop/src/windows/tray.rs:388`-`418::wnd_proc`);
`WM_POWERBROADCAST` maps suspend/resume codes to `UiState` power events and
returns `1` (`crates/desktop/src/windows/tray.rs:419`-`439::wnd_proc`);
`WM_TRAY_QUIT` destroys the window
(`crates/desktop/src/windows/tray.rs:440`-`444::wnd_proc`);
`WM_DESTROY` zeroes `TRAY_HWND`, removes the icon, frees `TrayState` once,
clears `GWLP_USERDATA`, and `PostQuitMessage(0)`
(`crates/desktop/src/windows/tray.rs:445`-`470::wnd_proc`).

Context menu (`fn show_context_menu`, `crates/desktop/src/windows/tray.rs:225::show_context_menu`):
disabled header item with the tooltip text; Mute/Unmute enabled only when a
phone is connected; separators; "Pair new phone (QR)..."; "Run Doctor"; an
"Update available: v{ver} →" item only when `ui.update_version()` is `Some`;
"Quit" (`crates/desktop/src/windows/tray.rs:232`-`276::show_context_menu`).
Placement uses `GetCursorPos` + `SetForegroundWindow` + `TrackPopupMenu`
with `TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON`, then `DestroyMenu`
(`crates/desktop/src/windows/tray.rs:278`-`297::show_context_menu`); the
`TrackPopupMenu` return is discarded (`crates/desktop/src/windows/tray.rs:284`-`294::show_context_menu`).

Doctor/Update actions: `fn run_doctor_console()` builds
`cmd.exe /c ""{exe}" doctor & pause"` from `current_exe().display()` by
string formatting and `ShellExecuteW("open", ..., SW_SHOWNORMAL)`, result
discarded, whole body skipped when `current_exe()` errors
(`crates/desktop/src/windows/tray.rs:299`-`315::run_doctor_console`);
`fn open_releases_page()` `ShellExecuteW`s `RELEASES_PAGE_URL`, result
discarded (`crates/desktop/src/windows/tray.rs:317`-`331::open_releases_page`).

The tray is started exactly once, from WASAPI run, with
`open_initial_qr = ui.paired_empty()` read after `server::start` has set it
(`crates/desktop/src/audio/wasapi/mod.rs:532::run`,
`crates/desktop/src/audio/wasapi/mod.rs:553`-`554::run`,
`crates/desktop/src/server.rs:162::start`); the returned handle is bound to
`_tray` (`crates/desktop/src/audio/wasapi/mod.rs:553::run`), so it drops when
`wasapi::run` returns — after `network.finish()?`
(`crates/desktop/src/audio/wasapi/mod.rs:666`-`667::run`).

### 13.2 Pairing window (`pairing_window.rs`)

Constants: client size `CLIENT_W = 480`, `CLIENT_H = 360`
(`crates/desktop/src/windows/pairing_window.rs:25`-`26`),
`TIMER_REFRESH_ID = 1` (`crates/desktop/src/windows/pairing_window.rs:27`),
`pub const WM_PAIRING_REFRESH = WM_APP + 10`
(`crates/desktop/src/windows/pairing_window.rs:28`), `static ACTIVE_HWND: AtomicIsize = 0`
(`crates/desktop/src/windows/pairing_window.rs:40::ACTIVE_HWND`).

Entry `pub fn show_or_focus(ui: &Arc<UiState>)`
(`crates/desktop/src/windows/pairing_window.rs:54::show_or_focus`):
if `ACTIVE_HWND != 0`, `ShowWindow(SW_SHOWNORMAL)` + `SetForegroundWindow`
and return (`crates/desktop/src/windows/pairing_window.rs:55`-`63::show_or_focus`);
otherwise clears `just_paired_phone`, sets `qr_pairing_active = true`
(`crates/desktop/src/windows/pairing_window.rs:65`-`66::show_or_focus`),
registers class `"omamicPairingWindow"` ignoring the result
(`crates/desktop/src/windows/pairing_window.rs:75`-`90::show_or_focus`),
computes the frame via `AdjustWindowRectEx` and centres it in the work area
(`crates/desktop/src/windows/pairing_window.rs:92`-`113::show_or_focus`),
`Box::into_raw(WindowState)` (`crates/desktop/src/windows/pairing_window.rs:115`-`119::show_or_focus`),
`CreateWindowExW(WS_EX_APPWINDOW, ...)` on the **calling** thread
(`crates/desktop/src/windows/pairing_window.rs:121`-`137::show_or_focus`);
null hwnd → reclaim state, `set_qr_pairing_active(false)`, return
(`crates/desktop/src/windows/pairing_window.rs:138`-`143::show_or_focus`);
then stores `ACTIVE_HWND`, sets immersive dark mode attribute `1`, shows
(`crates/desktop/src/windows/pairing_window.rs:145`-`158::show_or_focus`).
Call sites are only the tray thread itself: initial-open from `run_loop`
(`crates/desktop/src/windows/tray.rs:171`-`173::run_loop`) and menu command
(`crates/desktop/src/windows/tray.rs:404`-`406::wnd_proc`). `pub fn notify_if_open()`
(`crates/desktop/src/windows/pairing_window.rs:46::notify_if_open`) loads
`ACTIVE_HWND` and posts `WM_PAIRING_REFRESH`, discarding the `PostMessageW`
result (`crates/desktop/src/windows/pairing_window.rs:46`-`52::notify_if_open`).

`wnd_proc` (`crates/desktop/src/windows/pairing_window.rs:196::wnd_proc`):
`WM_CREATE` stores `WindowState*`, then `SetTimer(hwnd, 1, 50, None)` — a
50 ms timer (`crates/desktop/src/windows/pairing_window.rs:203`-`219::wnd_proc`);
`WM_TIMER | WM_PAIRING_REFRESH` → `InvalidateRect(hwnd, null, 0)`
(`crates/desktop/src/windows/pairing_window.rs:220`-`224::wnd_proc`);
`WM_LBUTTONUP` point-tests three fixed rects — network pill (any state),
and, only when `just_paired_phone().is_some()`, the default-mic button and
Done button (`crates/desktop/src/windows/pairing_window.rs:165`-`194` rect
helpers, `crates/desktop/src/windows/pairing_window.rs:225`-`260::wnd_proc`);
the network-pill branch calls `readiness()` and opens
`ms-settings:network-wifi` when `!network_ready`
(`crates/desktop/src/windows/pairing_window.rs:239`-`243::wnd_proc`);
default-mic click calls `set_default_omamic_mic()`, setting
`default_mic_set` on success or opening `ms-settings:sound` on failure
(`crates/desktop/src/windows/pairing_window.rs:245`-`252::wnd_proc`);
Done → `DestroyWindow` (`crates/desktop/src/windows/pairing_window.rs:253`-`256::wnd_proc`);
`WM_PAINT` → `BeginPaint`/`paint_window`/`EndPaint`
(`crates/desktop/src/windows/pairing_window.rs:261`-`280::wnd_proc`);
`WM_CLOSE` → `DestroyWindow` (daemon continues; no quit posted)
(`crates/desktop/src/windows/pairing_window.rs:281`-`285::wnd_proc`);
`WM_DESTROY` zeroes `ACTIVE_HWND`, `KillTimer`, frees `WindowState` once,
`set_qr_pairing_active(false)`, clears `GWLP_USERDATA`
(`crates/desktop/src/windows/pairing_window.rs:286`-`311::wnd_proc`).

Paint (`fn paint_window`, `crates/desktop/src/windows/pairing_window.rs:401::paint_window`):
begins with `let ready = readiness();` — the full doctor readiness probe
(PnP enumeration + COM network list, §9.2 items 3 and 7) on every paint
(`crates/desktop/src/windows/pairing_window.rs:415`-`416::paint_window`),
which, via the 50 ms timer, is up to 20 times per second while the window
exists on the tray thread. It allocates four GDI fonts per paint
(`crates/desktop/src/windows/pairing_window.rs:410`-`413::paint_window`) and
deletes them at the end (`crates/desktop/src/windows/pairing_window.rs:638`-`645::paint_window`).
Two content states: proof-of-life when `just_paired_phone()` is `Some`
(mic meter from `ui.mic_level()`, buttons; lines 462-544) and QR otherwise
(lines 545-636) — QR rendered only when `pairing_uri()` is `Some` and
`QrCode::new(uri.as_bytes())` succeeds; on QR construction failure nothing
is drawn in that region and no diagnostic is emitted
(`crates/desktop/src/windows/pairing_window.rs:562`-`601::paint_window`).
The endpoint line falls back to `"Starting listener..."`
(`crates/desktop/src/windows/pairing_window.rs:603`-`606::paint_window`);
the caption under it reads "Auto-approves while this window is open"
(`crates/desktop/src/windows/pairing_window.rs:628`-`635::paint_window`),
backed only by the `qr_pairing_active` flag writers listed in §10.

`fn set_default_omamic_mic() -> bool`
(`crates/desktop/src/windows/pairing_window.rs:650`-`651::set_default_omamic_mic`):
`CoInitializeEx(None, COINIT_APARTMENTTHREADED)` result discarded with
`let _ =`, no matching `CoUninitialize` anywhere in the function
(`crates/desktop/src/windows/pairing_window.rs:709`-`710::set_default_omamic_mic`);
enumerates active capture endpoints, matching friendly name containing
`"omamic"` case-insensitively (`crates/desktop/src/windows/pairing_window.rs:712`-`755::set_default_omamic_mic`);
the `PropVariantToStringAlloc` PWSTR is read via `to_string()` and never
freed in the loop (`crates/desktop/src/windows/pairing_window.rs:742`-`748::set_default_omamic_mic`);
then calls the undocumented `IPolicyConfig::set_default_endpoint` (CLSID
`870af99c-...`, `crates/desktop/src/windows/pairing_window.rs:663`-`707::set_default_omamic_mic`)
for Console, Multimedia, and Communications separately and returns their
conjunction — a partial application (some roles set, some failed) returns
`false` with no rollback (`crates/desktop/src/windows/pairing_window.rs:767`-`786::set_default_omamic_mic`).

## Issues & Risks Found

- **[HIGH] `omamicw` spawns a detached, unsupervised daemon and exits 0 regardless of outcome** (`crates/desktop/src/bin/omamicw.rs:13::main`)
  - **Severity:** HIGH — the primary Windows launch path reports success even when the daemon dies instantly, and nothing can ever stop or reap the child through the wrapper.
  - **What happens:** The spawned `Child` handle is dropped immediately — no `wait`, no job object, no handle retained ( §7, `crates/desktop/src/bin/omamicw.rs:9`-`15::main`); only `CREATE_NO_WINDOW` (0x0800_0000) is set (`crates/desktop/src/bin/omamicw.rs:7::main`); once `spawn()` succeeds `main` returns `Ok(())` unconditionally (`crates/desktop/src/bin/omamicw.rs:15::main`) — a spawn *failure* does propagate via `?`, but a daemon that dies any time after spawn is invisible to the wrapper.
  - **Trigger / Impact:** Double-click/autostart launches that fail immediately (e.g. second instance rejected by the agent lock, `crates/desktop/src/server.rs:146::claim`) look successful to the shell/installer; terminating the wrapper process never terminates the daemon (orphan by construction); a crashed daemon is never restarted or reported by this path.

- **[HIGH] Pairing-window paint runs full PnP + COM enumeration every 50 ms on the tray thread** (`crates/desktop/src/windows/pairing_window.rs:416::paint_window`)
  - **Severity:** HIGH — converts a configuration probe into a 20 Hz synchronous workload on the same thread that pumps tray and power-broadcast messages.
  - **What happens:** `WM_TIMER` (50 ms, `crates/desktop/src/windows/pairing_window.rs:217::wnd_proc`) → `InvalidateRect` (`crates/desktop/src/windows/pairing_window.rs:220`-`224::wnd_proc`) → `paint_window` → `readiness()` (`crates/desktop/src/windows/pairing_window.rs:416::paint_window`) → `check_omamic_vad_health()` ROOT enumeration with per-device ConfigMgr calls (`crates/desktop/src/doctor/windows.rs:259`-`327::check_omamic_vad_health`) plus COM `NetworkListManager` creation/enumeration (`crates/desktop/src/doctor/windows.rs:421`-`457::is_public_network_active`), all on the tray message thread (`crates/desktop/src/windows/tray.rs:175`-`186::run_loop`).
  - **Trigger / Impact:** Whenever the pairing window is open: continuous CPU/IO churn, paint jank, and delayed tray-menu and `WM_POWERBROADCAST` handling (power events queue behind paints, `crates/desktop/src/windows/tray.rs:419`-`439::wnd_proc`); a slow ConfigMgr call freezes the window and tray together.

- **[HIGH] `UiState` mutexes are unwrapped everywhere and the refresh callback runs under its lock** (`crates/desktop/src/ui_state.rs:56::UiState::notify_ui`)
  - **Severity:** HIGH — one poisoned or re-entered lock panics whichever thread touches `UiState` next, on engine, audio-adjacent, and tray threads alike.
  - **What happens:** All 14 `Mutex` accesses use `.lock().unwrap()` (§10 line list; count verified in Phase 2); `notify_ui` holds the `refresh_cb` guard across the callback invocation (`crates/desktop/src/ui_state.rs:55`-`59::UiState::notify_ui`), whose installed body posts messages (`crates/desktop/src/windows/tray.rs:88`-`95::start`) — any current or future callback that calls a `UiState` setter (all of which call `notify_ui`) deadlocks on the non-reentrant mutex; a panic while any guard is held poisons every later `unwrap()` in the process.
  - **Trigger / Impact:** A panic in any thread holding `connected_phone`, `refresh_cb`, or another `UiState` mutex (writers include the engine connection tasks, `crates/desktop/src/server.rs:384`-`389`) cascades into panics on subsequent tray/engine operations instead of a contained failure.

- **[HIGH] Oversized or unreadable `settings.json` bricks startup into an endless restart loop, while malformed JSON silently resets** (`crates/desktop/src/settings.rs:62::read`)
  - **Severity:** HIGH — two corruption shapes of the same file have opposite, both-bad outcomes: permanent non-start vs silent total settings loss.
  - **What happens:** `read_limited(path, 4096)` overflow/`InvalidData` and any non-`NotFound` IO error propagate as `Err` (`crates/desktop/src/settings.rs:56::read`, `crates/desktop/src/settings.rs:62::read`, `crates/desktop/src/platform.rs:67`-`80::read_limited`); every backend serve iteration calls `settings::load()?` first (PipeWire `crates/desktop/src/audio/pipewire/mod.rs:78::serve`) and the restart loops retry forever with backoff (`crates/desktop/src/audio/pipewire/mod.rs:46`-`66::run`). Conversely a JSON parse error returns full defaults (`crates/desktop/src/settings.rs:57`-`60::read`) and the next in-memory save overwrites the file (`crates/desktop/src/settings.rs:71`-`74::write`).
  - **Trigger / Impact:** A hand-edited/long-label settings file over 4096 bytes, a permission change, or a transient IO error ⇒ daemon logs a warning and recreates the audio source forever, never serving phones, until a human deletes the file; a truncated-but-readable file ⇒ route/trusted/check_updates silently revert to defaults.

- **[HIGH] Linux doctor UFW check false-fails when the rule file is readable** (`crates/desktop/src/doctor/linux.rs:137::ufw`)
  - **Severity:** HIGH — on the common readable-file path the check's pass condition cannot be met by a standard allow rule, so doctor reports a healthy firewall as blocking.
  - **What happens:** Pass requires one line containing the port digits **and** `"udp"` **and** the literal substring `"allow"` (`crates/desktop/src/doctor/linux.rs:136`-`138::ufw`); UFW's `user.rules` allow entries are iptables `ACCEPT` rules (no `allow` substring is required by the probe), so the readable-and-allowed case falls into `Fail "UDP {PORT} appears blocked by ufw"` with fix `sudo ufw allow {PORT}` (`crates/desktop/src/doctor/linux.rs:141`-`147::ufw`).
  - **Trigger / Impact:** Every UFW-active Linux install where `/etc/ufw/user.rules` is readable gets `FAIL` + exit FAILURE from `omamic doctor` even when UDP 47165 is correctly allowed; users are sent to run a redundant sudo command.

- **[MEDIUM] Corrupt `settings.json` is silently replaced by defaults and then overwritten** (`crates/desktop/src/settings.rs:57::read`)
  - **Severity:** MEDIUM — silent preference loss with only a warning line as evidence.
  - **What happens:** Any serde error (including version-skew shapes, per the pinned test at `crates/desktop/src/settings.rs:119`-`135::tests`) maps to `Settings::default()` (`crates/desktop/src/settings.rs:57`-`60::read`); nothing quarantines the bad file, and the next `save` atomically replaces it (`crates/desktop/src/settings.rs:71`-`74::write`).
  - **Trigger / Impact:** Manual edits, future schema changes, or a partially-written file from another tool wipe route, label, trusted mode, and update preference without an error surfaced to the user or a non-zero exit anywhere.

- **[MEDIUM] `omamicw` always exits `Ok` on Windows, and is a silent no-op stub off Windows** (`crates/desktop/src/bin/omamicw.rs:15::main`)
  - **Severity:** MEDIUM — launch success/failure is unobservable to callers on the platform where the wrapper exists, and meaningless elsewhere.
  - **What happens:** The spawn body is `#[cfg(windows)]` (`crates/desktop/src/bin/omamicw.rs:4::main`); after it (or nothing, on Linux) the function returns `Ok(())` (`crates/desktop/src/bin/omamicw.rs:15::main`). Exit status of the daemon is never read (handle dropped at spawn, §7).
  - **Trigger / Impact:** Installers, autostart entries, and scripts invoking `omamicw` cannot detect daemon failure; a Linux build/install shipping this binary silently does nothing while reporting success. [STUB] off Windows.

- **[MEDIUM] Tray icon is never recreated after an Explorer restart** (`crates/desktop/src/windows/tray.rs:211::add_or_update_tray`)
  - **Severity:** MEDIUM — permanent loss of the only Windows quit/control surface until daemon restart.
  - **What happens:** `NIM_ADD` runs once at startup (`crates/desktop/src/windows/tray.rs:169::run_loop`); refresh uses `NIM_MODIFY` (`crates/desktop/src/windows/tray.rs:366::wnd_proc`), which cannot recreate a deleted icon; `Shell_NotifyIconW` results are discarded (`crates/desktop/src/windows/tray.rs:211::add_or_update_tray`); no `TaskbarCreated` handling exists in `wnd_proc` (§13.1).
  - **Trigger / Impact:** Explorer crash/restart (routine on Windows) removes the icon; the daemon keeps running invisibly with mute/pair/quit unreachable from the tray.

- **[MEDIUM] `TrayHandle` drop joins the tray thread unbounded while a modal menu may be open** (`crates/desktop/src/windows/tray.rs:76::impl Drop for TrayHandle`)
  - **Severity:** MEDIUM — daemon shutdown can hang indefinitely behind a UI state the user may not even see.
  - **What happens:** Drop posts `WM_TRAY_QUIT` only if `TRAY_HWND != 0`, then `let _ = thread.join()` with no timeout (`crates/desktop/src/windows/tray.rs:68`-`79::impl Drop for TrayHandle`); the tray thread can be inside modal `TrackPopupMenu` (`crates/desktop/src/windows/tray.rs:284`-`294::show_context_menu`) when shutdown begins.
  - **Trigger / Impact:** Stop during an open tray menu (service stop, console-close handler path via `stop()` → audio loop exit → handle drop at `crates/desktop/src/audio/wasapi/mod.rs:553`-`554::run`) blocks process exit until the menu is dismissed or the host kills the process; any unsaved in-flight shutdown step behind the drop never runs.

- **[MEDIUM] Tray/update thread spawn and window-creation failures degrade silently to headless** (`crates/desktop/src/windows/tray.rs:111::start`)
  - **Severity:** MEDIUM — total loss of tray (and update checks) with at most one warning line, daemon otherwise “healthy”.
  - **What happens:** Tray spawn failure logs once and yields `thread: None` (`crates/desktop/src/windows/tray.rs:108`-`114::start`); update-thread spawn result is discarded (`let _ =`, `crates/desktop/src/windows/tray.rs:99::start`); `CreateWindowExW` failure reclaims state and returns with no log (`crates/desktop/src/windows/tray.rs:162`-`166::run_loop`); `RegisterClassExW` results are ignored in both windows (`crates/desktop/src/windows/tray.rs:138::run_loop`, `crates/desktop/src/windows/pairing_window.rs:90::show_or_focus`).
  - **Trigger / Impact:** Resource exhaustion or window-station issues ⇒ no tray icon, no pairing QR window, no quit affordance, and no update prompt, while the engine keeps serving — indistinguishable from a working install to the user.

- **[MEDIUM] Windows doctor passes (exit 0) with the agent down, autostart missing, and privacy state unknown** (`crates/desktop/src/doctor/windows.rs:169::service`)
  - **Severity:** MEDIUM — the exit code claims “everything checks out” in states where the product cannot work.
  - **What happens:** `service()` has no `Fail` branch (`crates/desktop/src/doctor/windows.rs:164`-`175::service`); `autostart()` passes on any non-empty Run string without resolving it (`crates/desktop/src/doctor/windows.rs:179`-`180::autostart`); `evaluate_mic_privacy` passes on `(None, None)` (`crates/desktop/src/doctor/windows.rs:99`-`101::evaluate_mic_privacy`); `network_profile` passes with zero connected networks (`crates/desktop/src/doctor/windows.rs:412::network_profile`); exit is `FAILURE` only on a `Fail` (`crates/desktop/src/doctor/windows.rs:81`-`85::run`).
  - **Trigger / Impact:** Fresh broken installs (daemon never started, stale Run entry pointing at a deleted exe, unreadable privacy keys) print `[WARN]`s but exit 0 — scripts and users trusting the exit code are told the setup is fine.

- **[MEDIUM] Linux doctor false passes: audio “ready” without the microphone, discovery “publishing” from Avahi/port occupancy alone** (`crates/desktop/src/doctor/linux.rs:102::audio`)
  - **Severity:** MEDIUM — green checks for subsystems that were never actually probed end-to-end.
  - **What happens:** Mic absent + daemon down → unconditional `Pass` (`crates/desktop/src/doctor/linux.rs:101`-`105::audio`); discovery passes on `avahi-daemon` unit state alone with the detail claiming omamic publishes (`crates/desktop/src/doctor/linux.rs:209`-`214::discovery`), and on `AddrInUse` for UDP 5353 regardless of what holds the port (`crates/desktop/src/doctor/linux.rs:223`-`225::discovery`); the sources probe also ignores `pactl list sources` exit status (`crates/desktop/src/doctor/linux.rs:88`-`92::audio`).
  - **Trigger / Impact:** A daemon that cannot start, a non-mDNS process squatting 5353, or a blocked multicast path all report `[OK]`, sending the user to pair against a service that discovery will never reach.

- **[MEDIUM] Linux doctor mislabels missing `systemctl` as “not installed” and prints an Arch-only remediation everywhere** (`crates/desktop/src/doctor/linux.rs:71::audio`)
  - **Severity:** MEDIUM — wrong diagnosis and wrong fix on non-Arch, non-systemd user-manager systems.
  - **What happens:** `is-enabled` spawn failure folds into `installed = false` ⇒ `Fail "not installed"` with an install-URL fix (`crates/desktop/src/doctor/linux.rs:38`-`41::service`, `crates/desktop/src/doctor/linux.rs:57`-`61::service`); the missing-`pactl` fix is literally `sudo pacman -S --needed pipewire-pulse libpulse` on every distro (`crates/desktop/src/doctor/linux.rs:71::audio`).
  - **Trigger / Impact:** Debian/Fedora/Void-style systems are told the package manager command of another distro and that omamic is uninstalled when the probe tool itself is missing.

- **[MEDIUM] WASAPI health probe reports `Healthy` on API failure and depends on enumeration order** (`crates/desktop/src/doctor/windows.rs:322::check_omamic_vad_health`)
  - **Severity:** MEDIUM — doctor and the pairing window can both claim a working microphone driver when every ConfigMgr call failed.
  - **What happens:** Failed property/status reads produce `None` problem codes (`crates/desktop/src/doctor/windows.rs:216`-`234::devnode_hardware_ids`, `crates/desktop/src/doctor/windows.rs:256::devnode_problem_code`), which the match treats identically to a genuine zero code ⇒ immediate `return Healthy` (`crates/desktop/src/doctor/windows.rs:315`-`323::check_omamic_vad_health`); a later healthy node masks an earlier problem node and vice-versa, purely by enumeration order (§9.2 item 3).
  - **Trigger / Impact:** Transient ConfigMgr failures or duplicate/stale nodes ⇒ `[OK] virtual microphone` (or a pairing-window green pill via `readiness()`, `crates/desktop/src/doctor/windows.rs:38`-`48::readiness`) for a driver that will not open.

- **[MEDIUM] Logging and CLI printing panic when stderr/stdout writes fail** (`crates/desktop/src/log.rs:72::write`)
  - **Severity:** MEDIUM — a closed/full output stream converts routine diagnostics into thread-killing panics.
  - **What happens:** Every log line goes through `eprintln!` (`crates/desktop/src/log.rs:71`-`80::write`), and CLI/help/version/doctor output through `println!` (`crates/desktop/src/main.rs:47::run`, `crates/desktop/src/main.rs:53::run`, `crates/desktop/src/doctor/common.rs:119::Check::print`); std’s `eprintln!`/`println!` panic on write error (e.g. EPIPE, full redirected log file — the exact sink `omamicw` installs, `crates/desktop/src/bin/omamicw.rs:8::main`).
  - **Trigger / Impact:** Disk-full log file or `omamic devices | head` ⇒ panic on an engine/audio-adjacent thread (via `warning!` call sites) or in the CLI, instead of a dropped line / exit code 1.

- **[MEDIUM] Update check stamps the 24 h window before fetching, so one failed fetch suppresses checks for a day** (`crates/desktop/src/update_check.rs:105::check_once_if_due`)
  - **Severity:** MEDIUM — the most likely failure moment (network not yet up at autostart) is exactly the one that poisons the schedule.
  - **What happens:** `record_check` runs before `fetch_latest_release_winhttp()?` (`crates/desktop/src/update_check.rs:105`-`106::check_once_if_due`); any fetch/parse failure still leaves a fresh stamp (`crates/desktop/src/update_check.rs:84`-`86::record_check`), and `should_check_now` then suppresses the next start’s check for `CHECK_INTERVAL` (§11).
  - **Trigger / Impact:** Boot-time offline/transient DNS failure ⇒ no update offer until the next day’s start, even though the user is online minutes later; combined with the swallowed stamp-write error (`let _ =`, `crates/desktop/src/update_check.rs:85::record_check`) a read-only state dir instead re-checks on every start.

- **[MEDIUM] Update checking does not exist on Linux despite the settings contract** (`crates/desktop/src/update_check.rs:94::check_once_if_due`)
  - **Severity:** MEDIUM — documented cross-platform setting silently inert on one of the two supported desktops; also a comment-vs-code contradiction.
  - **What happens:** `check_once_if_due`/`fetch_latest_release_winhttp` are `#[cfg(windows)]` (`crates/desktop/src/update_check.rs:94`-`95::check_once_if_due`); the only caller is the Windows tray thread (`crates/desktop/src/windows/tray.rs:102::start`); `check_updates` defaults `true` everywhere and its comment says “Poll GitHub Releases at most once per 24 hours in release builds” with no platform qualifier (`crates/desktop/src/settings.rs:26`-`28::Settings`); `UiState.update_version` consequently can only be set on Windows (§10).
  - **Trigger / Impact:** Linux users never see update offers; anyone auditing the setting’s comment is misled about shipped behaviour. (Contradiction logged as MEDIUM per parity-break rule.)

- **[MEDIUM] Empty/relative state-directory environment variables silently relocate all state into the working directory** (`crates/desktop/src/platform.rs:11::directory`)
  - **Severity:** MEDIUM — identity, settings, and locks can land in an unexpected, possibly world-writable or shared directory.
  - **What happens:** `var_os("XDG_STATE_HOME")` returning `Some("")` maps to `PathBuf::from("")`, and `.join("omamic")` yields the relative path `omamic` (§3); the same holds for `HOME=""` ⇒ `.local/state/omamic` relative. No emptiness/absolute check exists in `directory()` (`crates/desktop/src/platform.rs:7`-`16::directory`). Windows has the analogous shape via `LOCALAPPDATA` (`crates/desktop/src/platform.rs:8`-`9::directory`).
  - **Trigger / Impact:** A service unit or launcher exporting an empty variable (a common templating accident) makes the daemon read/write `./omamic` under whatever CWD the launcher has — split-brain state vs. the real profile, “settings keep resetting” symptoms, and identity files in a directory the user did not intend.

- **[LOW] `atomic` writes leave orphan temp files forever after a kill mid-write; no sweep exists** (`crates/desktop/src/platform.rs:130::write_atomic`)
  - **Severity:** LOW — bounded litter in a private directory, but unbounded over years of crashes.
  - **What happens:** Temp cleanup runs only on the handled-error path (`crates/desktop/src/platform.rs:136`-`138::write_atomic`); a process kill between `create_new` and `replace` leaves `settings.<hex>.new`/`identity.<hex>.new` permanently; no code in the assigned files enumerates or removes `*.new` leftovers.
  - **Trigger / Impact:**Repeated power-loss/kill during saves accumulate orphan files in the state directory (mode `0o600` on Unix, `crates/desktop/src/platform.rs:93`-`97::private_options`, so a confidentiality non-issue; a hygiene/disk issue only).

- **[LOW] `--first-run` is accepted, undocumented, unlimited, and discarded** (`crates/desktop/src/cli.rs:60::parse`)
  - **Severity:** LOW — a dead compatibility surface that misleads anyone reading the parser or help.
  - **What happens:** The arm has no guard and no field destination (`crates/desktop/src/cli.rs:60::parse`, `crates/desktop/src/cli.rs:21`-`25::Command`); duplicates are accepted; `HELP` never mentions it (`crates/desktop/src/cli.rs:3`-`12::HELP`).
  - **Trigger / Impact:** Packaging that passes `--first-run` (the only plausible sender) gets no first-run behaviour from the daemon; typos of real flags that happen to equal it are silently swallowed instead of erroring.

- **[LOW] Parse errors print no usage — one log line and exit 1** (`crates/desktop/src/main.rs:25::main`)
  - **Severity:** LOW — correct exit code, unusable diagnostics.
  - **What happens:** `parse` errors are static strings (`crates/desktop/src/cli.rs:53::parse`, `crates/desktop/src/cli.rs:63::parse`) returned via `?` (`crates/desktop/src/main.rs:45::run`); `main` logs only the error text (`crates/desktop/src/main.rs:24`-`26::main`); `HELP` is printed solely for the exact `--help`/`-h` invocation (`crates/desktop/src/cli.rs:30::parse`, `crates/desktop/src/main.rs:46`-`48::run`).
  - **Trigger / Impact:** `omamic doctor extra`, `omamic --mirror`, or any typo yields “unknown or conflicting…” with no hint unless the user separately runs `--help`.

- **[LOW] Doctor models check conflates unreadable with corrupt, and can panic on a bad bundled manifest** (`crates/desktop/src/doctor/common.rs:71::Check::models`)
  - **Severity:** LOW — wrong remediation category; panic path is build-artifact-only.
  - **What happens:** `std::fs::read(...).map(...).unwrap_or(false)` folds IO errors into “corrupt” (`crates/desktop/src/doctor/common.rs:76`-`83::Check::models`); the embedded manifest parse uses `.expect(...)` (`crates/desktop/src/doctor/common.rs:69`-`71::Check::models`), so a malformed `packaging/models.json` aborts `doctor` with a panic (exit 101) instead of a check verdict.
  - **Trigger / Impact:** Permission-denied model files get the “failed its checksum” Fail + reinstall fix (`crates/desktop/src/doctor/common.rs:88`-`96::Check::models`) instead of a permissions diagnosis.

- **[LOW] Windows doctor firewall fix hardcodes install path and the probe hardcodes the port in the rule name** (`crates/desktop/src/doctor/windows.rs:387::firewall`)
  - **Severity:** LOW — remediation silently targets the wrong binary on per-user/custom installs; probe rots if `PORT` ever changes.
  - **What happens:** The queried rule name is the literal `omamic (UDP 47165)` (`crates/desktop/src/doctor/windows.rs:387::firewall`) while the remediation formats `{PORT}` (`crates/desktop/src/doctor/windows.rs:397`-`399::firewall`) and pins `program="C:\Program Files\omamic\omamic.exe"` (`crates/desktop/src/doctor/windows.rs:398::firewall`); the virtual-mic fix likewise hardcodes `C:\Program Files\omamic\driver\omamic-vad.inf` (`crates/desktop/src/doctor/windows.rs:342::virtual_mic`).
  - **Trigger / Impact:** Users who installed outside `C:\Program Files\omamic` run the printed fix and create a rule bound to a nonexistent program — phone still blocked, doctor still warns, now with a misleading “fix applied” state.

- **[LOW] `firewalld` probe is zone-blind and the `nft` probe matches anywhere in the ruleset text** (`crates/desktop/src/doctor/linux.rs:162::firewalld`)
  - **Severity:** LOW — false pass/fail on multi-zone or multi-table setups.
  - **What happens:** `--query-port` is invoked with no `--zone`, i.e. the default zone only (`crates/desktop/src/doctor/linux.rs:162::firewalld`); `nft` passes if the substring `udp dport {PORT}` occurs anywhere in `nft list ruleset` output — any table/chain/direction (`crates/desktop/src/doctor/linux.rs:183`-`187::nft`).
  - **Trigger / Impact:** A phone on a non-default firewalld zone, or an accept rule in the wrong chain, is reported as allowed/blocked opposite to reality. [UNVERIFIED / AMBIGUOUS] which zones real installs use; the code-side facts above are exact.

- **[LOW] Pairing window silently hides QR failures and churns GDI objects at paint rate** (`crates/desktop/src/windows/pairing_window.rs:563::paint_window`)
  - **Severity:** LOW — user-visible dead-end with no diagnostic; perf cost compounds the HIGH above.
  - **What happens:** QR drawing is skipped entirely when `QrCode::new` fails, with no log or fallback text in the QR region (`crates/desktop/src/windows/pairing_window.rs:562`-`601::paint_window`); four fonts are created/deleted every paint (`crates/desktop/src/windows/pairing_window.rs:410`-`413::paint_window`, `crates/desktop/src/windows/pairing_window.rs:638`-`645::paint_window`) at up-to-20 Hz (§13.2); the 50 ms timer runs even while minimized/hidden (`crates/desktop/src/windows/pairing_window.rs:217::wnd_proc`).
  - **Trigger / Impact:** Over-long pairing URIs (long hostnames/IPs) show an empty card with a live-looking endpoint line; GDI churn adds avoidable CPU on the tray thread for the window’s whole lifetime.

- **[LOW] “Set as default mic” leaks COM initialization and PWSTRs, and applies roles non-atomically** (`crates/desktop/src/windows/pairing_window.rs:710::set_default_omamic_mic`)
  - **Severity:** LOW — small per-click leaks; partial success misreported as total failure.
  - **What happens:** `CoInitializeEx` result discarded, no `CoUninitialize` in the function (`crates/desktop/src/windows/pairing_window.rs:710::set_default_omamic_mic`); each enumerated device’s `PropVariantToStringAlloc` string is never freed (`crates/desktop/src/windows/pairing_window.rs:742`-`748::set_default_omamic_mic`); the three `set_default_endpoint` calls are independent and their conjunction is returned with no rollback (`crates/desktop/src/windows/pairing_window.rs:767`-`786::set_default_omamic_mic`).
  - **Trigger / Impact:** Repeated clicks leak apartment references and task-memory strings on the tray thread; a 2-of-3-roles success both changes the user’s defaults and reports failure (opening Sound settings, `crates/desktop/src/windows/pairing_window.rs:246`-`250::wnd_proc`).

- **[LOW] `UiState` toggle and connect code contain lost-update / check-then-act races** (`crates/desktop/src/ui_state.rs:108::UiState::toggle_muted`)
  - **Severity:** LOW — bounded to UI-state glitches under concurrent writers.
  - **What happens:** `toggle_muted` does separate load/store on an `AtomicBool` (`crates/desktop/src/ui_state.rs:107`-`110::UiState::toggle_muted`) — only writer today is the tray thread (`crates/desktop/src/windows/tray.rs:401`-`403::wnd_proc`), so loss needs a second writer; `set_connected` stores under one lock acquisition then re-locks to test `is_none()` (`crates/desktop/src/ui_state.rs:79`-`84::UiState::set_connected`) — an interleaved second `set_connected(Some(..))` can have its RTT/level reset by the first call’s second half.
  - **Trigger / Impact:** Simultaneous phone disconnect+connect cycles can flash wrong RTT/mic-level state until the next update; a future second mute writer would lose toggles outright.

- **[LOW] Power-event and pairing-refresh posts discard send failures, losing events silently** (`crates/desktop/src/ui_state.rs:70::UiState::send_power_event`)
  - **Severity:** LOW — lost wake/suspend edges recover on the next event; no crash.
  - **What happens:** `let _ = self.power_tx.send(event)` discards the unbounded-channel error (`crates/desktop/src/ui_state.rs:70::UiState::send_power_event`) — reachable once the single receiver has been taken and dropped (`crates/desktop/src/ui_state.rs:61`-`63::UiState::take_power_rx`); `notify_if_open` equally discards `PostMessageW` failure against a possibly-just-destroyed HWND (`crates/desktop/src/windows/pairing_window.rs:46`-`52::notify_if_open`, race between the `ACTIVE_HWND` load and the post).
  - **Trigger / Impact:** A suspend/resume or pairing-state refresh emitted in the teardown window vanishes without a log line; the UI self-heals on the next notify/timer tick.

- **[LOW] Welcome marker write depends on the caller having created the state directory; notify has no timeout** (`crates/desktop/src/notification.rs:36::welcome`)
  - **Severity:** LOW — works today only via an ordering coincidence with `claim`.
  - **What happens:** The marker is written with bare `std::fs::write` and no `create_directory` in this module (`crates/desktop/src/notification.rs:34`-`38::welcome`); directory existence relies on `server::claim`’s earlier `create_dir_all` (`crates/desktop/src/server.rs:145::claim`). `notify()` awaits the D-Bus call with no timeout wrapper (`crates/desktop/src/notification.rs:46`-`79::notify`), and the task itself is detached (`crates/desktop/src/server.rs:234::listen`).
  - **Trigger / Impact:** Any future caller without the claim-first ordering re-notifies every start; a hung session bus leaves a detached task pending until process exit (marker unwritten, retry next start — the documented design, `crates/desktop/src/notification.rs:7`-`9::welcome`).

- **[LOW] Console-close handler registration failure is ignored and the handler always claims the event** (`crates/desktop/src/audio/wasapi/mod.rs:492::run`)
  - **Severity:** LOW — shutdown still works via the tray/stop paths; console-close coverage is best-effort only.
  - **What happens:** `SetConsoleCtrlHandler(Some(shutdown), 1)` result discarded (`crates/desktop/src/audio/wasapi/mod.rs:491`-`493::run`); `shutdown` unconditionally returns `1` (TRUE/handled) for every control type (`crates/desktop/src/audio/wasapi/mod.rs:42`-`45::shutdown`).
  - **Trigger / Impact:** If registration fails, console close/logoff terminates the process without the graceful `network.finish()` path (`crates/desktop/src/audio/wasapi/mod.rs:667::run`); if it succeeds, Windows is told the event was handled even for logoff/shutdown, relying entirely on the audio loop exiting promptly.

- **[LOW] `omamicw` log rotation failure is swallowed, after which the log grows without bound** (`crates/desktop/src/bin/omamicw.rs:29::log`)
  - **Severity:** LOW — disk-fill only on systems where rotation persistently fails.
  - **What happens:** Rename-to-`.old.log` result is `let _ =`-discarded (`crates/desktop/src/bin/omamicw.rs:29::log`); the file is then opened in append mode regardless of size (`crates/desktop/src/bin/omamicw.rs:31`-`35::log`).
  - **Trigger / Impact:** A still-running previous daemon holding the log (second `omamicw` launch) makes the rename fail on Windows sharing rules; every subsequent launch appends to the oversized file, and the rotation condition stays true forever without ever succeeding.

- **[LOW] `readiness()` labels every mic Warn as “Using fallback mic”, including the no-fallback branch** (`crates/desktop/src/doctor/windows.rs:45::readiness`)
  - **Severity:** LOW — pairing-window pill states something the probe never verified.
  - **What happens:** `Verdict::Warn` maps to `"Using fallback mic"` (`crates/desktop/src/doctor/windows.rs:44`-`45::readiness`), but `virtual_mic`’s Warn branches are (a) device node exists, interface inactive — no fallback involved (§9.2 item 3, `crates/desktop/src/doctor/windows.rs:338`-`344::virtual_mic`) and (b) VB-CABLE present (`crates/desktop/src/doctor/windows.rs:361`-`367::virtual_mic`).
  - **Trigger / Impact:** Branch (a) shows an amber “fallback” pill in the pairing window (`crates/desktop/src/windows/pairing_window.rs:424`-`440::paint_window`) while no fallback exists — the user is told audio works through a path that was never detected.

- **[LOW] Update-check edge cases: future clock defers forever, build-metadata versions never parse, stamp write is a torn-write risk** (`crates/desktop/src/update_check.rs:81::should_check_now`)
  - **Severity:** LOW — each edge is rare; together they make the checker quietly inert in odd environments.
  - **What happens:** `saturating_sub` makes any future-stamped file suppress checks until wall time catches up (`crates/desktop/src/update_check.rs:81::should_check_now`); a tag like `v1.2.3+build` fails the `u64` part parse and is never offered (`crates/desktop/src/update_check.rs:34`-`41::parse_semver`); the stamp is written with bare `std::fs::write`, so a kill mid-write leaves garbage that `should_check_now` treats as “due” (safe direction) but also as an unbounded re-check loop on every start (`crates/desktop/src/update_check.rs:84`-`86::record_check`, `crates/desktop/src/update_check.rs:75`-`80::should_check_now`).
  - **Trigger / Impact:** Clock skew after VM snapshot restore, `+metadata` release tags, or repeated crashes during the stamp write each disable or spam the checker with no diagnostic.

- **[LOW] HKCU string reads that grow between sizing and reading report `None`, which the privacy check reads as “allowed”** (`crates/desktop/src/doctor/windows.rs:156::read_hkcu_string`)
  - **Severity:** LOW — narrow race, but its failure direction is a false Pass on a privacy gate.
  - **What happens:** Buffer is sized from the first `RegQueryValueExW` then re-queried once (`crates/desktop/src/doctor/windows.rs:141`-`153::read_hkcu_string`); any non-success (including `ERROR_MORE_DATA` after growth) returns `None` (`crates/desktop/src/doctor/windows.rs:154`-`158::read_hkcu_string`), and `evaluate_mic_privacy` passes on `None` (§9.2 item 4).
  - **Trigger / Impact:** A concurrent policy write flipping microphone consent to Deny between the two queries makes doctor (and only doctor — the daemon does not read this key) report “desktop apps are allowed”.

