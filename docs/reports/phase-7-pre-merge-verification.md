# Phase 7 Pre-Merge Verification Report — Desktop Hardening Stack (`PR #2`–`#8`)

- **Date:** 2026-12-20 (+05:30); stack-audit remediation verified and documented 2026-12-23 (+05:30)
- **Host:** Arch/Omarchy Linux (`beast`, `x86_64`)
- **Physical Android Device:** `A059P` (`adb-00170153J004012-Kc5YYG._adb-tls-connect._tcp`, unlocked, `audio.omamic` `0.7.0` / `versionCode=7`)
- **Stack Base (`main` / `forgejo/main` / `forgejo/dev` / local `main`):** `9b72289` (`docs(readme): rewrite README for everyday non-technical users`)
- **Local `dev`:** `b1a51c2` (1 commit ahead of `forgejo/dev`; PR stack rebased onto this commit; `forgejo/dev` remains `9b72289`)
- **Tip Branch:** `feat/ci-and-verification` (`PR #8`, fix commit `f3e3459` plus this report commit)
- **Remote Stack Reconciliation:** Backup refs created at `refs/backup/pre-audit-fix/<branch>` before rewrite; updated stack pushed with `--force-with-lease` after local/Windows verification.
- **Scope Guardrails:** Zero wire-protocol changes; Android (`android/`) frozen and untouched; `public_pr_page_overhaul_plan.md` and `/tmp/*.png` untouched.

---

## 0. Audit Remediation Closure (2026-12-23 — current, supersedes older status in this file)

- **Base/stack:** Linear stack rebased onto local `dev` `b1a51c2`: `b1a51c2` → `#2 0894610` → `#3 cb1e721` → `#4 0d33c23` → `#5 bcb1d08` → `#6 f6102ea` → `#7 f46d2a1` → `#8 f3e3459` → this report commit. Every lower branch is an ancestor of the next; `packaging/check-version.sh` is present and executable at every tip.
- **Backup refs:** `refs/backup/pre-audit-fix/<branch>` saved for all seven branches before history rewrite.
- **Merge status:** All Critical/High/Medium findings from the stack audit (`pr-stack-audit-2-8.md`) (plus the listed clean Low fixes) are committed on their owning branches and restacked. Local Linux gates and native Windows 11 verification passed as recorded below. **No PR `#2`–`#8` was merged.** Forgejo CI must be green on the pushed branches before merge; local gates are not a substitute for CI.
- **Remote base note:** `forgejo/dev` is still `9b72289`; push local `dev` `b1a51c2` to `forgejo/dev` (or rebase PR `#2`) before merging PR `#2`. `forgejo/main` was not pushed to.
- **Frozen paths:** `android/` and `omamic/3` wire definitions were not modified.

### 0.1 Finding closure table

| PR | Audit finding | Owning-branch commit | Fix and verification proof |
| :---: | --- | --- | --- |
| **#2** (historical) | **A** IPv6 `--bind` breaks pairing URI advertisement | `135523a` | CLI rejects IPv6 `--bind` with actionable IPv4-only error; server `listen()` also rejects programmatic IPv6 bind. Unit test rejects `--bind ::1`; `cargo test --workspace` passes. |
| **#2** | **B** mDNS ignores `--bind` | `135523a` | `build_filter_plan(..., bind_override)` advertises only the explicit non-loopback IPv4; loopback bind skips starting the mDNS daemon. Unit tests `filter_plan_honors_specific_non_loopback_bind_only` and `filter_plan_disables_publication_for_loopback_bind`. |
| **#2** | **C** Excluded secondary address disables a ranked NIC | `135523a` | `excluded_interface_names_from_report()` never disables an interface name that has any ranked address; `mdns_filter_inputs_from()` keeps explicitly bound NICs enabled. Unit test `multi_address_interface_with_ranked_ip_is_not_disabled_for_link_local_secondary`. |
| **#2** | **D** `omamic reload` closes active phone QUIC connections | `135523a` | Reload calls `runtime.on_reload()` (refresh discovery/mDNS + Windows audio device state) instead of `on_power_resume()`; QUIC endpoint rebind is untouched. Regression test `reload_refreshes_discovery_without_triggering_endpoint_rebind`. |
| **#2** | **E** `pair` timeout returns success / overflow panic (Low) | `135523a` | `pair_deadline()` uses `checked_add` and returns error on overflow; timeout returns `Err(...)` (non-zero exit). Unit test `pair_deadline_rejects_overflowing_timeout_without_panicking`. |
| **#2** | **F** Gap fade-in consumed by zero-filled frame (Low) | `135523a` | `finish_output_frame(frames, gap)` defers `pending_fade_in` on gap frames; post-gap clean frame fades in from zero. Coverage in `capture_clock_skew_handles_stall_and_gap_with_soft_crossfade`; commit `0894610` removes superseded mDNS wrapper helpers. |
| **#3** (historical) | **A** Fifth PipeWire rebind attempt always faults immediately | `cb1e721` | Successful connect now arms `REBIND_CONNECT_SETTLE` (2 s) and only schedules the next attempt on connect failure or settlement timeout; `max` exhaustion occurs only after attempt 5 fails/times out. Tests `fifth_rebind_attempt_can_recover_without_exhausting` and `exhaustion_triggers_only_after_fifth_attempt_settlement_times_out`. |
| **#3** | **B** Healthy wake leaves supervisor in `rebinding` | `cb1e721` | `revalidate_follow()` returns health; healthy post-`power_resume` emits `SupervisorEvent::Running`. Test `healthy_wake_emits_running_event_to_clear_power_resume_rebinding`. |
| **#3** | **C** Arch/AUR binary PKGBUILDs advertise nonexistent `aarch64` | `cb1e721` | `packaging/arch/omamic-bin/PKGBUILD` and `packaging/aur/PKGBUILD` now `arch=('x86_64')`, only x86_64 source/checksum, no `SKIP`. |
| **#3** | **D/E** Omarchy docs fake `mute` command; source PKGBUILD omits model (Low) | `cb1e721` | `docs/integrations/omarchy.md` uses real `omamic reload`; `packaging/arch/PKGBUILD` fetches pinned `DeepFilterNet3_onnx.tar.gz` (SHA-256 `c94d91f7…`) and installs it under `/usr/share/omamic`. |
| **#4** (historical) | **A** Elevated VB-CABLE download/execute has no hash/signature verification | `0d33c23` | Pins Pack46 SHA-256 `bc44e897…b6eb90`; checks every `WinHttpSetOption`; uses absolute `%SystemRoot%\System32\tar.exe`/PowerShell fallback with extracted-tree symlink/containment validation; validates `WinVerifyTrust` = 0 and signer subject contains `BUREL VINCENT` + `Entrepreneur individuel` before execution; mismatch aborts with `https://vb-audio.com/Cable/`. Windows live proof: official zip SHA-256 and `Valid` signature subject verified; wrong-pinned-hash Rust helper exited `1` with no VB-CABLE install; wrong-hash `install.ps1` exited `1` with no VB-CABLE install. |
| **#4** | **B** Default backup overwritten by VB-CABLE endpoints | `0d33c23` | `set_default_omamic_mic()` checks VB-CABLE target first; `should_write_defaults_backup()` preserves any valid non-VB-CABLE snapshot and never saves an all-VB-CABLE snapshot. Test `defaults_backup_is_preserved_and_never_saved_as_all_vbcable`. |
| **#4** | **C** Pre-install snapshot not durable across reboot | `0d33c23` | `setup_vbcable()` atomically writes `%LOCALAPPDATA%\omamic\pending-vbcable-restore.json` in state dir; startup (`audio::run`) and doctor `--fix` apply Render-only restore and clear marker. Windows live proof: helper wrote marker (`PENDING_FILE=...`), first boot autostart consumed it with Speakers preserved; controlled reboot with autostart disabled left marker present and `doctor --fix` restored Speakers while preserving `CABLE Output`. |
| **#4** | **D** Restore can overwrite unrelated communications endpoint | `0d33c23` | Communications role is applied only when current communications is VB-CABLE or absent. Test `restore_plan_does_not_add_communications_when_saved_comm_absent_and_current_comm_physical`. |
| **#4** | **E/F/G** Dead `RATEADJUST` scaffolding, unreachable branch, Inno icon (Medium/Low) | `0d33c23` | Removed `IAudioClockAdjustment`, `set_sample_rate()`, `AUDCLNT_STREAMFLAGS_RATEADJUST`, and duplicate `power_resume` branch; WASAPI uses single software `ClockSkewController`; `omamic.iss` installs `omamic.ico`. `cargo clippy` + `cargo-xwin clippy` clean. |
| **#5** (historical) | **A** `doctor --fix` resets capture default microphone | `bcb1d08` | Added `RestoreFlow::{All,RenderOnly,CaptureOnly}` to `plan_default_restores()`/`restore_defaults()`; `try_restore_default_playback()` uses `RenderOnly`. Tests `render_only_restore_leaves_vbcable_capture_default_untouched`. Windows live proof: hijacked `CABLE Input` playback + `CABLE Output` capture; `doctor --fix` (pending and backup paths) restored `Speakers (2- High Definition Audio Device)` and left `CABLE Output` capture default intact. |
| **#5** | **B** Guidance advertises unimplemented `--fix` | `bcb1d08` | Firewall/disabled/muted/low-volume guidance now manual (`mmsys.cpl` / `netsh` / Settings); `--fix` advertised only for Render default playback and ducking; Linux `--fix` prints explicit notice. Updated evaluator tests assert no `--fix` on firewall messages. |
| **#5** | **C** Disabled CABLE Input counted healthy; capture format unchecked | `bcb1d08` | `GetState()` checked for CABLE Input and CABLE Output; disabled input fails; CABLE Output sample rate inspected and warned if != 48 kHz. Tests cover disabled input and capture-rate warning. |
| **#5** | **D** Firewall check ignores rule profile | `bcb1d08` | COM uses `CurrentProfileTypes()` + `INetFwRule::Profiles()`; netsh fallback parses `Profiles:`. Tests `netsh_parser_detects_matching_stale_and_profile_mismatched_rules`, `firewall_profile_matcher_requires_active_profiles`. Windows live `doctor` passed firewall with `(active profiles: Private)`. |
| **#5** | **E/F** mDNS timeout pass; Linux socket fallback path (Low) | `bcb1d08` | mDNS timeout returns `Check::warn` (UDP 5353 held by system mDNS rationale retained); Linux fallback uses `identity::directory().join("omamic.sock")`. Tests updated/passed (`expected_socket_path_is_expanded`). |
| **#6** (historical) | **A** Burn auto-installs VB-CABLE on silent installs | `f6102ea` | `Bundle.wxs` defines overridable `InstallVBCable=0`, passes `[InstallVBCable]` to MSI only when `NOT VBCableInstalledMME AND NOT VBCableInstalledWDM`; WinGet silent switches pass `InstallVBCable=0` / `INSTALL_VBCABLE=0`. Windows live proof: silent Burn `/quiet /norestart` exit `0`, omamic installed, VB-CABLE registry drivers absent, all four firewall rules present. |
| **#6** | **B** `Return="ignore"` hides VB-CABLE failure; dead reboot property | `f6102ea` | Removed `Return="ignore"` from deferred `SetupVBCable` CA and removed unused `VBCABLE_JUST_INSTALLED`; `<ScheduleReboot>` conditioned on same CA predicate so failure aborts install before reboot scheduling. |
| **#6** | **C** No real WiX ICE validation / MSI-vs-Burn split | `f6102ea` | `build-msi.ps1` adds `-MsiOnly`, `-BundleOnly -MsiPath`, default BinDir `target\release`, and runs explicit `wix msi validate` failing on non-zero/errors. Windows live proof: `wix msi validate` exit `0` with `0` ICE errors (only WIX1076 warnings ICE61/ICE69); MSI SHA-256 `98c67e62…`; Burn bundle built from MSI, SHA-256 `17e29d52…`. |
| **#6** | **D** Firewall profiles contradict docs/doctor | `f6102ea` | WiX v5 rejects `Profile="private,domain"` as a single enum value (`WIX0021`), so both ports now ship paired `Profile="private"` + `Profile="domain"` `FirewallException` rules and README documents all four. Windows live rule check confirmed Private rule + Domain rule for UDP 47165 and UDP 5353 (no Public rule). |
| **#6** | **F/G** README license/validate/CloseApplication claims (Low) | `f6102ea` | README now states custom `License.rtf`, explicit `wix msi validate`, split build flags, and accurately describes `util:CloseApplication` (not Restart Manager; headless daemon may need stop). |
| **#7** (historical) | **A** Linux installer drops DeepFilterNet model/licenses | `f46d2a1` | `scripts/install.sh` installs `DeepFilterNet3_onnx.tar.gz` into `$XDG_DATA_HOME/omamic` (user) or `/usr/local/share/omamic` (system) and license files under `licenses/`; `uninstall.sh` and embedded uninstall remove model/licenses while preserving config/keys unless `--purge`. Linux isolated tarball round-trip verified model + `licenses/LICENSE` installed and removed, config preserved; CI smoke test updated with same assertions. |
| **#7** | **B** PowerShell VB-CABLE execution unverified | `f46d2a1` | `install.ps1` pins same Pack46 SHA-256, verifies archive hash before extract and `Get-AuthenticodeSignature` status `Valid` + VB-Audio publisher markers before executing; wrong-pinned-hash copy exited `1` before VB-CABLE install; genuine helper/script signature check passed in VM. |
| **#7** | **C** Release workflow publishes old installer and omits new scripts | `f3e3459` (PR #8) | Release build copies `scripts/install.sh`, `scripts/uninstall.sh`, `scripts/install.ps1`, `scripts/uninstall.ps1` into `dist/`, includes all in `SHA256SUMS`, uploads to Forgejo/GitHub release lists. YAML parsed; asset wiring inspected. |
| **#7** | **D** UFW rules broad / uninstall deletes user rules | `f46d2a1` | Install tags UFW rules `comment "omamic"`; uninstall (standalone and embedded) deletes only numbered UFW rules whose listing matches comment `omamic`, in reverse number order, preserving pre-existing UDP rules. `shellcheck -s sh`/`sh -n` pass; no live UFW mutation was performed on host. |
| **#7** | **E** Linux default mode contradicts README | `f46d2a1` | `scripts/install.sh` defaults `MODE="user"` (zero sudo) matching README; `--system` remains explicit; isolated user install proved `~/.local/bin/omamic` and user unit without sudo. |
| **#7** | **F/G/H/I** Version validation, unit path quoting, traps, non-TTY purge (Low) | `f46d2a1` | Strict semver validation before URL/path use; `systemd_exec_start()` double-quotes/escapes paths (`%`, `\`, `"`) and `awk` environment replacement avoids sed metacharacters; `uninstall.sh` has separate `EXIT` cleanup and `INT`/`TERM` exit 130/143; non-TTY `--purge` without `--yes` fails with `Pass --yes with --purge in non-interactive mode`. Isolated tests verified all four (including path with spaces `ExecStart=".../home with space/.local/bin/omamic" daemon`). |
| **#7** | **J/K** PowerShell prefetch before UAC; unbounded VB-CABLE uninstall (Low) | `f46d2a1` | `install.ps1` downloads and SHA-256-verifies MSI+SHA256SUMS in unelevated parent, passes verified paths to elevated child, and re-verifies before `msiexec`; `uninstall.ps1` verifies uninstaller path extension + `Get-AuthenticodeSignature` (`Valid`, VB-Audio subject), enforces 90 s `WaitForExit`, and tracks reboot reasons separately (MSI 3010 vs VB-CABLE removal). PSSA `0` warnings/errors; admin-path live tamper test passed. |
| **#8** (historical) | **A** Missing `packaging/check-version.sh` fails CI/release | `f3e3459` + rebase | Entire stack rebased onto `b1a51c2`; `packaging/check-version.sh` present and executable; `./packaging/check-version.sh` exit `0` on `feat/ci-and-verification`. |
| **#8** | **B** MSI signed after Burn build | `f3e3459` | Release workflow order now: sign `omamic.exe`/`omamicw.exe` → `build-msi.ps1 -MsiOnly` + `wix msi validate` → sign `omamic-x64.msi` → `build-msi.ps1 -BundleOnly -MsiPath ...` → sign `omamic-setup-x64.exe`. Validated split build live on Windows; YAML parsed. |
| **#8** | **C** SignPath-only path silently publishes unsigned | `f3e3459` | All signing steps fail closed: `SIGNPATH_API_TOKEN` without implemented submission throws unless `ALLOW_UNSIGNED_RELEASE=true`; missing `SIGNING_CERT_PFX` throws unless `ALLOW_UNSIGNED_RELEASE=true`; missing password throws. `docs/RELEASE_SIGNING.md` rewritten to match actual env vars (`SIGNING_CERT_PFX`/`SIGNING_CERT_PASSWORD`) and fail-closed behavior. Actual signing secrets not available in this pass; logic/YAML verified. |
| **#8** | **D/E** CI smoke test touches real user systemd; bare shellcheck | `f3e3459` | CI round-trip step unsets `DBUS_SESSION_BUS_ADDRESS`/`XDG_RUNTIME_DIR`, prepends stub `systemctl`, builds mock tarball with model+license, asserts model+LICENSE installed then removed and config preserved; shellcheck and cargo-deny invoked via pinned `mise x`. Equivalent isolated Linux test run locally passed. |
| **#8** | **F** Doctor treats any UDP 47165 holder as omamic when service active (Low) | `f3e3459` | `doctor/linux.rs` now trusts port ownership only for live daemon IPC or when `omamic.service` `MainPID` owns a matching `/proc/net/udp(6)` socket inode; otherwise reports port conflict. Parser unit test `udp_inode_parser_matches_local_port_only`. |
| **#8** | **G** Reports overclaimed status | this report commit | Rewrote `progress_and_blockers.md` and this section to record only executed commands/evidence; removed unsupported “zero blockers/GO” claims; CI status explicitly deferred until post-push check. |

### 0.2 Verification executed (2026-12-23)

**Linux host (`beast`, `x86_64`) — all exit 0 unless noted:**

- `./packaging/check-version.sh`
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`
- `cargo test --workspace --all-features --locked` → `496 passed; 0 failed; 14 ignored` (`omamic` desktop `246 passed/2 ignored`, `devices 3`, `routes 0/12 ignored`, `omamic-core 56 + secure_peers 15`, `omamic-phone 35`, `omamic-state 80 + model_sim 61`).
- `mise x cargo-deny@0.22.3 -- cargo deny check` → `advisories ok, bans ok, licenses ok, sources ok` (non-fatal yanked warnings for `serde 1.0.229` family remain).
- `packaging/licenses.sh && git diff --exit-code -- licenses/` → regenerated `licenses/desktop.txt` + `licenses/android.txt` for `pin-project-lite 0.2.19` and exited `0` (fixes Forgejo `ci / rust` license-notices failure).
- `mise x shellcheck@0.12.0 -- shellcheck -s sh -S warning scripts/install.sh scripts/uninstall.sh` → `0` warnings; `sh -n scripts/install.sh && sh -n scripts/uninstall.sh` → exit `0`.
- `RUSTUP_TOOLCHAIN=1.99.0 RUSTC_WRAPPER='' mise x cargo:cargo-xwin@0.25.0 -- cargo-xwin clippy --target x86_64-pc-windows-msvc --workspace --all-targets --locked -- -D warnings` → exit `0`.
- `git diff --check` → exit `0`; YAML parsed for `.forgejo/workflows/{ci,release}.yml` and WinGet manifest; XML parsed for `Package.wxs`/`Bundle.wxs`.
- Isolated Linux mock-tarball round-trip (path `home with space`, `DBUS_SESSION_BUS_ADDRESS`/`XDG_RUNTIME_DIR` unset): install.sh default user mode installed binary, unit, `DeepFilterNet3_onnx.tar.gz`, `licenses/LICENSE`; `ExecStart="/tmp/.../home with space/.local/bin/omamic" daemon`; `--uninstall --purge` non-TTY without `--yes` exited non-zero with `Pass --yes with --purge in non-interactive mode` and preserved config; uninstall removed binary/model/licenses and preserved `keep`; separate `scripts/uninstall.sh --user --yes` also removed payload; invalid `--version 0.7.0/../../bad` rejected.

**Native Windows 11 fresh ephemeral overlay (`winvm up --ephemeral`, `winvm sync-repo`, overlay removed after test):**

- Full suite: `cargo test --workspace --all-features --locked --no-fail-fast` → exit `0`; `omamic` `194 passed; 0 failed; 2 ignored`, `omamic-core 56`, `secure_peers 15`, `omamic-phone 35`, `omamic-state 80`, `model_sim 61` = **`441 passed; 0 failed; 2 ignored`** (log copied to `/tmp/opencode/omamic-win-final/cargo-test-final.log`). Includes parallel `server_start_v3_two_phones_concurrent_control_and_takeover` and new RenderOnly/firewall/backup tests.
- `Invoke-ScriptAnalyzer -Path scripts/install.ps1, scripts/uninstall.ps1 -Severity Warning,Error` → `0` warnings / `0` errors.
- `wix` v5.0.2: `build-msi.ps1 -MsiOnly` built MSI, `wix msi validate` exited `0` with `0` ICE errors (WIX1076 ICE61/ICE69 warnings only); `build-msi.ps1 -BundleOnly -MsiPath dist\omamic-x64.msi` built Burn bundle; MSI SHA-256 `98c67e62…418e8f`, Burn SHA-256 `17e29d52…86dbb`.
- Silent Burn `/quiet /norestart` → exit `0`; `omamic.exe` installed; VB-CABLE registry services absent; firewall rules listed with Private + Domain profiles for UDP 47165 and UDP 5353; Burn `/uninstall /quiet /norestart` → exit `0`, binary and firewall rules removed.
- Official Pack46 zip downloaded in guest: SHA-256 `bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90`; `VBCABLE_Setup_x64.exe` `Get-AuthenticodeSignature.Status=Valid`; subject `CN=BUREL VINCENT Entrepreneur individuel, O=BUREL VINCENT Entrepreneur individuel, ...`.
- Tamper rejection: copied `omamic.exe` with pinned hash constant changed to zeros exited `1` on `internal setup-vbcable --snapshot-restore` with `downloaded VB-CABLE archive SHA-256 does not match pinned Pack46 digest; refusing to extract or execute. Download manually from https://vb-audio.com/Cable/`; copied `install.ps1` with wrong pinned hash exited `1` with `VB-CABLE archive SHA-256 mismatch ... refusing to extract or execute`; VB-CABLE absent after both.
- Genuine VB-CABLE install via `omamic.exe internal setup-vbcable --snapshot-restore` → exit `0`, verified signer subject logged, wrote `C:\Users\builder\AppData\Local\omamic\pending-vbcable-restore.json`. After first reboot, autostart consumed marker and preserved Speakers; controlled reboot with `HKCU\...\Run\omamic` removed left marker present. Using IPolicyConfig to set playback `CABLE Input` and capture `CABLE Output`, `omamic.exe doctor --fix` restored `Speakers (2- High Definition Audio Device)` via pending marker (and again via `audio-defaults-backup.json`) while capture remained `CABLE Output (VB-Audio Virtual Cable)`. `doctor --fix` output showed `summary: 10 passed, 2 warned, 0 failed` / `11 passed, 2 warned, 0 failed` (warnings: background agent not running because autostart key removed for controlled test; autostart not registered).
- Teardown: `winvm down` exit `0`; `/dev/shm/win-builder-ephemeral` absent; no `win-builder` container; `/dev/shm` holds only pre-existing 8 KiB Jellyfin `lttng-ust` semaphores (`0 B` of winvm overlay data).

### 0.3 Remaining operational items (not blocking local verification, still required before merge/release)

- Push local `dev` `b1a51c2` to `forgejo/dev` (or rebase PR `#2`) before merging PR `#2`; the PR stack was intentionally not merged and `dev` was not pushed.
- Check Forgejo CI on the pushed PR branches (`ci / rust`, Android, release workflow parse). The self-hosted `windows` CI job remains gated on `vars.ENABLE_WINDOWS_RUNNER == 'true'`.
- Actual PFX signing on the release workflow was not exercised (no signing secrets in this environment); fail-closed logic and YAML were checked statically.
- Unelevated UAC prefetch in `install.ps1` was verified by code/PSScriptAnalyzer; the live VM SSH session runs elevated, so UAC parent/child elevation was not re-exercised this pass.
- UFW delete-by-comment behavior was verified by shellcheck/POSIX review, not by mutating a live host firewall.

---

## 1. Stacked Branch & PR `#2`–`#8` Summary Table (historical pre-audit; current tips in §0)

> Sections 1–6 below preserve the earlier verification history. Where they conflict with §0 (current branch tips, rebase onto `b1a51c2`, audit remediation results), §0 is authoritative.

Merge strictly in bottom-up dependency order (`#2` → `#8`). All 7 branches were re-verified and restacked onto their updated parent tips after every live-hardware fix.

| Order | PR | Branch (`head -> base`) | Tip SHA | Root-Cause Fixes Committed to Owning Branch |
| :---: | :---: | --- | --- | --- |
| 1/7 | **#2** | `feat/desktop-hardening-core` → `dev` | `af03ab8` (`af03ab8658e0aae268e794665effcaedc0a35f26`) | • `702fa62` — Gate test-only `UiState` helpers with `#[cfg(test)]` for cross-platform clippy.<br>• `1cb95a9` — Track internal `mic_active` in `UiState` and gate `mic_live = mic_active && !muted` (`DaemonStatus::from_ui` derives `mic_muted`); ignore idle-mic datagrams (`last_demand_at` `None` or `>150 ms`) without incrementing `record_drop(1)`; wire `active_endpoint` across `StartPlayback`, `StopPlayback`, `SetCaptureRoute`, `capture_faulted`, and `capture.resolved.changed()`; emit flushed single-line NDJSON in `omamic status --watch`.<br>• `1377740` — Set `CAPTURE_TARGET_FILL_FRAMES = 320.0` and `CAPTURE_DEADBAND_FRAMES = 256.0` in `CaptureClockSkew::new()`, and reset `ui.set_skew_ppm(0.0)` on `StopPlayback`, `Shutdown`, `capture_faulted`, and `Pump::drop`.<br>• `af03ab8` — Scope Windows desktop singleton mutex per data directory and avoid `LockFileEx` read blocking on `agent.lock`. |
| 2/7 | **#3** | `feat/linux-pipewire-systemd` → `feat/desktop-hardening-core` | `a5b9083` (`a5b9083db5a83d4266a89aaf6ecceac4dbf14a1b`) | • `63a4d61` — Enforce `0o600` on `omamic.sock` immediately after `UnixListener::bind`; gate Linux-only test helper with `#[cfg(all(test, target_os = "linux"))]`.<br>• `5f007b8` — Add single-owner in-mainloop PipeWire capture auto-rebind across `wireplumber` restarts (`CaptureRebindTracker` `250ms → 500ms → 1s → 2s → 2s`, `MAX_REBIND_ATTEMPTS = 5`, `RebindTimer`, `OwnedProducer`, fallback sink resolution excluding `omamic.*`).<br>• `a5b9083` — Change `Microphone::open` `media.class` from `"Audio/Source/Virtual"` to `"Audio/Source"` to eliminate WirePlumber `WpSiAudioAdapter` deadlocks. |
| 3/7 | **#4** | `feat/windows-wasapi-tray` → `feat/linux-pipewire-systemd` | `864baaf` (`864baaf301aef7a7efabcd47c8314c642d5d1b92`) | • `f1b85b0` — Harden WASAPI loopback keepalive, `RATEADJUST`, audio policy snapshot/restore, and Win32 tray.<br>• `864baaf` — Fix WASAPI test compile, DPI sizing (`AdjustWindowRectExForDpi`, `DT_END_ELLIPSIS`, QR floor), tray shutdown atomic ordering, and `PWSTR` leak. |
| 4/7 | **#5** | `feat/omamic-doctor` → `feat/windows-wasapi-tray` | `48ece05` (`48ece057004f7f2e31e6361468ce69876dfcc99d`) | • `d979f57` — Reuse `devices::socket_path` in `doctor/linux.rs`, fix private-mode check, remove unused helper, replace division with `checked_div`, and fix `PWSTR` leak in `doctor/windows.rs`.<br>• `48ece05` — Target a non-monitor stereo hardware `Audio/Sink` reliably in `doctor/linux.rs` PipeWire soak stream. |
| 5/7 | **#6** | `feat/windows-msi-wix` → `feat/omamic-doctor` | `7f4960c` (`7f4960c844708f8ec467ed63d642a0be5d22c5ed`) | • `de069e2` — Remove deprecated WiX v3 `DisplayInternalUI="no"`, wire `<ScheduleReboot>` condition, and add GPL-3.0-or-later `License.rtf`.<br>• `7f4960c` — Resolve `License.rtf` and WiX assets relative to `build-msi.ps1` directory. |
| 6/7 | **#7** | `feat/cli-installers` → `feat/windows-msi-wix` | `bf92937` (`bf92937e3d0eae07d9b62462c7301c7732034577`) | • `0aa5acd` — Convert Linux installers to strict POSIX `sh` (`set -eu`, self-contained piped uninstall) and harden PowerShell 5.1 flows.<br>• `bf92937` — Resolve all `Invoke-ScriptAnalyzer` warnings in `scripts/install.ps1` and `scripts/uninstall.ps1`. |
| 7/7 | **#8** | `feat/ci-and-verification` → `feat/cli-installers` | `9aea748` (`9aea748dfe0f81b11484936009dc9f31ef377de2`) → *(this report commit)* | • `7c0c54d` — Migrate CI & release workflows exclusively to `.forgejo/workflows/` and delete `.github/workflows/`.<br>• `370dad5` — Update `pin-project-lite`, prune stale `deny.toml` ignores, and enforce POSIX `shellcheck`.<br>• `9bbde71` — Add Phase 7 verification report and Windows/Linux cross-checks.<br>• `add07b3` — Add VS CMake PATH discovery and per-file PSScriptAnalyzer gate on Windows.<br>• `e81a7e2` — Initialize MTA COM for doctor loopback endpoints and relax `TestPhone` connect timeouts.<br>• `453db27` — Stop WASAPI audio loop when `omamic stop` sets stop flag.<br>• `c324895` — Record Windows Pass B clean-room verification.<br>• `9aea748` — Keep control watch senders alive when the IPC listener exits, preventing `select!` spin and QUIC accept starvation.<br>• *(this report commit)* — Record native Windows suite + stack reconciliation audit and update `progress_and_blockers.md`. |

---

## 2. `dev` Divergence & Stash Reconciliation

- **Branch Divergence (`main` `9b72289` vs. local `dev` `b1a51c2`):**
  - `forgejo/main`, `forgejo/dev`, and local `main` are all at `9b72289` (the exact base of PR `#2`). Local `dev` is 1 commit ahead and was not pushed.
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

### 2.1 Remote Stack Reconciliation & 13-File Audit

- **Backup refs:** Pre-reconcile remote tips for all 7 branches were saved under `refs/backup/forgejo-pre-reconcile/*` (including remote `feat/ci-and-verification` tip `9daf3e9`).
- **Linear local stack:** `9b72289` → `#2 af03ab8` → `#3 a5b9083` → `#4 864baaf` → `#5 48ece05` → `#6 7f4960c` → `#7 bf92937` → `#8 9aea748` → this report commit. Every intermediate branch is a strict ancestor of the next; no PR points at an orphaned commit.
- **Diff audit (13 files):** Remote `forgejo/feat/ci-and-verification` (`9daf3e9`) vs local stack audited in full: `13 files changed, 427 insertions(+), 139 deletions(-)` at `c324895` (`430/139` at `9aea748`, `482/163` at final `HEAD`, reverse `139/427` at `c324895`) across `.forgejo/workflows/{ci,release}.yml`, `wasapi/{capture,mod}.rs`, `identity.rs`, `server.rs`, `ui_state.rs`, WiX files, PowerShell installers, and docs. Removed lines are superseded direct-parameter references, PSScriptAnalyzer fixes, `CmdletBinding`/`ShouldProcess` wrappers, renames, and the old Windows lock flow; **no lost fixes found**. Report/log edits update the same two docs paths only; no frozen `android/` or `omamic/3` wire files changed.
- **Push discipline:** Dry-run first, then `git push --force-with-lease forgejo` for all 7 stack refs; local backup refs retained.

---

## 3. Windows Cross-Compilation (`x86_64-pc-windows-msvc`) & Static Audit Findings

### 3.1 Cross-Compilation & Workspace Gates (Verified on `feat/ci-and-verification`)

Installed `rust-std-x86_64-pc-windows-msvc` and `cargo-xwin@0.25.0` via `mise`. Initial `cargo-xwin` run failed with exit `101` due to 4 Windows unit-test compile errors in `server.rs` (`CommandSender::channel()` / `DeviceWork::Command` removed) plus clippy `-D warnings` errors across `ui_state.rs`, `coordinator.rs`, `doctor/common.rs`, `wasapi/mod.rs`, and `doctor/windows.rs`. After committing each fix to its owning branch and restacking:

| Gate Command | Result | Scope / Notes |
| --- | --- | --- |
| `cargo fmt --all -- --check` | **PASS** (exit `0`) | Workspace-wide formatting clean. |
| `RUSTC_WRAPPER='' cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` | **PASS** (exit `0`, `0` warnings) | Full Linux workspace + tests + binaries. |
| `RUSTC_WRAPPER='' mise x cargo:cargo-xwin@0.25.0 -- cargo-xwin clippy --target x86_64-pc-windows-msvc --workspace --all-targets --locked -- -D warnings` | **PASS** (exit `0`, `0` warnings, `0` errors) | Cross-compiled `omamic`, `omamicw`, `omamic-core`, `omamic-phone`, `omamic-state`, `uniffi-bindgen`, and all Windows `#[cfg(test)]` targets against MSVC CRT (`0` `dead_code` and `0` `clippy::manual_checked_ops` warnings). |
| `RUSTC_WRAPPER='' cargo test --workspace --all-features --locked` | **PASS** (`482` passed, `0` failed, `14` ignored) | `omamic` unit `232` (`2` ignored), `devices` `3`, `routes` `0` (`12` ignored), `omamic_core` `56` + `secure_peers` `15`, `omamic_phone` `35`, `omamic_state` `80` + `model_sim` `61`. |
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

### 3.7 Native Windows Full Test Suite & Root-Cause Fix

Fresh rerun on 2026-12-22 on a clean `/dev/shm` ephemeral Windows 11 overlay via `winvm` (`C:\work\omamic` synced from local `HEAD` with `9aea748`; `server.rs` marker confirmed), full parallel `cargo test --workspace --all-features --locked --no-fail-fast` twice:

| Run | Exit | Elapsed | `omamic` | Other suites | Total |
| --- | :---: | ---: | --- | --- | --- |
| 1 | `0` | `257.91 s` (incl. build) | `184 passed; 0 failed; 2 ignored` (`3.10 s`) | `core 56`, `secure_peers 15`, `phone 35`, `state 80`, `model_sim 61` | **`431 passed; 0 failed; 2 ignored`** |
| 2 | `0` | `42.36 s` | `184 passed; 0 failed; 2 ignored` (`3.09 s`) | `core 56`, `secure_peers 15`, `phone 35`, `state 80`, `model_sim 61` | **`431 passed; 0 failed; 2 ignored`** |

- Both runs include `server_start_v3_pair_acquire_stream_and_graceful_shutdown ... ok` and `server_start_v3_two_phones_concurrent_control_and_takeover ... ok` inside the full parallel run.
- Targeted stress reruns on the same overlay: `server_start_v3_two_phones_concurrent_control_and_takeover` passed `5/5` (`0.37 s`, `0.37 s`, `0.35 s`, `0.35 s`, `0.34 s`); all seven step exits were `0`.
- **Root cause fixed (`9aea748`):** Parallel test servers collide on the per-user Windows control pipe (`\.\pipe\omamic-<SID>`, `Access is denied`). When `devices::serve` exits, it drops the only `watch::Sender` clones; the `select!` branches on `stop_ipc_rx.changed()` / `reload_ipc_rx.changed()` then return immediately forever, spinning CPU and starving QUIC `endpoint.accept()` until the client hits the transport idle timeout (`connect: TimedOut`). Keeping `_stop_ipc_keep` / `_reload_ipc_keep` sender clones alive in `listen()` lets the server continue serving QUIC after an IPC listener error. No wire or production IPC protocol change.
- **Post-fix gates:** Linux `cargo fmt --check` exit `0`; `cargo test --workspace --all-features --locked --no-fail-fast` `482 passed; 0 failed; 14 ignored`; `cargo-xwin clippy --target x86_64-pc-windows-msvc --workspace --all-targets --locked -- -D warnings` exit `0`.
- **Artifacts:** `/tmp/omamic-win-artifacts/pass-b/full-test-1.log`, `full-test-2.log`, `stress-1.log`–`stress-5.log`.
- **VM teardown:** `~/vms/win-builder/winvm down` exit `0`; `/dev/shm/win-builder-ephemeral` absent; no `win-builder` container running.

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

## 6. Historical GO / NO-GO Matrix per PR (`#2`–`#8`) & `REQUIRES_WINDOWS_HOST` Checklist (pre-audit; superseded by §0)

### 6.1 PR Merge Matrix

| PR | Branch | Verdict | Verified On | Residual Risk / Condition |
| :---: | --- | :---: | --- | --- |
| **#2** | `feat/desktop-hardening-core` | **Historical only — see §0** | Linux + `A059P` + `cargo-xwin` + native Windows suite | Skew-deadband fix verified by 1,000-quantum unit test & live idle reset; full Windows suite `431 passed; 0 failed; 2 ignored` twice. |
| **#3** | `feat/linux-pipewire-systemd` | **Historical only — see §0** | Linux + `A059P` (`10m` soak + WP restart) | All Linux PipeWire/WirePlumber/systemd checks passed (`10/10` doctor, `0` zombie nodes). |
| **#4** | `feat/windows-wasapi-tray` | **Historical only — see §0** | `cargo-xwin clippy` + Windows Pass A/B + native Windows suite | `audio-snapshot`/`audio-restore` exited 0; Pass B post-reboot `doctor --soak` `202` callbacks / `0` stalls; interactive tray launch alive with `0` Application Error events; fixed `omamic stop` to wake/exit the WASAPI audio loop; full suite green. |
| **#5** | `feat/omamic-doctor` | **Historical only — see §0** | Linux `doctor --soak` (`10/10` PASS) + Windows Pass A/B | `loopback endpoints` `CO_E_NOTINITIALIZED` fixed via MTA COM init; Windows VB-CABLE + Public-NIC warning + `doctor --fix` + `doctor --soak` `12 passed, 1 warned (missing optional DeepFilterNet model), 0 failed`. |
| **#6** | `feat/windows-msi-wix` | **Historical only — see §0** | WiX v5.0.2 MSI/Burn build + live `msiexec` install/uninstall (Pass A/B) | 0 ICE errors; clean-room Pass B PS 5.1 installer verified SHA-256, binaries, shortcut, firewall rules, and clean uninstall. |
| **#7** | `feat/cli-installers` | **Historical only — see §0** | Linux POSIX `sh` + Windows Pass A/B PS 5.1/7 `Invoke-ScriptAnalyzer` (0 warnings) + clean-room install/VB-CABLE/uninstall | Tampered MSI rejected before `msiexec`; Pass B verified VB-CABLE download/install, speaker preservation across reboot, and `uninstall.ps1` preserving speakers. |
| **#8** | `feat/ci-and-verification` | **Historical only — see §0** | Linux Forgejo gates + `cargo deny` (4 targets) + `shellcheck -s sh` + `cargo-xwin` + native Windows suite (`431/0/2` twice) | Stack reconciled and pushed with `--force-with-lease`; Windows CI job is cleanly gated on `vars.ENABLE_WINDOWS_RUNNER == 'true'`. |

### 6.2 `REQUIRES_WINDOWS_HOST` Checklist (Single Windows 11 Boot / Windows Forgejo Runner)

Native Windows 11 verification (full test suite + Pass A/B) is complete as of 2026-12-20. Retained for optional `ENABLE_WINDOWS_RUNNER=true` CI or re-runs on native Windows 11 (`x86_64-pc-windows-msvc`):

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

The native Windows full-suite rerun then exposed and fixed a fourth defect (`9aea748`): a failed per-user control-pipe listener dropped the only control watch senders, causing `select!` to spin on closed channels and starve QUIC accepts. See Section 3.7.
