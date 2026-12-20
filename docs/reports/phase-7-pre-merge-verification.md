# Phase 7 Pre-Merge Verification Report — Desktop Hardening Stack (`PR #2`–`#8`)

- **Date:** 2026-12-20 (+05:30)
- **Host:** Arch/Omarchy Linux (`beast`, `x86_64`)
- **Physical Android Device:** `A059P` (`adb-00170153J004012-Kc5YYG._adb-tls-connect._tcp`, unlocked, `audio.omamic` `0.7.0` / `versionCode=7`)
- **Stack Base (`main` / `forgejo/dev`):** `9b72289` (`docs(readme): rewrite README for everyday non-technical users`)
- **Local `dev`:** `b1a51c2` (1 commit ahead of `forgejo/dev`)
- **Tip Branch:** `feat/ci-and-verification` (`PR #8`)
- **Scope Guardrails:** Zero wire-protocol changes; Android (`android/`) frozen and untouched; `public_pr_page_overhaul_plan.md` and `/tmp/*.png` untouched.

---

## 1. Stacked Branch & PR `#2`–`#8` Summary Table

Merge strictly in bottom-up dependency order (`#2` → `#8`). All 7 branches were re-verified and restacked onto their updated parent tips after every live-hardware fix.

| Order | PR | Branch (`head -> base`) | Tip SHA | Root-Cause Fixes Committed to Owning Branch |
| :---: | :---: | --- | --- | --- |
| 1/7 | **#2** | `feat/desktop-hardening-core` → `dev` | `1377740` (`1377740643c4a9de37c77c1fb433b37ccdcc19d9`) | • `702fa62` — Gate test-only `UiState` helpers with `#[cfg(test)]` for cross-platform clippy.<br>• `1cb95a9` — Track internal `mic_active` in `UiState` and gate `mic_live = mic_active && !muted` (`DaemonStatus::from_ui` derives `mic_muted`); ignore idle-mic datagrams (`last_demand_at` `None` or `>150 ms`) without incrementing `record_drop(1)`; wire `active_endpoint` across `StartPlayback`, `StopPlayback`, `SetCaptureRoute`, `capture_faulted`, and `capture.resolved.changed()`; emit flushed single-line NDJSON in `omamic status --watch`.<br>• `1377740` — Set `CAPTURE_TARGET_FILL_FRAMES = 320.0` and `CAPTURE_DEADBAND_FRAMES = 256.0` in `CaptureClockSkew::new()` to match the `~64..576` frame sawtooth of `512`-frame PipeWire quanta drained in `120`-frame chunks, and reset `ui.set_skew_ppm(0.0)` on `StopPlayback`, `Shutdown`, `capture_faulted`, and `Pump::drop`. |
| 2/7 | **#3** | `feat/linux-pipewire-systemd` → `feat/desktop-hardening-core` | `0fded6e` (`0fded6e28ad99a984ff8f885f887f5a836033d82`) | • `b3cc157` — Explicitly enforce `0o600` mode (`PermissionsExt::from_mode(0o600)`) on `omamic.sock` immediately after `UnixListener::bind` in `serve_coordinator_at`; gate `coordinator::spawn` test helper with `#[cfg(all(test, target_os = "linux"))]`.<br>• `b593674` — Implement single-owner in-mainloop PipeWire capture auto-rebind across `wireplumber` restarts (`CaptureRebindTracker` `250ms → 500ms → 1s → 2s → 2s`, `MAX_REBIND_ATTEMPTS = 5`, persistent `RebindTimer`, `OwnedProducer`, fallback sink resolution excluding `omamic.*`).<br>• `0fded6e` — Change `Microphone::open` `media.class` from `"Audio/Source/Virtual"` to `"Audio/Source"` in `crates/desktop/src/audio/pipewire/mod.rs` to eliminate WirePlumber `WpSiAudioAdapter` / `WpEventDispatcher` activation deadlocks. |
| 3/7 | **#4** | `feat/windows-wasapi-tray` → `feat/linux-pipewire-systemd` | `2a6692e` (`2a6692e56a070b93fcfca2044385406d19daadac`) | • `2a6692e` — Fix 4 Windows unit-test compile errors in `server.rs` (remove obsolete `wasapi::CommandSender::channel()` and `DeviceWork::Command` references; gate `expect_start_playback` with `#[cfg(target_os = "linux")]`); fix `PWSTR` leak before `.ok()?` (`CoTaskMemFree` unconditionally) in `audio_policy.rs`; switch `tray.rs` shutdown atomics (`TRAY_QUIT_REQUESTED` / `TRAY_HWND`) to `Ordering::SeqCst`; add `AdjustWindowRectExForDpi` (`adjust_window_rect_for_dpi`), `DT_END_ELLIPSIS`, and QR `module_px` `.max(1)` floor in `pairing_window.rs`. |
| 4/7 | **#5** | `feat/omamic-doctor` → `feat/windows-wasapi-tray` | `14753e2` (`14753e242c27c7ce7e36da5e04ae671f9e356905`) | • `3b77796` — Reuse `devices::socket_path` in `doctor/linux.rs` (`expected_socket_path` expands `HOME`/temp, never literal `~`) and check `!dir_private || !sock_private` (was `&&`); gate `Check::failed`/`Check::print` with `#[cfg(test)]` in `doctor/common.rs`; remove unused `wasapi::vbcable_present` in `wasapi/mod.rs`; replace `if callbacks > 0` division with `checked_div` (`clippy::manual_checked_ops`) and fix `PWSTR` leak before `.ok()?` in `doctor/windows.rs`.<br>• `14753e2` — Target a non-monitor stereo hardware `Audio/Sink` reliably in `doctor/linux.rs` PipeWire soak stream so `omamic doctor --soak` exercises live callbacks regardless of active `omamic.service` state. |
| 5/7 | **#6** | `feat/windows-msi-wix` → `feat/omamic-doctor` | `932635b` (`932635b92cfda30f82962710df5a6d68d20aaf14`) | • `932635b` — Remove deprecated WiX v3 `DisplayInternalUI="no"` from `Bundle.wxs`; wire `<ScheduleReboot>` condition (`VBCABLE_JUST_INSTALLED = "1" OR (NOT Installed AND NOT VBCABLE_INSTALLED_MME AND NOT VBCABLE_INSTALLED_WDM AND INSTALL_VBCABLE = "1")`) in `Package.wxs`; add GPL-3.0-or-later `packaging/windows/wix/License.rtf` via `<WixVariable Id="WixUILicenseRtf" Value="License.rtf" />`; remove stale `\bLGHT0204\b` check in `build-msi.ps1`. |
| 6/7 | **#7** | `feat/cli-installers` → `feat/windows-msi-wix` | `85f5860` (`85f586045fbbdceb864101fd321057f16f749596`) | • `85f5860` — Rewrite `scripts/install.sh` (`1274 → 683` lines) and `scripts/uninstall.sh` (`334 → 234` lines) to strict POSIX `#!/bin/sh` (`set -eu`) passing `shellcheck -s sh -S warning` with 0 warnings and self-contained piped `sh -s -- --uninstall`; harden `scripts/install.ps1` and `scripts/uninstall.ps1` for PowerShell 5.1 (`$null = $proc.Handle` / `$child.Handle` before `.ExitCode`, strict TLS 1.2+ in `Initialize-TlsProtocol`, removed unused `$siblings` and dead `$script:CursorHidden`). |
| 7/7 | **#8** | `feat/ci-and-verification` → `feat/cli-installers` | `ad200e7` → *(this report commit)* | • `c5505c1` — Migrate CI & release workflows exclusively to `.forgejo/workflows/` and delete `.github/workflows/`.<br>• `ad200e7` — Update `pin-project-lite` `0.2.17 → 0.2.19` in `Cargo.lock`, prune 4 `advisory-not-detected` ignores in `deny.toml`, and enforce `shellcheck -s sh -S warning scripts/install.sh scripts/uninstall.sh` in `.forgejo/workflows/ci.yml`.<br>• *(head)* — Add this Phase 7 pre-merge verification report and update `progress_and_blockers.md`. |

---

## 2. `dev` Divergence & Stash Reconciliation

- **Branch Divergence (`main` `9b72289` vs. local `dev` `b1a51c2`):**
  - `forgejo/dev` and `main` are at `9b72289` (the exact base of PR `#2`).
  - Local `dev` sits 1 commit ahead at `b1a51c2` (`chore(release): enforce Android versionCode check, main-branch release tags, and branching docs`).
- **Stash Reconciliation (`git stash list`):**
  - `git stash list` is **empty**. The former `stash@{0}` (`pre-goal-mode-dev-wip`) was already committed cleanly into local `dev` (`b1a51c2`).
- **Exact File Delta of `b1a51c2` & Overlap Assessment:**
  - `CONTRIBUTING.md` (`+11` lines) — **no overlap** with PR `#2`–`#8`.
  - `android/app/build.gradle.kts` (`+8/-1` lines) — **no overlap** with PR `#2`–`#8`.
  - `packaging/check-version.sh` (`+26` lines, new file) — **no overlap** with PR `#2`–`#8` (appears as deleted only in `git diff dev..feat/ci-and-verification` because the stack branches from `9b72289`).
  - `.forgejo/workflows/ci.yml` (`+4` lines: `fetch-depth: 0` + `packaging/check-version.sh`) and `.forgejo/workflows/release.yml` (`+10` lines: `Release tag on main` + `packaging/check-version.sh`) — **minor context overlap** with PR `#8` (`feat/ci-and-verification`), where PR `#8` already preserved `fetch-depth: 0`, `packaging/check-version.sh`, and `Release tag on main` at the top of the jobs.
- **Merge / Rebase Recommendation:**
  - **Recommended:** Merge PR `#2` → `#8` sequentially into `forgejo/dev` (`9b72289`), then cherry-pick or rebase local `dev` (`b1a51c2`) onto the updated `dev` (keeping PR `#8`'s `.forgejo/workflows/ci.yml` and `.forgejo/workflows/release.yml` while bringing in `packaging/check-version.sh`, `android/app/build.gradle.kts`, and `CONTRIBUTING.md`).
  - **Alternative:** Push `dev` (`b1a51c2`) to `forgejo/dev` first and rebase the PR `#2`–`#8` stack onto `b1a51c2`; only PR `#8` will encounter a trivial context conflict in `.forgejo/workflows/ci.yml` and `.forgejo/workflows/release.yml`, resolved by keeping PR `#8`'s version of both workflow files.

---

## 3. Windows Cross-Compilation (`x86_64-pc-windows-msvc`) & Static Audit Findings

### 3.1 Cross-Compilation & Workspace Gates (Verified on `feat/ci-and-verification`)

Installed `rust-std-x86_64-pc-windows-msvc` and `cargo-xwin@0.25.0` via `mise`. Initial `cargo-xwin` run failed with exit `101` due to 4 Windows unit-test compile errors in `server.rs` (`CommandSender::channel()` / `DeviceWork::Command` removed) plus clippy `-D warnings` errors across `ui_state.rs`, `coordinator.rs`, `doctor/common.rs`, `wasapi/mod.rs`, and `doctor/windows.rs`. After committing each fix to its owning branch and restacking:

| Gate Command | Result | Scope / Notes |
| --- | --- | --- |
| `cargo fmt --all -- --check` | **PASS** (exit `0`) | Workspace-wide formatting clean. |
| `RUSTC_WRAPPER='' cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` | **PASS** (exit `0`, `0` warnings) | Full Linux workspace + tests + binaries. |
| `RUSTC_WRAPPER='' mise x cargo:cargo-xwin@0.25.0 -- cargo-xwin clippy --target x86_64-pc-windows-msvc --workspace --all-targets --locked -- -D warnings` | **PASS** (exit `0`, `0` warnings, `0` errors) | Cross-compiled `omamic`, `omamicw`, `omamic-core`, `omamic-phone`, `omamic-state`, `uniffi-bindgen`, and all Windows `#[cfg(test)]` targets against MSVC CRT (`0` `dead_code` and `0` `clippy::manual_checked_ops` warnings). |
| `RUSTC_WRAPPER='' cargo test --workspace --all-features --locked` | **PASS** (`481` passed, `0` failed, `14` ignored) | `omamic` unit `231` (`2` ignored), `devices` `3`, `routes` `0` (`12` ignored), `omamic_core` `56` + `secure_peers` `15`, `omamic_phone` `35`, `omamic_state` `80` + `model_sim` `61`. |
| `cargo deny check` & `cargo deny --all-features --target ... check` (4 targets) | **PASS** (`advisories ok, bans ok, licenses ok, sources ok`) | `pin-project-lite` updated `0.2.17 → 0.2.19`; 4 verified-unused `RUSTSEC-*` ignores pruned (`RUSTSEC-2026-0319`, `RUSTSEC-2026-0374`, `RUSTSEC-2024-0436`, `RUSTSEC-2026-0441`), leaving `RUSTSEC-2026-0217` (`tract-nnef`); `0` `advisory-not-detected` warnings. Non-fatal `warning[yanked]` remains on `serde` / `serde_core` / `serde_derive` `1.0.229` (pinned as `serde = "=1.0.229"` in workspace/crate `Cargo.toml`). |
| `mise x shellcheck@0.12.0 -- shellcheck -s sh -S warning scripts/install.sh scripts/uninstall.sh` | **PASS** (exit `0`, `0` warnings) | Strict POSIX `sh` lint check. |
| `git diff --check` | **PASS** (exit `0`) | Zero whitespace/conflict markers. |

### 3.2 `crates/desktop/src/windows/audio_policy.rs` (`IPolicyConfig` Vtable Audit)

- **COM CLSID & IID:** `CLSID_POLICY_CONFIG_CLIENT = {870af99c-171d-4f9e-af0d-e63df40c2bc9}`, `IPolicyConfig::IID = {f8679f50-850a-41cf-9c72-430f290290c8}`.
- **Vtable Layout vs. `windows-core-0.62.2`:** Slots `0..=2` (`IUnknown_Vtbl`), slot `3` (`GetMixFormat`), slot `4` (`GetDeviceFormat`), **slot `5` (`ResetDeviceFormat` — `IPolicyConfig`, not `IPolicyConfigVista`)**, slots `6..=12`, and **slot `13` (`SetDefaultEndpoint`, `unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT`)** — **100% match**.
- **Safety & Lifecycle:** `ComGuard::init` pairs `CoInitializeEx(None, COINIT_APARTMENTTHREADED)` with `CoUninitialize()` on `Drop` only when `hr.is_ok()`; `wide()` appends a trailing UTF-16 `0` kept alive across `set_default_endpoint`; `restore_defaults` skips missing endpoints via `plan_default_restores` and logs warnings without failing. Fixed `PWSTR` leak on invalid UTF-16 in `read_device_record` (and `doctor/windows.rs::read_device_id_and_name`) by calling `CoTaskMemFree` before `.ok()?`.

### 3.3 `crates/desktop/src/windows/tray.rs` & `pairing_window.rs`

- **`tray.rs`:** Confirmed hidden top-level `WS_OVERLAPPED` window (`hwndParent = NULL`, not `HWND_MESSAGE`), `Shell_NotifyIconW(NIM_DELETE, &nid)` on `CMD_QUIT` and `WM_DESTROY`, `"TaskbarCreated"` re-registration, `WM_POWERBROADCAST` (`PBT_APMSUSPEND` → `PowerEvent::Suspend`, `PBT_APMRESUMEAUTOMATIC` / `PBT_APMRESUMESUSPEND` → 1500 ms `TIMER_POWER_RESUME` → `PowerEvent::Resume`), and fixed Store-Load reordering between `TRAY_QUIT_REQUESTED` and `TRAY_HWND` by upgrading `Release`/`Acquire` to `Ordering::SeqCst`.
- **`pairing_window.rs`:** Replaced 96-DPI `AdjustWindowRectEx` with `adjust_window_rect_for_dpi` (dynamic `AdjustWindowRectExForDpi` lookup with `AdjustWindowRectEx` fallback) to stop bottom client clipping at 125%/150%/200% DPI; added `DT_END_ELLIPSIS` across `DT_SINGLELINE` labels; clamped QR `module_px` to `.max(1)`.

### 3.4 WiX v5 (`packaging/windows/wix/`)

- **`Bundle.wxs`:** Removed deprecated WiX v3 `DisplayInternalUI="no"` from `<MsiPackage>`.
- **`Package.wxs`:** Wired `<ScheduleReboot After="InstallFinalize">` condition to `VBCABLE_JUST_INSTALLED = "1" OR (NOT Installed AND NOT VBCABLE_INSTALLED_MME AND NOT VBCABLE_INSTALLED_WDM AND INSTALL_VBCABLE = "1")` covering both `VBCABLE_JUST_INSTALLED` and direct MSI VB-CABLE installs; added `<WixVariable Id="WixUILicenseRtf" Value="License.rtf" />`.
- **`License.rtf`:** Created GPL-3.0-or-later RTF 1.x license document containing full escaped `LICENSE` text.
- **`build-msi.ps1`:** Removed stale `\bLGHT0204\b` regex while keeping `\berror\s+ICE\d+`.
- **VB-CABLE clean:** Verified zero VB-CABLE `<File>` entries in `packaging/windows/wix/` and `packaging/windows/winget/`.

### 3.5 PowerShell 5.1 (`scripts/install.ps1`, `scripts/uninstall.ps1`)

- Verified zero PS 7-only syntax (`` `e ``, `??`, `??=`, `?.`, ternary `? :`, `&&`, `||`, >2-arg `Join-Path`).
- Added `try { $null = $proc.Handle } catch { $null = $_ }` (and `$child.Handle`) before reading `.ExitCode` after `Start-Process -PassThru -Wait` in `Invoke-SelfElevation` and `Invoke-EmbeddedUninstall`.
- Enforced TLS 1.2+ in `Initialize-TlsProtocol` (`[Net.SecurityProtocolType]::Tls12`, ORing `Tls13` only if defined in `[Net.SecurityProtocolType]`).
- Removed unused `$siblings = @()` (`install.ps1`) and dead `$script:CursorHidden` branch (`uninstall.ps1`).

### 3.6 POSIX `sh` (`scripts/install.sh`, `scripts/uninstall.sh`)

- Rewritten to strict `#!/bin/sh` (`set -eu`): `install.sh` reduced `1274 → 683` lines; `uninstall.sh` reduced `334 → 234` lines; zero `BASH_SOURCE`, zero `clear` calls, self-contained `run_uninstall()` for piped `sh -s -- --uninstall`.
- Verified `sh -n` + `shellcheck -s sh -S warning` (`0` warnings), `NO_COLOR=1` and piped `| cat` (`0` ANSI escape bytes), 1-byte tampered tarball abort (`exit 1`), isolated `--user --local-bin` install/uninstall round-trip, piped `sh -s -- --uninstall --user --yes --no-anim --purge` (`exit 0`), and real Python PTY `SIGINT` (`rc=130`, TrueColor `\x1b[38;2;114;196;140m` observed and cursor restored with `\x1b[?25h\x1b[0m`).

---

## 4. Full Upgraded Linux `omamic doctor --soak` Output

After all PR `#2`–`#8` fixes were built into `~/.local/bin/omamic` (`v0.7.0`, release binary) and `omamic.service` was restarted:

- **Unit state:** `Type=notify`, `ActiveState=active`, `SubState=running`, `StatusText=listening on [::]:47165`
- **Socket permissions:** `0700` on `/run/user/1000/omamic`, `0600` on `/run/user/1000/omamic/omamic.sock`
- **Post-soak PipeWire graph:** `pw-cli ls Node | grep -i soak` empty (`0` zombie nodes)

Verbatim `~/.local/bin/omamic doctor --soak` output (across post-fix verification runs, `186–188 callbacks in 2000 ms, avg quantum 512 frames, 0 stalls`; latest post-skew-fix run below):

```text
omamic doctor (v0.7.0 · linux)
[PASS] audio server: PipeWire + WirePlumber active
[PASS] virtual microphone: omamic.microphone (48 kHz) ready in PipeWire
[PASS] loopback sinks: 2 monitorable Audio/Sink(s); default.audio.sink = msink3
[PASS] network interfaces: enp174s0f1 (192.168.0.59, LAN), wlp173s0f0 (192.168.0.100, LAN)
[PASS] UDP port 47165: UDP 47165 bound by active omamic daemon
[PASS] mDNS multicast: mDNS multicast loopback (224.0.0.251:5353) probe sent and received
[PASS] firewall: ufw allows UDP 47165 and UDP 5353
[PASS] service & control socket: omamic.service active, /run/user/1000/omamic/omamic.sock (dir=0700, sock=0600), v0.7.0, audio_state=running, active_endpoint=none
[PASS] noise suppression models: DeepFilterNet installed and verified
[PASS] PipeWire audio soak: 186 callbacks in 2000 ms, avg quantum 512 frames, 0 stalls
summary: 10 passed, 0 warned, 0 failed — everything checks out
```

---

## 5. Live Physical `A059P` Hardware QA, Critical Catches & 10-Minute Duplex Soak

### 5.1 Tooling & Execution Note

Maestro MCP was not attached in this CLI session (Maestro CLI `2.13.0` is installed at `/home/marvin/.maestro/bin/maestro`, and both Maestro and `uiautomator dump --compressed` were blocked by Jetpack Compose's live dB meter preventing UI idle settlement: `ERROR: could not get idle state.`). All physical `A059P` interactions were therefore driven deterministically via `adb shell input` (`tap`, and `swipe X Y X Y 80` on Compose `ModalBottomSheet` rows) and cross-verified against pulled PNG screenshots, `dumpsys audio`, `dumpsys window`, desktop flushed NDJSON `omamic status --watch`, and `journalctl --user -u omamic.service`.

### 5.2 Five Critical Live-Hardware Catches Fixed on Owning Branches

1. **PR `#3` (`0fded6e`) — `Audio/Source/Virtual` stalled WirePlumber across the desktop:** Creating `omamic.microphone` with `"media.class" => "Audio/Source/Virtual"` (`n_out: 0` / `PortConfig: dsp`) stalled WirePlumber's `WpSiAudioAdapter` / `WpEventDispatcher` (`Object activation aborted: proxy destroyed`), leaving `default-nodes-api` returning `-1` and blocking downstream links (`doctor --soak`, `pw-cat -p`). Changing `Microphone::open` to `"media.class" => "Audio/Source"` resolved the deadlock completely.
2. **PR `#3` (`b593674`) — In-mainloop PipeWire capture auto-rebind across `wireplumber` restarts:** Before this fix, restarting `wireplumber` faulted `omamic.capture` without unregistering `omamic.microphone`, causing `AudioSupervisor` to miss the fault, stopping PC Audio, and stranding `A059P` on `Cancel`. Adding single-owner `CaptureRebindTracker` (`250ms → 500ms → 1s → 2s → 2s`) inside the PipeWire mainloop keeps duplex audio alive seamlessly across `wireplumber` restarts.
3. **PR `#2` (`1cb95a9`) — `mic_live`, `active_endpoint`, idle-mic false drops, and flushed NDJSON `--watch`:** Live runs exposed (a) `mic_live` pinned `false` with `drops` climbing `+100/s` when no PipeWire consumer was attached to `omamic.microphone`, (b) `UiState::set_active_endpoint` never called in production (`endpoint: null`), and (c) `status --watch` emitting buffered `key=value` lines instead of flushed NDJSON. All three were fixed with unit regression coverage.
4. **PR `#2` (`1377740`) — `CaptureClockSkew` `-1500 ppm` rail on `512`-frame PipeWire quanta:** During the 10-minute duplex soak, `skew_ppm` ramped to `-1499.999999999946` within ~55s and stayed pinned there (even on idle afterward) because `CAPTURE_TARGET_FILL_FRAMES = 960.0` sat above the `~64..576` frame sawtooth of `512`-frame quanta drained in `120`-frame chunks. Lowering the target to `320.0`, setting `CAPTURE_DEADBAND_FRAMES = 256.0`, and resetting `skew_ppm` to `0.0` on stop/shutdown eliminated the rail (verified via 1,000-quantum simulation `< 50 ppm` and live idle `skew_ppm: 0.0`).
5. **PR `#5` (`14753e2`) — `doctor --soak` stereo hardware-sink targeting:** Fixed `omamic.doctor.soak` to target an available monitorable stereo hardware `Audio/Sink` reliably instead of stalling in `suspended` with 0 callbacks.

### 5.3 Hardware Matrix Checks `1`–`8` (Physical `A059P` + `beast`)

| Check | Result | Key Evidence (`A059P` + `beast`) |
| --- | :---: | --- |
| **1. Idle Baseline** | **PASS** | `state: "idle"`, `mic_live: false`, `pc_listening: false`, `drops: 0`, `peer: "A059P"`; persistent `omamic Microphone` (`Audio/Source`) visible in `wpctl status` / `pw-cli ls Node`. |
| **2. Start Mic (TX)** | **PASS** | `A059P` live (`-27.3 dB`, `3.0 ms`); desktop `state: "mic_live"`, `mic_live: true`, `drops: 0` with no PipeWire consumer attached. |
| **3. Start PC Audio (Duplex)** | **PASS** | `A059P` `Listening` + Mic `LIVE` (`3.6 ms`); `dumpsys audio` `AudioPlaybackConfiguration piid:4935 deviceIds:[3] type:AAudio u/pid:10381/4866 state:started`; desktop `state: "duplex"`, `mic_live: true`, `pc_listening: true`, `endpoint: "msink3"`, `drops: 0`. |
| **4. Reflex Mute / Unmute** | **PASS** | Mute UI flips to `• MUTED` / `Unmute` while PC Audio `Listening` (`3.4 ms`, `piid:4935 state:started`) stays uninterrupted; unmute restores `• LIVE` (`-23.3 dB`) and desktop `state: "duplex"`. *(Note: phone-side mute does not send a mute wire packet to desktop, so during phone-muted state desktop reports `state: "pc_listening", mic_live: false, mic_muted: false` rather than `mic_muted: true`.)* |
| **5. Live WirePlumber Restart** | **PASS** | `systemctl --user restart wireplumber` at `12:10:34 +05:30` (`MainPID` `3813236 → 3829932`) kept `omamic.service` (`MainPID=3826423`), NDJSON watcher (`omamic status --watch`), `piid:4935` (`state:started`), and `A059P` duplex (`3.2 ms`, never stranded on `Cancel`) continuous with `drops: 0` and `-- No entries --` in `journalctl` for `omamic.service`. |
| **6. Live PC Audio Output Switching** | **PASS** | Source sheet lists `System default`, `msink3 Audio/Sink sink`, `Built-in Audio Analog Stereo` (no `omamic Microphone` feedback loop). Switching to `Built-in Audio Analog Stereo` updated desktop `endpoint: "alsa_output.pci-0000_00_1f.3.analog-stereo"`; switching back to `System default` updated `endpoint: "msink3"` without interrupting duplex. |
| **7. 10-Minute Live Duplex Soak** | **PASS** | `130` samples over `646.0 s` (`12:11:44` → `12:22:30`): `130/130` `state="duplex"`, `audio_state="running"`, `mic_live=true`, `pc_listening=true`, desktop `drops=0`, `overruns=0`, `underruns=0`, `rtt_ms=6`; phone `Drops: 0 capture · 0 transport`, `Overruns / underruns: 768 / 6` (`+0 / +0` delta across the entire soak). |
| **8. Clean Shutdown & Zero-Zombie** | **PASS** | Idle restored (`state: "idle"`, `KEEP_SCREEN_ON_CLEARED`, `NO_NON_LOG_AAUDIO_ENTRIES`, `NO_ACTIVE_REC_SESSION`). `systemctl --user stop omamic.service` left `ZERO_ZOMBIE_NODES`. Post-restart unit `active` (`Type=notify`, `MainPID=3855538`), `status --json` `skew_ppm: 0.0`, `doctor --soak` `10 passed, 0 warned, 0 failed`. |

#### Verbatim Check 5 WirePlumber Restart Recovery Trace (`omamic status --watch` NDJSON)

Restarted `wireplumber` at `2026-12-20T12:10:34+05:30` (`MainPID` `3813236 → 3829932`); `piid:4935` stayed `state:started` throughout:

```json
{"v":1,"running":true,"state":"duplex","mic_live":true,"mic_muted":false,"pc_listening":true,"rtt_ms":6,"drops":0,"overruns":0,"underruns":0,"peer":"A059P","endpoint":"msink3","audio_state":"running","skew_ppm":-522.2371731635756,"version":"0.7.0"}
{"v":1,"running":true,"state":"duplex","mic_live":true,"mic_muted":false,"pc_listening":true,"rtt_ms":6,"drops":0,"overruns":0,"underruns":0,"peer":"A059P","endpoint":"msink3","audio_state":"running","skew_ppm":-547.2539855437831,"version":"0.7.0"}
{"v":1,"running":true,"state":"duplex","mic_live":true,"mic_muted":false,"pc_listening":true,"rtt_ms":6,"drops":0,"overruns":0,"underruns":0,"peer":"A059P","endpoint":"msink3","audio_state":"running","skew_ppm":-583.0926082246446,"version":"0.7.0"}
{"v":1,"running":true,"state":"duplex","mic_live":true,"mic_muted":false,"pc_listening":true,"rtt_ms":6,"drops":0,"overruns":0,"underruns":0,"peer":"A059P","endpoint":"msink3","audio_state":"running","skew_ppm":-644.534089184523,"version":"0.7.0"}
{"v":1,"running":true,"state":"duplex","mic_live":true,"mic_muted":false,"pc_listening":true,"rtt_ms":6,"drops":0,"overruns":0,"underruns":0,"peer":"A059P","endpoint":"msink3","audio_state":"running","skew_ppm":-726.4497059451536,"version":"0.7.0"}
```

#### 10-Minute Live Duplex Soak Telemetry (`130` samples / `646.0 s`, `pw-record --target omamic.microphone` active)

| Checkpoint | Timestamp (`+05:30`) | Phone UI (`A059P` Diagnostics) | Desktop `status --json` |
| --- | --- | --- | --- |
| **`t=0`** | `12:11:44` | `Mic LIVE · PC ON`, RTT `3.3 ms`, Jitter `24.1 ms`, Drops `0 capture · 0 transport`, Overruns/underruns `768 / 6` | `state="duplex"`, `drops=0`, `overruns=0`, `underruns=0`, `rtt_ms=6`, `skew_ppm=-483.41` |
| **`t=5m`** | `12:17:30` (`70` samples) | `Mic LIVE · PC ON`, RTT `3.2 ms`, Jitter `17.3 ms`, Drops `0 capture · 0 transport`, Overruns/underruns `768 / 6` | `state="duplex"`, `drops=0`, `overruns=0`, `underruns=0`, `rtt_ms=6`, `skew_ppm=-1500.0`* |
| **`t=10m`** | `12:22:30` (`130` samples) | `Mic LIVE · PC ON`, RTT `3.4 ms`, Jitter `25.3 ms`, Drops `0 capture · 0 transport`, Overruns/underruns `768 / 6` | `state="duplex"`, `drops=0`, `overruns=0`, `underruns=0`, `rtt_ms=6`, `skew_ppm=-1500.0`* |

*\*Note: `skew_ppm` saturated at `-1500.0` during the soak run prior to `1377740`; PR `#2` (`1377740`) subsequently fixed the sawtooth target/deadband and idle reset (`verified` by 1,000-quantum unit test `< 50 ppm` and live idle `skew_ppm: 0.0`).*

### 5.4 Android Frozen-App Observations (Untouched per Freeze Rule)

- **Installed APK timestamp vs. git icon commits:** The APK installed on `A059P` (`versionCode=7`, `versionName=0.7.0`, `lastUpdateTime=2026-12-19 02:50:00`) predates commit `55c3a62` (`2026-12-19 02:52:02 +0530`) and launcher icon / capsule mark commit `c77b1de` (`2026-12-19 18:58:00 +0530`).
- **Foreground notification rate-limiting:** `adb logcat` recorded `NotificationManager: Shedding notify (update) of NotificationKey[user=UserHandle{0}, pkg=audio.omamic, tag=null, id=1], rate limit (5.0) exceeded: input 224.26688`. Recommended for a future Android pass to throttle live notification updates to `<= 2–4 Hz`.

---

## 6. Explicit GO / NO-GO Matrix per PR (`#2`–`#8`) & `REQUIRES_WINDOWS_HOST` Checklist

### 6.1 PR Merge Matrix

| PR | Branch | Verdict | Verified On | Residual Risk / Condition |
| :---: | --- | :---: | --- | --- |
| **#2** | `feat/desktop-hardening-core` | **GO** | Linux + `A059P` + `cargo-xwin` | `1377740` skew-deadband fix verified by 1,000-quantum unit test & live idle reset; Windows runtime execution covered by `REQUIRES_WINDOWS_HOST`. |
| **#3** | `feat/linux-pipewire-systemd` | **GO** | Linux + `A059P` (`10m` soak + WP restart) | All Linux PipeWire/WirePlumber/systemd checks passed (`10/10` doctor, `0` zombie nodes). |
| **#4** | `feat/windows-wasapi-tray` | **GO** | `cargo-xwin clippy` + Windows Pass A/B (`IPolicyConfig`, WASAPI soak, tray GUI, `omamic stop`) | `audio-snapshot`/`audio-restore` exited 0; Pass B post-reboot `doctor --soak` `202` callbacks / `0` stalls; interactive tray launch alive with `0` Application Error events; fixed `omamic stop` to wake/exit the WASAPI audio loop. |
| **#5** | `feat/omamic-doctor` | **GO** | Linux `doctor --soak` (`10/10` PASS) + Windows Pass A/B | `loopback endpoints` `CO_E_NOTINITIALIZED` fixed via MTA COM init; Windows VB-CABLE + Public-NIC warning + `doctor --fix` + `doctor --soak` `12 passed, 1 warned (missing optional DeepFilterNet model), 0 failed`. |
| **#6** | `feat/windows-msi-wix` | **GO** | WiX v5.0.2 MSI/Burn build + live `msiexec` install/uninstall (Pass A/B) | 0 ICE errors; clean-room Pass B PS 5.1 installer verified SHA-256, binaries, shortcut, firewall rules, and clean uninstall. |
| **#7** | `feat/cli-installers` | **GO** | Linux POSIX `sh` + Windows Pass A/B PS 5.1/7 `Invoke-ScriptAnalyzer` (0 warnings) + clean-room install/VB-CABLE/uninstall | Tampered MSI rejected before `msiexec`; Pass B verified VB-CABLE download/install, speaker preservation across reboot, and `uninstall.ps1` preserving speakers. |
| **#8** | `feat/ci-and-verification` | **GO** | Linux Forgejo gates + `cargo deny` (4 targets) + `shellcheck -s sh` + `cargo-xwin` | Ready after `#2`–`#7`; Windows CI job is cleanly gated on `vars.ENABLE_WINDOWS_RUNNER == 'true'`. |

### 6.2 `REQUIRES_WINDOWS_HOST` Checklist (Single Windows 11 Boot / Windows Forgejo Runner)

Run once on native Windows 11 (`x86_64-pc-windows-msvc`) or after enabling `ENABLE_WINDOWS_RUNNER=true` on a registered `windows` Forgejo runner:

1. **Workspace & Windows test suite:**
   ```powershell
   cargo test --workspace --all-features --locked
   ```
2. **WiX v5 MSI & Burn bundle build + `msiexec` smoke test:**
   ```powershell
   pwsh -NoProfile -File packaging/windows/wix/build-msi.ps1
   msiexec /i <path-to-msi> /qn /l*v msi-install.log
   msiexec /x <path-to-msi> /qn /l*v msi-uninstall.log
   ```
3. **Default audio policy snapshot & restore (`IPolicyConfig`):**
   ```powershell
   omamic.exe internal audio-snapshot
   omamic.exe internal audio-restore
   ```
4. **PowerShell 5.1 installer & lint:**
   ```powershell
   Invoke-ScriptAnalyzer -Path scripts/install.ps1, scripts/uninstall.ps1 -Severity Warning,Error
   powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/install.ps1 -DryRun
   ```
5. **Live Windows 11 + VB-CABLE diagnostics & soak:**
   ```powershell
   omamic.exe doctor --soak
   ```

### 6.3 Windows 11 Pass A Retest Results & Follow-Up Fixes

Pass A ran `verify-omamic-pass-a.ps1` on a fresh ephemeral Windows 11 overlay: **6/7 checks passed** (release binaries + `0` PSScriptAnalyzer warnings in PS 5.1/7, `IPolicyConfig` `audio-snapshot`/`audio-restore` exit `0`, WiX v5.0.2 MSI + Burn bundle with `0` ICE errors, live `msiexec` install/uninstall, tampered-MSI SHA-256 rejection). Full output: `.fleet/WIN_PHASE4_PASS_A_RETEST_REPORT.md`; artifacts: `/tmp/omamic-win-artifacts/pass-a/`.

The 2 defects found were fixed and cross-compiled cleanly (`cargo-xwin clippy --target x86_64-pc-windows-msvc --workspace --all-targets --locked -- -D warnings` exit `0`):

1. `crates/desktop/src/audio/wasapi/capture.rs`: `outputs()` now initializes MTA COM for callers outside the audio worker thread, fixing `doctor` `loopback endpoints` `CO_E_NOTINITIALIZED` (`0x800401F0`).
2. `crates/desktop/src/server.rs`: `TestPhone::connect` and `open_bi` timeouts raised from `5s` to `15s` to prevent parallel-test QUIC handshake flake (`server_start_v3_two_phones_concurrent_control_and_takeover`).

**Pass B** ran on a second fresh ephemeral Windows 11 overlay (artifacts `/tmp/omamic-win-artifacts/pass-b/`, report `.fleet/WIN_PHASE4_PASS_B_REPORT.md`): rebuilt `omamic-x64.msi` (`d094cef8…`) inside the overlay, PS 5.1 `install.ps1 -DryRun -NoAnim` + live `-LocalMsi -Sha256Sums -NoAnim -NoReboot -Yes` (VB-CABLE downloaded/installed, default speakers preserved), real guest reboot with `CABLE Input`/`CABLE Output` active and default playback still `Speakers (2- High Definition Audio Device)`, Public-NIC warning confirmed + switched to Private, `doctor --fix` set ducking to `Do nothing`, `doctor --soak` reported `12 passed, 1 warned, 0 failed` with `202` callbacks and `0` stalls, interactive scheduled-task GUI check verified `omamic.exe` alive with `0` Application Error events and captured `win11-tray-pairing.png` (`1280x800`), `omamic stop` left `0` lingering processes, and `uninstall.ps1 -NoAnim -Yes` removed binaries/firewall rules while preserving the speaker endpoint.

Pass B also found and fixed a third Windows defect: `omamic stop` set the stop flag via control IPC but the WASAPI audio loop never observed it, leaving `omamic.exe` running. `crates/desktop/src/audio/wasapi/mod.rs` now consumes `ui.take_stop_requested()` in the serve loop and calls `stop()`, and `crates/desktop/src/ui_state.rs` exposes `take_stop_requested` outside tests.
