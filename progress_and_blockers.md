# Desktop Hardening — Progress & Blockers

## Stacked Feature Branch Dashboard

| Phase | Scope | Branch | Status |
| --- | --- | --- | --- |
| **Phase 0** | Audit, Baseline & Inventory | `dev` (`9b72289`) | **Complete** — [desktop-hardening-audit.md](file:///home/marvin/codes/omamic/docs/reports/desktop-hardening-audit.md) |
| **Phase 1** | Desktop Core (`AudioSupervisor`, `ClockSkewController`, `NetworkInterfaceRanker`, IPC/CLI, `agent.lock`) | `feat/desktop-hardening-core` | ✅ Committed |
| **Phase 2** | Linux Audio (PipeWire metadata/mic recovery, power resume, `doctor`, `sd_notify` / `Type=notify`) | `feat/linux-pipewire-systemd` | ✅ Committed |
| **Phase 3** | Windows Audio & Tray (WASAPI silent keepalive, `RATEADJUST`, hot-plug/MMCSS, `IPolicyConfig`, tray) | `feat/windows-wasapi-tray` | 🔄 Next |
| **Phase 4** | Windows Doctor, Tray & Pairing Window (`.ico`, DPI awareness, autostart toggle, ducking/firewall checks) | `feat/desktop-hardening-win-ui` *(planned stack)* | Pending Phase 3 |
| **Phase 5** | Windows Packaging & CI (WiX v5 MSI + Burn VB-CABLE bundle, `windows-latest` CI workflow) | `feat/desktop-hardening-win-pkg` *(planned stack)* | Pending Phase 4 |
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
