# Desktop Hardening — Progress & Blockers

## Current Status (2026-12-23)

Stacked PR audit remediation is complete on the seven owning branches and the stack is rebased onto local `dev` `b1a51c2`. Local Linux gates and native Windows 11 ephemeral-overlay verification passed; **PR `#2`–`#8` are not merged** and Forgejo CI must be green on the pushed branches before merge.

| Phase | Scope | Branch | Current Tip / Fix Commit | Status |
| --- | --- | --- | --- | --- |
| 0 | Audit baseline & safety backup refs | `dev` (`b1a51c2`) | local `dev` ahead of `forgejo/dev` (`9b72289`) | Local base ready; `forgejo/dev` still at `9b72289` |
| 1 | Desktop core | `feat/desktop-hardening-core` | `0894610` (audit fix `135523a`) | Fixes landed; local gates pass |
| 2 | Linux PipeWire/systemd/packaging | `feat/linux-pipewire-systemd` | `cb1e721` | Fixes landed; local gates pass |
| 3 | Windows WASAPI/audio policy/tray | `feat/windows-wasapi-tray` | `0d33c23` | Fixes landed; `cargo-xwin` + native Windows tests pass |
| 4 | Cross-platform doctor | `feat/omamic-doctor` | `bcb1d08` | Fixes landed; native Windows `doctor --fix` live proof passed |
| 5 | Windows WiX MSI/Burn | `feat/windows-msi-wix` | `f6102ea` | Fixes landed; live split build + `wix msi validate` + silent Burn proof passed |
| 6 | CLI installers | `feat/cli-installers` | `f46d2a1` | Fixes landed; Linux round-trip + PSScriptAnalyzer (`0` warnings/errors) + Windows tamper proof passed |
| 7 | Forgejo CI/release workflows & reports | `feat/ci-and-verification` | `f3e3459` + report commit | Fixes landed; local gates + native Windows suite pass; Forgejo CI pending post-push |

## What Was Verified (2026-12-23)

- **Linux:** `./packaging/check-version.sh` exit `0`; `cargo fmt --all -- --check` exit `0`; `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` exit `0`; `cargo test --workspace --all-features --locked` → **`496 passed; 0 failed; 14 ignored`**; `mise x cargo-deny@0.22.3 -- cargo deny check` → advisories/bans/licenses/sources ok (non-fatal `serde` yanked warnings); `mise x shellcheck@0.12.0 -- shellcheck -s sh -S warning scripts/install.sh scripts/uninstall.sh` exit `0`; `sh -n` both scripts exit `0`; `cargo-xwin clippy --target x86_64-pc-windows-msvc --workspace --all-targets --locked -- -D warnings` exit `0`; `git diff --check` exit `0`.
- **Isolated Linux installer round-trip:** mock tarball with binary, user unit, `DeepFilterNet3_onnx.tar.gz`, and `share/licenses/omamic/LICENSE`; default `--user` install wrote binary/unit/model/license under a path containing spaces and rendered `ExecStart=".../home with space/.local/bin/omamic" daemon`; non-TTY `--purge` without `--yes` refused with `Pass --yes with --purge in non-interactive mode` and preserved config; uninstall removed binary/model/license and preserved config; invalid `--version` rejected.
- **Native Windows 11 fresh ephemeral overlay (`winvm up --ephemeral` → `winvm down`):**
  - Full `cargo test --workspace --all-features --locked --no-fail-fast` → exit `0` (`omamic` `194 passed; 0 failed; 2 ignored`; total **`441 passed; 0 failed; 2 ignored`**).
  - `Invoke-ScriptAnalyzer` on `scripts/install.ps1`, `scripts/uninstall.ps1` → `0` warnings / `0` errors.
  - `build-msi.ps1 -MsiOnly` → real `wix msi validate` exit `0` with `0` ICE errors (WIX1076 ICE61/ICE69 warnings); `build-msi.ps1 -BundleOnly -MsiPath dist\omamic-x64.msi` → `omamic-setup-x64.exe`; MSI SHA-256 `98c67e62…418e8f`, Burn SHA-256 `17e29d52…86dbb`.
  - Silent Burn `/quiet /norestart` exit `0`: omamic installed, VB-CABLE absent, firewall rules present for Private + Domain (UDP 47165 & 5353); Burn uninstall exit `0` and removed binary/rules.
  - Official Pack46 zip SHA-256 `bc44e897…b6eb90` + `VBCABLE_Setup_x64.exe` Authenticode `Valid` subject `CN=BUREL VINCENT Entrepreneur individuel, O=BUREL VINCENT Entrepreneur individuel, ...` confirmed in guest.
  - Wrong-pinned-hash tamper tests: patched Rust `omamic.exe internal setup-vbcable` exit `1` (no VB-CABLE install) and patched `install.ps1` exit `1` (no VB-CABLE install), both refusing before extraction/execution with manual VB-Audio URL.
  - Genuine VB-CABLE install wrote `%LOCALAPPDATA%\omamic\pending-vbcable-restore.json`; controlled reboot preserved marker; hijacked `CABLE Input` playback + `CABLE Output` capture; `omamic.exe doctor --fix` restored `Speakers (2- High Definition Audio Device)` from both pending marker and backup file while leaving `CABLE Output` as capture default.
  - `winvm down` exit `0`; `/dev/shm/win-builder-ephemeral` absent; no container; `/dev/shm` has only pre-existing 8 KiB Jellyfin `lttng-ust` semaphores (`0 B` winvm overlay).

## Remaining Operational Items (not local-gate blockers)

1. Push local `dev` `b1a51c2` to `forgejo/dev` (or rebase PR `#2`) before merging PR `#2`; `forgejo/dev` and `forgejo/main` were not pushed.
2. Confirm Forgejo CI (`ci / rust`, Android, YAML) is green on all seven pushed PR branches before merging; Windows CI job remains gated on `vars.ENABLE_WINDOWS_RUNNER == 'true'`.
3. Production Windows signing still requires repository secrets `SIGNING_CERT_PFX` / `SIGNING_CERT_PASSWORD`; `SIGNPATH_API_TOKEN` is fail-closed unless `ALLOW_UNSIGNED_RELEASE=true` is deliberately set.
4. UFW live rule deletion and UAC unelevated-prefetch flow were not mutated/exercised live in this pass (code + shellcheck/PSScriptAnalyzer + non-UFW/admin paths verified).

## Mapping

See `docs/reports/phase-7-pre-merge-verification.md` §0 for the finding-by-finding closure table and command evidence against the stack audit (`pr-stack-audit-2-8.md`).
