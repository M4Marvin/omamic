# Desktop Hardening — Progress & Blockers

## Stacked Feature Branch Dashboard

| Phase | Scope | Branch | Status |
| --- | --- | --- | --- |
| **Phase 0** | Audit, Baseline & Inventory | `dev` (`9b72289`) | ✅ Complete — [desktop-hardening-audit.md](file:///home/marvin/codes/omamic/docs/reports/desktop-hardening-audit.md) |
| **Phase 1** | Desktop Core (`AudioSupervisor`, `ClockSkewController`, `NetworkInterfaceRanker`, IPC/CLI, `agent.lock`) | `feat/desktop-hardening-core` (`bd0aa3a`) | ✅ Complete |
| **Phase 2** | Linux Audio (PipeWire metadata/mic recovery, power resume, `doctor`, `sd_notify` / `Type=notify`) | `feat/linux-pipewire-systemd` (`ae857c2`) | ✅ Complete |
| **Phase 3** | Windows Audio & Tray (WASAPI silent keepalive, `RATEADJUST`, hot-plug/MMCSS, `IPolicyConfig`, VB-CABLE helper, `.ico`, tray) | `feat/windows-wasapi-tray` (`7a2a035`) | ✅ Complete |
| **Phase 4** | Windows Doctor, Tray & Pairing Window (`omamic doctor`, ducking/firewall checks, readiness polish) | `feat/omamic-doctor` (`ee6be54`) | ✅ Complete |
| **Phase 5** | Windows Packaging & Signing (WiX v5 MSI + Burn bundle, WinGet manifests, signing guide) | `feat/windows-msi-wix` (`988ae9a`) | ✅ Complete |
| **Phase 6** | CLI Installers (`scripts/install.sh`, `uninstall.sh`, `install.ps1`, `uninstall.ps1`) | `feat/cli-installers` (`a570de5`) | ✅ Complete |
| **Phase 7** | Forgejo Actions CI & Release Workflows, Planted-Bug Proofs, Live Linux Verification & Final Report | `feat/ci-and-verification` | ✅ Complete — [phase-6-desktop-hardening.md](file:///home/marvin/codes/omamic/docs/reports/phase-6-desktop-hardening.md) |

---

## Pre-Existing Uncommitted WIP

Pre-existing `dev` Forgejo workflow/versioning updates (`.forgejo/workflows/ci.yml`, `.forgejo/workflows/release.yml`, `CONTRIBUTING.md`, `android/app/build.gradle.kts`, and `packaging/check-version.sh`) are committed on `dev` (`b1a51c2`), and their Forgejo conventions are preserved in `.forgejo/workflows/` on `feat/ci-and-verification`.

---

## Remaining User-Only Validation Actions

No code blockers remain in this branch stack. The following actions require a Windows Forgejo runner, a Windows desktop, or restarting the user's live daemon:

1. **Register a `windows` Forgejo runner and enable `ENABLE_WINDOWS_RUNNER=true`:**
   - Exercises Windows binary compilation (`omamic.exe`, `omamicw.exe`), WiX v5.0.2 MSI/Burn build, live `msiexec` install/firewall/`doctor --json`/uninstall smoke test, `PSScriptAnalyzer`, and tampered-MSI rejection via Forgejo Actions (`.forgejo/workflows/ci.yml` and `.forgejo/workflows/release.yml`).
   - Linux `beast` runner exercises Rust checks, Android checks, `shellcheck`, installer dry-run, isolated round-trip install/uninstall, and tampered-tarball rejection.
2. **Optional Windows hardware test on the Windows partition:**
   - Run `scripts/install.ps1`, verify VB-CABLE snapshot/restore (`audio-defaults-backup.json`), and run `omamic.exe doctor --soak`.
3. **Optional live 10-minute `A059P` duplex soak:**
   - `A059P` is visible over wireless ADB (`adb-00170153J004012-Kc5YYG._adb-tls-connect._tcp`). The live pre-upgrade `omamic.service` (PID 1811) was left running undisturbed; upgrade and restart `omamic.service` before running the 10-minute soak command in [phase-6-desktop-hardening.md](file:///home/marvin/codes/omamic/docs/reports/phase-6-desktop-hardening.md).
4. **Optional restore of stashed `dev` WIP:**
   - Run `git switch dev && git stash pop stash@{0}` when ready to resume the stashed `pre-goal-mode-dev-wip` edits.

---

## Progress Log

- **2026-12-19 22:51 +05:30** — Phase 0 complete: baseline checks verified (`cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo deny check`, `cargo test` 405 passed / 0 failed / 14 ignored), audit written to `docs/reports/desktop-hardening-audit.md`, and `progress_and_blockers.md` initialized on `feat/desktop-hardening-core`.
- **2026-12-19 23:05 +05:30** — Phase 1 complete on `feat/desktop-hardening-core` (`bd0aa3a`): Wave 1C clippy/dead-code lints resolved without dead-code suppression attributes; verified `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo deny check`, and `cargo test --workspace --all-features --locked` (438 passed, 0 failed, 14 ignored across 13 suites).
- **2026-12-19 23:14 +05:30** — Phase 2 complete on `feat/linux-pipewire-systemd` (`ae857c2`): hardened PipeWire virtual mic `StreamState::Paused | StreamState::Streaming` availability, metadata rebind, `sd_notify` / `Type=notify`, `omamic.service`, Arch/AUR PKGBUILDs, and `docs/integrations/omarchy.md`; verified `cargo fmt --all`, `RUSTC_WRAPPER='' fleet-gate`, and `cargo test --workspace --all-features --locked` (446 passed, 0 failed, 14 ignored across 13 suites).
- **2026-12-19 23:26 +05:30** — Phase 3 complete on `feat/windows-wasapi-tray` (`7a2a035`): generated multi-res `packaging/windows/omamic.ico` (`16`/`32`/`48`/`256`), added pure-Rust COM `crates/desktop/src/windows/audio_policy.rs` (`snapshot_defaults`, `restore_defaults`, `set_default_omamic_mic`, `vbcable_driver_registered`, HTTPS WinHTTP `setup_vbcable` with zero bundled VB-CABLE binaries), upgraded `pairing_window.rs` (backup + DPI scaling) and `tray.rs` (`NOTIFYICON_VERSION_4`, owned icon, resume timer, autostart toggle), and verified `cargo fmt --all`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo deny check`, `RUSTC_WRAPPER='' fleet-gate` (`PASS`), and `cargo test --workspace --all-features --locked` (459 passed, 0 failed, 14 ignored across 13 suites).
- **2026-12-19 23:45 +05:30** — Phase 4 complete on `feat/omamic-doctor` (`ee6be54`): implemented cross-platform Windows `omamic doctor` in `crates/desktop/src/doctor/windows.rs` with `--fix` backup restore, microphone privacy/ducking/network/firewall checks, and 2-second WASAPI loopback soak (`--soak`); verified `cargo fmt --all`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo deny check`, `RUSTC_WRAPPER='' fleet-gate` (`PASS`), and `cargo test --workspace --all-features --locked` (470 passed, 0 failed, 14 ignored across 13 suites).
- **2026-12-19 23:50 +05:30** — Phase 5 complete on `feat/windows-msi-wix` (`988ae9a`): added WiX Toolset v5 MSI `packaging/windows/wix/Package.wxs`, Burn bootstrapper `Bundle.wxs`, `build-msi.ps1`, `packaging/windows/README.md`, WinGet 1.6.0 manifests, and `docs/RELEASE_SIGNING.md`; verified XML/YAML syntax, zero VB-CABLE binaries, and `RUSTC_WRAPPER='' fleet-gate` (`PASS`).
- **2026-12-19 23:59 +05:30** — Phase 6 complete on `feat/cli-installers` (`a570de5`): added `scripts/install.sh`, `scripts/uninstall.sh`, `scripts/install.ps1`, and `scripts/uninstall.ps1` with single-elevation flows, strict `SHA256SUMS` verification before extraction/`msiexec`, `osaka-jade` color fallback, cursor reset, and zero bundled VB-CABLE binaries.
- **2026-12-20 00:05 +05:30** — Phase 7 complete on `feat/ci-and-verification`: fixed active `omamic.service` UDP 47165 detection in `crates/desktop/src/doctor/linux.rs` (`omamic doctor`: 8 passed / 1 warned / 0 failed, `omamic doctor --soak`: 9 passed / 1 warned / 0 failed, `187 callbacks`, `0 stalls`, zero zombie PipeWire nodes), fixed a bonus `omamic-state` proptest invariant in `crates/state/src/desktop.rs` (saved seed `10811690841624588792` in `crates/state/tests/model_sim.proptest-regressions`, zero wire changes: reset and push `voice_runtime: Off` before replacing `self.lease` in `acquire` handover and `release`), recorded all 4 planted-bug proofs and live Linux hardware verification in `docs/reports/phase-6-desktop-hardening.md`, and verified `cargo fmt --all`, `git diff --check`, `RUSTC_WRAPPER='' fleet-gate` (`PASS`), and `cargo deny check`.
- **2026-12-20 00:20 +05:30** — Migrated CI and release workflows from GitHub Actions to **Forgejo Actions**: deleted `.github/workflows/ci.yml` and `.github/workflows/release.yml`, updated `.forgejo/workflows/ci.yml` and `.forgejo/workflows/release.yml` (preserving `runs-on: beast`, `https://code.forgejo.org/actions/checkout@v4`, `fetch-depth: 0`, `packaging/check-version.sh`, `Release tag on main`, Forgejo release publish, optional GitHub mirror, and adding Linux installer checks + gated `windows` Forgejo runner jobs), and updated `docs/RELEASE_SIGNING.md`, `packaging/windows/README.md`, `docs/reports/phase-6-desktop-hardening.md`, and `progress_and_blockers.md`.
