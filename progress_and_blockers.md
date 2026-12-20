# Desktop Hardening — Progress & Blockers

## Stacked Feature Branch Dashboard

| Phase | Scope | Branch | Status |
| --- | --- | --- | --- |
| **Phase 0** | Audit, Baseline & Inventory | `dev` (`9b72289`) | ✅ Complete — [desktop-hardening-audit.md](file:///home/marvin/codes/omamic/docs/reports/desktop-hardening-audit.md) |
| **Phase 1** | Desktop Core (`AudioSupervisor`, `ClockSkewController`, `NetworkInterfaceRanker`, IPC/CLI, `agent.lock`) | `feat/desktop-hardening-core` (`1377740`) | ✅ Complete (PR #2) |
| **Phase 2** | Linux Audio (PipeWire metadata/mic recovery, power resume, `doctor`, `sd_notify` / `Type=notify`) | `feat/linux-pipewire-systemd` (`0fded6e`) | ✅ Complete (PR #3) |
| **Phase 3** | Windows Audio & Tray (WASAPI silent keepalive, `RATEADJUST`, hot-plug/MMCSS, `IPolicyConfig`, VB-CABLE helper, `.ico`, tray) | `feat/windows-wasapi-tray` (`2a6692e`) | ✅ Complete (PR #4) |
| **Phase 4** | Windows Doctor, Tray & Pairing Window (`omamic doctor`, ducking/firewall checks, readiness polish) | `feat/omamic-doctor` (`14753e2`) | ✅ Complete (PR #5) |
| **Phase 5** | Windows Packaging & Signing (WiX v5 MSI + Burn bundle, WinGet manifests, signing guide) | `feat/windows-msi-wix` (`932635b`) | ✅ Complete (PR #6) |
| **Phase 6** | CLI Installers (`scripts/install.sh`, `uninstall.sh`, `install.ps1`, `uninstall.ps1`) | `feat/cli-installers` (`85f5860`) | ✅ Complete (PR #7) |
| **Phase 7** | Forgejo Actions CI & Release Workflows, Planted-Bug Proofs, Live Linux + `A059P` Pre-Merge Verification | `feat/ci-and-verification` | ✅ Pre-Merge Verification Complete (PR #8) — [phase-7-pre-merge-verification.md](file:///home/marvin/codes/omamic/docs/reports/phase-7-pre-merge-verification.md) |

---

## `dev` Divergence & Stash Reconciliation

- `git stash list` is empty (`stash@{0}` was already committed into local `dev` at `b1a51c2`).
- Local `dev` (`b1a51c2`) is 1 commit ahead of `forgejo/dev` (`9b72289`). Minor context overlap exists only in `.forgejo/workflows/ci.yml` and `.forgejo/workflows/release.yml` (where `feat/ci-and-verification` already preserves `fetch-depth: 0`, `packaging/check-version.sh`, and `Release tag on main`). See [phase-7-pre-merge-verification.md](file:///home/marvin/codes/omamic/docs/reports/phase-7-pre-merge-verification.md#L48-L62) for the merge recommendation.

---

## Remaining User-Only Validation Actions (`REQUIRES_WINDOWS_HOST`)

**Zero Linux blockers remain.** All Linux checks (`481` workspace tests, `cargo-xwin clippy`, `cargo deny check`, POSIX `shellcheck`, `omamic doctor --soak` `10/10 PASS`, physical `A059P` Checks 1–8 including WirePlumber restart recovery and 10-minute duplex soak) are complete and passing. Remaining runtime checks require a Windows 11 host or `windows` Forgejo runner (`ENABLE_WINDOWS_RUNNER=true`):

1. `cargo test --workspace --all-features --locked` on `x86_64-pc-windows-msvc`
2. `packaging/windows/wix/build-msi.ps1` (WiX v5.0.2 MSI/Burn build) + `msiexec /i` & `msiexec /x` smoke test
3. `omamic.exe internal audio-snapshot` / `audio-restore` (`IPolicyConfig` runtime verification)
4. `scripts/install.ps1` dry-run + `Invoke-ScriptAnalyzer` on `scripts/install.ps1` and `scripts/uninstall.ps1`
5. `omamic.exe doctor --soak` on Windows 11 with VB-CABLE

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
- **2026-12-20 12:30 +05:30** — **Pre-Merge Verification COMPLETE** ([phase-7-pre-merge-verification.md](file:///home/marvin/codes/omamic/docs/reports/phase-7-pre-merge-verification.md)): resolved Windows `cargo-xwin clippy` (`x86_64-pc-windows-msvc`) errors/warnings, audited `IPolicyConfig` / `tray.rs` / `pairing_window.rs` / WiX v5 / PowerShell 5.1, converted Linux installers to strict POSIX `sh` (`shellcheck -s sh` 0 warnings), pruned stale `deny.toml` ignores and updated `pin-project-lite` (`0.2.17 → 0.2.19`), fixed 5 live-hardware catches across PRs `#2`/`#3`/`#5` (including `Audio/Source`, in-mainloop WirePlumber capture rebind, `mic_live`/`endpoint`/NDJSON `--watch`, `CaptureClockSkew` sawtooth target/deadband + stop reset, and `doctor --soak` stereo sink targeting), verified `omamic doctor --soak` (`10 passed, 0 warned, 0 failed`), and passed Hardware Matrix Checks 1–8 + 10-minute duplex soak (`130` samples / `646.0 s`, `0` drops) on physical `A059P`.
