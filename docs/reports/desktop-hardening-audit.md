# Desktop Hardening Audit (Phase 0)

**Date:** 2026-12-19  
**Commit:** `9b72289` (`dev` baseline; active branch `feat/desktop-hardening-core`)  
**Workspace Version:** `0.7.0` (`edition = "2024"`, `rust-version = "1.99"`, `license = "GPL-3.0-or-later"`)

---

## 1. Workspace Structure

`omamic` comprises 291 text files (107,816 LOC total across Rust, Kotlin, JS/CSS/HTML, Typst/Markdown, and packaging):

| Path | Files | LOC | Role |
| --- | ---: | ---: | --- |
| `crates/core` | 12 (+1 test) | 3,855 (+714) | Shared QUIC (`quinn`/`rustls`) transport, `omamic/3` media framing (`48_000 Hz`, `FRAME = 480`, `CHUNK = 120`), Opus (`opusic-c` + DRED), `Receiver` clock-skew ASRC (`rubato`), `secure_peers` tests |
| `crates/desktop` | 39 (+2 tests) | 22,504 (+1,723) | `omamic` daemon & CLI, `omamicw` Windows subsystem wrapper, `server.rs` (4,376 LOC), `coordinator.rs` (2,771 LOC), `media_pump.rs` (1,676 LOC), `audio/voice/worker.rs` (2,236 LOC, DeepFilterNet/nnnoiseless), `audio/{pipewire,pulse,wasapi,supervisor}`, `devices.rs` IPC, `doctor/{linux,windows}`, `windows/{tray,pairing_window}` |
| `crates/state` | 12 (+2 tests) | 13,718 (+5,922) | Pure deterministic state machines (`#![forbid(unsafe_code)]`), `wire.rs` (`#[serde(deny_unknown_fields)]`), `desktop.rs` (5,731 LOC), `phone.rs` (4,671 LOC), `model_sim.rs` (5,906 LOC) |
| `crates/phone` | 13 | 6,171 | Android/UniFFI Rust engine (`engine.rs` 3,119 LOC, `oboe_actor.rs` 1,062 LOC) |
| `crates/uniffi-bindgen` | 2 | 16 | UniFFI binding generator |
| `packaging/` | 11 | 342 | `fetch-model.sh`, `install.sh`, `licenses.sh`, `release-notes.sh`, `site.sh`, `models.json`, `aur/PKGBUILD`, `linux/{CMakeLists.txt,omamic.service.in}`, `windows/omamic.iss` |
| `.forgejo/workflows/` | 2 | 176 | `ci.yml` (Rust fmt/clippy/test/deny/licenses + Android ktfmt/unit/lint on `runs-on: beast`) and `release.yml` (tag verification, Linux dist CPack `.tar.gz`/`.deb`/`.rpm`, signed FOSS APK, Forgejo/GitHub mirror) |
| `.github/` | 4 | 74 | `pull_request_template.md`, `ISSUE_TEMPLATE/{config.yml,bug_report.yml,feature_request.yml}` |

---

## 2. Existing Platform Implementations

### Linux (`PipeWire`, `PulseAudio`, `logind`, `systemd`)
- **PipeWire (`crates/desktop/src/audio/pipewire/`)**: Creates `omamic.microphone` (`Audio/Source`) and `omamic.capture` loopback stream; `capture.rs` tracks sinks and `default.audio.sink` via `pw::metadata::Metadata` (`metadata.name == "default"`).
- **PulseAudio (`crates/desktop/src/audio/pulse/`)**: Fallback backend via `libpulse-binding`.
- **Power / logind (`crates/desktop/src/server.rs`)**: Subscribes to `PrepareForSleep(false)` via `zbus` to rebind QUIC and restart mDNS on wake, but gates `self.commands.notify_power_resume()` behind `#[cfg(windows)]`.
- **Systemd (`packaging/linux/omamic.service.in`)**: User unit with `Type=simple`, `After=pipewire.service pulseaudio.service`, `Restart=on-failure`, `NoNewPrivileges=yes`. No `sd_notify` / `NOTIFY_SOCKET` integration exists.
- **Doctor (`crates/desktop/src/doctor/linux.rs`)**: Hardcodes `pactl info` as the sound-server check, failing on pure PipeWire hosts without `pipewire-pulse`.

### Windows (`WASAPI`, `VB-CABLE`, `Win32 Tray`, `Inno`)
- **WASAPI (`crates/desktop/src/audio/wasapi/`)**: `Render` (`CABLE Input` virtual mic sink) and `Capture` (`EventsShared` loopback RX) in `mod.rs` (1,097 LOC) and `capture.rs`. `DeviceEventCallbacks` handles default-device notifications for `Role::Console` only. `platform.rs` calls MMCSS `AvSetMmThreadCharacteristicsW` without `AvRevertMmThreadCharacteristics`.
- **Default Mic Switching (`crates/desktop/src/windows/pairing_window.rs`)**: Invokes undocumented `IPolicyConfig` during pairing to set `CABLE Output` as default for `eConsole`, `eMultimedia`, and `eCommunications` without snapshotting or restoring prior defaults.
- **Win32 Tray & Pairing Window (`crates/desktop/src/windows/{tray.rs,pairing_window.rs}`)**: Uses generic `IDI_APPLICATION` icon, fixed `480x360` GDI layout without DPI awareness, and launches doctor via `cmd.exe /c ""omamic.exe" doctor & pause"`.
- **Installer (`packaging/windows/omamic.iss`)**: Inno Setup script bundling `omamic.exe`, `omamicw.exe`, DeepFilterNet3 model, firewall rule (UDP `47165`), HKCU `Run` entry, and `taskkill.exe /IM omamic.exe /F` in `PrepareToInstall`. No WiX v5 MSI or Burn VB-CABLE bundle exists.

---

## 3. Baseline Verification Counts

All baseline checks passed on `dev` (`9b72289`) prior to branching:

| Check | Command | Result |
| --- | --- | --- |
| Formatting | `cargo fmt --all -- --check` | **Pass** (exit 0) |
| Lints | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` | **Pass** (0 warnings) |
| Advisories & Licenses | `cargo deny check` | **Pass** (`advisories ok, bans ok, licenses ok, sources ok`; 2 `advisory-not-detected` warnings for unused ignores `RUSTSEC-2026-0374` and `RUSTSEC-2026-0441` in `deny.toml`) |
| Workspace Tests | `cargo test --workspace --all-features --locked` | **405 passed, 0 failed, 14 ignored** |

Test breakdown (`405 passed, 0 failed, 14 ignored`):
- `omamic` unit (`src/main.rs`): 163 passed, 0 failed, 2 ignored (`compare_deepfilter_attenuation_on_speech`, `speech_quality_matrix`)
- `omamicw` unit (`src/bin/omamicw.rs`): 0 passed, 0 failed, 0 ignored
- `omamic` `tests/devices.rs`: 2 passed, 0 failed, 0 ignored
- `omamic` `tests/routes.rs`: 0 passed, 0 failed, 12 ignored (E2E route tests)
- `omamic_core` unit: 49 passed, 0 failed, 0 ignored
- `omamic_core` `tests/secure_peers.rs`: 15 passed, 0 failed, 0 ignored
- `omamic_phone` unit: 35 passed, 0 failed, 0 ignored
- `omamic_state` unit: 80 passed, 0 failed, 0 ignored
- `omamic_state` `tests/model_sim.rs`: 61 passed, 0 failed, 0 ignored
- `uniffi_bindgen` unit + doc-tests: 0 passed, 0 failed, 0 ignored

---

## 4. Host Toolchain & Execution Boundary

### Installed on Host (`beast`, Arch Linux)
- **Rust:** `rustc 1.99.0 (b940084d7 2026-09-28)`, `cargo 1.99.0 (5f94df478 2026-08-27)`
- **Installed Rust targets:** `x86_64-unknown-linux-gnu`, `x86_64-pc-windows-gnu`, `aarch64-linux-android`, `x86_64-linux-android`
- **Audio & System:** `pipewire` / `libpipewire 1.6.12`, `wireplumber 0.5.19` (`wpctl`, `pw-cli`), `systemd 262 (262.2-1-arch)` (`pipewire.service`, `pipewire-pulse.service`, `wireplumber.service`, and `omamic.service` v0.7.0 active)
- **Policy & Mise tools:** `cargo-deny 0.22.3`, `shellcheck 0.12.0` (`mise x shellcheck@0.12.0 -- shellcheck`), `cargo-nextest 0.9.152` (`mise x cargo-nextest@0.9.152 -- cargo nextest`), `cargo-machete 0.10.1` (`mise x cargo:cargo-machete@0.10.1 -- cargo-machete`)

### Absent on Host & Execution Split
- **Absent tools:** `x86_64-w64-mingw32-gcc`, `cargo-xwin`, `wix`, `pwsh`, `shfmt` (plus `dotnet` runtime unavailable for shim)
- **Android device:** `adb` 1.0.41 is installed, but physical `A059P` (`adb-00170153J004012-Kc5YYG._adb-tls-connect._tcp`) is currently **offline**
- **Native Linux vs. CI (`windows-latest`) split:**
  - **Runs natively on Linux:** Full Rust workspace build/fmt/clippy/deny/tests (including pure-Rust Windows logic extracted into unit-testable modules), PipeWire/PulseAudio/loopback/simulation soaks, `shellcheck`, and `systemd`/IPC tests.
  - **Requires GitHub Actions `windows-latest`:** Native MSVC/MinGW Windows binary compilation (`omamic.exe`, `omamicw.exe`), WiX v5 MSI + Burn bundle build, and PowerShell `PSScriptAnalyzer` checks.

---

## 5. Bug & Gap Inventory Mapped to Phases 1–7

### Phase 1 — Desktop Core, Clock Skew, Networking & IPC (`feat/desktop-hardening-core`)
| ID | Sev | Location | Summary |
| --- | --- | --- | --- |
| `P0-1` | P0 | `crates/desktop/src/audio/supervisor.rs:213-220`, `server.rs:1660-1690` | Audio backend restart tears down QUIC server, coordinator, mDNS, and IPC. Invert ownership so `AudioSupervisor` hot-swaps `AudioBackend` under persistent `server::start` and reattaches `SessionAudioRig`. |
| `P1-1` | P1 | `crates/desktop/src/media_pump.rs:814-820`, `crates/core/src/media/receiver.rs:378-388` | Desktop TX capture lacks `ClockSkewController`, purging ring and dropping frames after 40 ms. Extract `ClockSkewController` to `crates/core/src/media/clock_skew.rs` and drive TX capture through it. |
| `P1-5` | P1 | `crates/desktop/src/server.rs:40-49`, `discovery.rs:11-20` | Naive `1.1.1.1:80` LAN IPv4 probe & unfiltered `.enable_addr_auto()` mDNS. Add `NetworkInterfaceRanker` to score/filter non-virtual LAN interfaces; evaluate USB/ADB transport separately. |
| `P1-6` | P1 | `crates/desktop/src/audio/supervisor.rs:109-119` | `SingleOwnerRouteState` is gated `#[cfg(any(windows, test))]`. Generalize into cross-platform `AudioSupervisor` state machine. |
| `P2-1` | P2 | `crates/desktop/src/devices.rs:13-26`, `cli.rs:14-25` | Single-request 4096-byte IPC & missing CLI commands. Extend into versioned control/subscription IPC (`status --watch` NDJSON, `pair`, `stop`, `reload`, `daemon`/`tray`/`internal`, live `doctor`). |
| `P2-2` | P2 | `crates/desktop/src/identity.rs:55-67` | `agent.lock` omits `pid=<pid>\nexe=<exe>\n` after `try_lock()` and Windows lacks `CreateMutexW`. |

### Phase 2 — Linux Audio, Power Resume & Systemd
| ID | Sev | Location | Summary |
| --- | --- | --- | --- |
| `P0-2` | P0 | `crates/desktop/src/audio/pipewire/capture.rs:141-154,185-193` | `State::remove()` leaks stale `metadata` handle across WirePlumber restarts, breaking `default.audio.sink` tracking. Track global `id` and clear/rebind on removal. |
| `P0-3` | P0 | `crates/desktop/src/audio/pipewire/mod.rs:266,371,526-533` | `omamic.microphone` `Unconnected` tears down backend/mainloop, and `mic_available` is hardcoded `true` (`on_streaming` is a no-op). Wire `on_streaming` truthfully and recover without killing QUIC. |
| `P1-7` | P1 | `crates/desktop/src/server.rs:1635-1640` | `on_power_resume()` gates `notify_power_resume()` behind `#[cfg(windows)]`. Implement for PipeWire/Pulse `CommandSender` and remove guard. |
| `P1-8` | P1 | `crates/desktop/src/doctor/linux.rs:75-81` | Hardcodes `pactl info`, failing on pure PipeWire hosts. Probe `wpctl`/`pw-cli` or live daemon IPC first, falling back to `pactl`. |
| `P2-3` | P2 | `crates/desktop/src/audio/pipewire/mod.rs:474-487`, `capture.rs:98-102` | `omamic.microphone` lacks `priority.session`; `State::followed()` lacks `!ours(name)`; add explicit capture re-targeting fallback if WirePlumber does not move stream. |
| `P2-4` | P2 | `packaging/linux/omamic.service.in:1-15` | Missing `sd_notify` (`NOTIFY_SOCKET` `READY=1`/`STOPPING=1`/watchdog) and `Type=notify`; add `wireplumber.service` and `pipewire-pulse.service` ordering. |

### Phase 3 — Windows Audio (WASAPI) & Endpoint Safety
| ID | Sev | Location | Summary |
| --- | --- | --- | --- |
| `P0-4` | P0 | `crates/desktop/src/audio/wasapi/capture.rs:68-76`, `mod.rs:1003` | Silent-loopback stall in WASAPI `EventsShared` RX capture when mirrored render endpoint is idle. Add companion silent render keepalive stream. |
| `P1-2` | P1 | `crates/desktop/src/audio/wasapi/mod.rs:276-284`, `capture.rs:68-76` | TX/RX streams omit `AUDCLNT_STREAMFLAGS_RATEADJUST` / `IAudioClockAdjustment`. Enable where supported and pair with `ClockSkewController`. |
| `P1-3` | P1 | `crates/desktop/src/audio/wasapi/mod.rs:392-396,960-989`, `platform.rs:66-73` | Hot-plug misses `Role::Multimedia`, fails to recover named capture on replug, doesn't classify `AUDCLNT_E_DEVICE_INVALIDATED`, and leaks MMCSS handle (`AvRevertMmThreadCharacteristics` never called). |
| `P1-4` | P1 | `crates/desktop/src/windows/pairing_window.rs:329,742-747` | `IPolicyConfig` mutates default Windows capture device without atomic snapshot or restore on disconnect/quit/crash/uninstall. |

### Phase 4 — Windows Doctor, Tray & UI Polish
| ID | Sev | Location | Summary |
| --- | --- | --- | --- |
| `P2-5` | P2 | `crates/desktop/src/doctor/windows.rs:207-243` | Misses `UserDuckingPreference`, `HKLM` mic privacy overrides, `CABLE Output`/`CABLE Input` endpoint state/format/default checks, and `netsh` attribute / UDP `5353` mDNS checks. |
| `P2-6` | P2 | `crates/desktop/src/windows/tray.rs:222-225,332-336`, `pairing_window.rs:26-28` | Tray uses generic `IDI_APPLICATION` icon, spawns `cmd.exe & pause` for doctor, lacks `HKCU\...\Run\omamic` autostart toggle, and `pairing_window.rs` lacks `SetProcessDpiAwarenessContext` / DPI scaling. |

### Phase 5 — Windows Packaging, WiX v5 MSI & CI
| ID | Sev | Location | Summary |
| --- | --- | --- | --- |
| `P2-7` | P2 | `packaging/windows/omamic.iss:67-75` | Inno Setup uses `taskkill /F` and does not chain VB-CABLE. Add WiX v5 MSI + Burn VB-CABLE bundle (`MajorUpgrade`, `WixFirewallExtension`, `util:CloseApplication` via mutex/IPC, `AppUserModelId` shortcut) and `windows-latest` CI workflow. |

### Phase 6 — Linux Packaging & Omarchy Integration
| ID | Sev | Location | Summary |
| --- | --- | --- | --- |
| `P3-1` | P3 | `packaging/aur/PKGBUILD:19-20` | Stale no-op `sed`, missing `.SRCINFO`/source package/`aarch64`; add Omarchy bar/Quickshell/UFW integration atop Phase 1 `status --watch` IPC. |

### Phase 7 — Workspace Hygiene, Verification & Soaks
| ID | Sev | Location | Summary |
| --- | --- | --- | --- |
| `P3-2` | P3 | `packaging/check-version.sh:12`, `deny.toml:8-10`, `tests/routes.rs` | Reconcile `dev` WIP (`pre-goal-mode-dev-wip` stash), prune unused `deny.toml` ignores (`RUSTSEC-2026-0374`, `RUSTSEC-2026-0441`), verify `fetch-depth: 0`, and run local PipeWire/loopback/simulation soaks + live 10-min A059P duplex soak. |

---

## 6. High-Risk Cross-File Invariants

1. **Frozen `omamic/3` Wire & Framing**: Preserve `ALPN b"omamic/3"`, UDP `47165`, `48_000 Hz` / `FRAME = 480` / `CHUNK = 120`, 20-byte media headers, `FLAG_REDUNDANT`, `#[serde(deny_unknown_fields)]` control JSON, and `Receiver` thresholds (`0.991..=1.01`, `±0.000125/CHUNK`).
2. **`SessionAudioRig` Ownership**: Decoupling `AudioSupervisor` from `server::start` must preserve `AudioHardware::rig` and `ActiveGate` monotonic generations (`mic_gen`/`playback_gen`/`route_gen`) across restarts and power resume.
3. **Loopback Feedback Exclusion**: Never capture `omamic.*` (PipeWire/Pulse) or `CABLE Input` (`VBAudioVACMME` on WASAPI), including in `State::followed()` and rapid `default.audio.sink` / `Role::Console | Role::Multimedia` switches.
4. **WASAPI Silent Keepalive vs. Suspend**: Keepalive must prevent idle `EventsShared` stalls without blocking `PBT_APMSUSPEND` or violating `CABLE Input` exclusion.
5. **Single-Instance & IPC Authority**: Preserve `0o700` + `peer_cred().uid() == getuid()` (Linux), SID-scoped SDDL + `GetSecurityInfo` (Windows), `agent.lock` + `CreateMutexW`, and `crates/state`'s `#![forbid(unsafe_code)]`.
6. **Atomic Snapshot/Restore**: Persist pre-omamic Windows default endpoint state atomically (`platform::write_atomic`) so crash/kill recovers prior defaults on next startup or uninstall.
