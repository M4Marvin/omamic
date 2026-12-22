# Desktop Hardening — Progress & Blockers

## Stacked Feature Branch Dashboard

| Phase | Scope | Branch | Status |
| --- | --- | --- | --- |
| **Phase 0** | Audit, Baseline & Inventory | `dev` (`9b72289`) | **Complete** — [desktop-hardening-audit.md](file:///home/marvin/codes/omamic/docs/reports/desktop-hardening-audit.md) |
| **Phase 1** | Desktop Core (`AudioSupervisor`, `ClockSkewController`, `NetworkInterfaceRanker`, IPC/CLI, `agent.lock`) | `feat/desktop-hardening-core` | ✅ Committed |
| **Phase 2** | Linux Audio (PipeWire metadata/mic recovery, power resume, `doctor`, `sd_notify` / `Type=notify`) | `feat/linux-pipewire-systemd` | ✅ Committed |
| **Phase 3** | Windows Audio & Tray (WASAPI silent keepalive, `RATEADJUST`, hot-plug/MMCSS, `IPolicyConfig`, VB-CABLE helper, `.ico`, tray) | `feat/windows-wasapi-tray` | ✅ Committed |
| **Phase 4** | Windows Doctor, Tray & Pairing Window (`omamic doctor`, ducking/firewall checks, readiness polish) | `feat/omamic-doctor` | ✅ Committed |
| **Phase 5** | Windows Packaging & CI (WiX v5 MSI + Burn VB-CABLE bundle, `windows-latest` CI workflow) | `feat/windows-msi-wix` | ⏭ Next |
| **Phase 6** | Linux Packaging & Omarchy Integration (`PKGBUILD`, `.SRCINFO`, Omarchy bar/Quickshell/UFW) | `feat/desktop-hardening-linux-pkg` *(planned stack)* | Pending Phase 5 |
| **Phase 7** | Hygiene, E2E Verification & Soak Tests (`deny.toml` cleanup, local & A059P duplex soaks) | `feat/desktop-hardening-soak` *(planned stack)* | Pending Phase 6 |

---

## Pre-Existing Uncommitted WIP

Pre-existing uncommitted `dev` WIP (`.forgejo/workflows/ci.yml`, `.forgejo/workflows/release.yml`, `CONTRIBUTING.md`, `android/app/build.gradle.kts`, and untracked `packaging/check-version.sh`) is safely preserved in git stash **`pre-goal-mode-dev-wip`** (`stash@{0}: On dev: pre-goal-mode-dev-wip`).

---

## Blockers / Environment Notes for User

1. **Physical Android `A059P` is currently offline in `adb`** (`adb-00170153J004012-Kc5YYG._adb-tls-connect._tcp offline transport_id:1`):
   - The live 10-minute phone duplex soak requires the `A059P` to be online in `adb`.
   - Local PipeWire, loopback, and simulation soaks will still run natively on the host without waiting on the phone.
2. **Windows & shell-formatting host tools are not installed (`x86_64-w64-mingw32-gcc`, `wix`, `pwsh`, `shfmt`, `cargo-xwin`)**:
   - Full Windows binary compilation (`omamic.exe`, `omamicw.exe`), WiX v5 MSI/Burn packaging, and PowerShell `PSScriptAnalyzer` checks will be verified via the GitHub Actions `windows-latest` CI workflow.
   - All pure-Rust Windows logic will still be covered by native unit tests running on Linux.

---

## Progress Log

- **2026-12-19 22:51 +05:30** — Phase 0 complete: baseline checks verified (`cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo deny check`, `cargo test` 405 passed / 0 failed / 14 ignored), audit written to `docs/reports/desktop-hardening-audit.md`, and `progress_and_blockers.md` initialized on `feat/desktop-hardening-core`.
- **2026-12-19 23:05 +05:30** — Phase 1 complete on `feat/desktop-hardening-core`: Wave 1C clippy/dead-code lints resolved without dead-code suppression attributes; verified `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo deny check`, and `cargo test --workspace --all-features --locked` (438 passed, 0 failed, 14 ignored across 13 suites).
- **2026-12-19 23:14 +05:30** — Phase 2 complete on `feat/linux-pipewire-systemd`: hardened PipeWire virtual mic `StreamState::Paused | StreamState::Streaming` availability, metadata rebind, `sd_notify` / `Type=notify`, `omamic.service`, Arch/AUR PKGBUILDs, and `docs/integrations/omarchy.md`; verified `cargo fmt --all`, `RUSTC_WRAPPER='' fleet-gate`, and `cargo test --workspace --all-features --locked` (446 passed, 0 failed, 14 ignored across 13 suites); next branch `feat/windows-wasapi-tray`.
- **2026-12-19 23:20 +05:30** — Phase 3B implemented on `feat/windows-wasapi-tray`: generated multi-res PNG-compressed `packaging/windows/omamic.ico` (`16`/`32`/`48`/`256`); added pure-Rust COM `crates/desktop/src/windows/audio_policy.rs` (`snapshot_defaults`, `restore_defaults`, `set_default_omamic_mic`, `vbcable_driver_registered`, HTTPS WinHTTP `setup_vbcable` with official VB-Audio fallback & 90s timeout, zero bundled VB-CABLE binaries); wired `crates/desktop/src/internal.rs` with cross-platform restore-planning and URL-validation helpers + unit tests; updated `pairing_window.rs` to back up defaults to `<state_dir>/audio-defaults-backup.json` before `IPolicyConfig` and scale GDI metrics via dynamic `SetProcessDpiAwarenessContext` / `GetDpiForWindow` + `WM_DPICHANGED`; upgraded `tray.rs` with `WS_OVERLAPPED`, `NOTIFYICON_VERSION_4` (`NIM_SETVERSION`), owned `omamic.ico` loading + `DestroyIcon`, 1500 ms `WM_POWERBROADCAST` resume settle timer, direct `omamic.exe doctor --pause`, `HKCU\...\Run\omamic` Start on Sign-in toggle, Open Logs Folder, and explicit `NIM_DELETE` on quit. Windows binary compilation remains pending CI (`windows-latest`).
- **2026-12-19 23:26 +05:30** — Phase 3 complete on `feat/windows-wasapi-tray`: audited `#[cfg(windows)]` modules against `windows-0.62.2`, `windows-sys-0.61.2`, and `wasapi-0.27.0` (`Win32_Foundation` feature made explicit in `crates/desktop/Cargo.toml`, removed invalid `HBRUSH::default()` and unused `DT_LEFT`/`HBRUSH` in `pairing_window.rs`, removed unused `EndpointFlow` and replaced `#[windows::core::interface]` with minimal `IPolicyConfigVtbl` + `Interface` impl in `audio_policy.rs` to eliminate dead-code warnings on Windows CI, replaced crate-level `allow(dead_code)` in `audio/wasapi/policy.rs` with `#[cfg(any(windows, test))]` / `#[cfg(windows)]`); verified `file packaging/windows/omamic.ico` (4-icon MS Windows icon resource), `cargo fmt --all`, `RUSTC_WRAPPER='' cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo deny check`, `RUSTC_WRAPPER='' fleet-gate` (`PASS`), and `cargo test --workspace --all-features --locked` (459 passed, 0 failed, 14 ignored across 13 suites). Next branch: `feat/omamic-doctor`.
- **2026-12-19 23:45 +05:30** — Phase 4 complete on `feat/omamic-doctor`: added `Win32_System_Ole` feature to `crates/desktop/Cargo.toml` (zero new crates; `cargo metadata --locked` verified), exposed `pub(crate) mod capture;` in `crates/desktop/src/audio/wasapi/mod.rs`, wired `windows::run(opts)` in `crates/desktop/src/doctor/mod.rs`, and implemented full Windows `omamic doctor` in `crates/desktop/src/doctor/windows.rs` (preserving `readiness()` for `pairing_window.rs`) covering VB-CABLE presence/reboot/disabled/mute/gain/sample-rate/default-playback checks with `--fix` backup restore, HKCU & HKLM Microphone Privacy checks, `UserDuckingPreference` check with `--fix` write to `REG_DWORD = 3`, `INetworkListManager` Public network warning, `INetFwPolicy2` / `IEnumVARIANT` firewall inspection with `netsh` fallback, loopback endpoint + NIC + UDP 47165 + 500 ms mDNS self-tests, daemon IPC/autostart/models checks, and 2-second MMCSS-backed WASAPI loopback soak (`--soak`); verified `windows-0.62.2` and `windows-sys-0.61.2` symbols against local Cargo registry, `cargo fmt --all`, `RUSTC_WRAPPER='' cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo deny check` (`advisories ok, bans ok, licenses ok, sources ok`), `RUSTC_WRAPPER='' fleet-gate` (`PASS`), and `cargo test --workspace --all-features --locked` (470 passed, 0 failed, 14 ignored across 13 suites). Windows binary compilation remains pending CI (`windows-latest`). Next branch: `feat/windows-msi-wix`.
