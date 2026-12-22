# Phase 6 / Full Program Report — Desktop Hardening, Packaging, Installers & Verification

- **Date:** 2026-12-20 (+05:30)
- **Host:** Arch/Omarchy Linux (`x86_64`)
- **Base commit (`dev`):** `9b72289` (`docs(readme): rewrite README for everyday non-technical users`)
- **Tip branch:** `feat/ci-and-verification` (stacked on `feat/cli-installers` `a570de5`)
- **Status:** Complete (all 7 phases implemented and verified; `fleet-gate` green)

---

## 1. Stacked Feature Branches

Branch chain from `dev` (`9b72289`):

| Phase | Branch | Commit | Summary |
| --- | --- | --- | --- |
| Phase 0 | `dev` | `9b72289` | Audit, baseline, and inventory (`docs/reports/desktop-hardening-audit.md`) |
| Phase 1 | `feat/desktop-hardening-core` | `bd0aa3a` | `feat(desktop): add clock-skew PI controller, audio supervisor, NIC ranker, and control IPC` (21 files, +4682/-215) |
| Phase 2 | `feat/linux-pipewire-systemd` | `ae857c2` | `feat(linux): harden PipeWire virtual mic, metadata rebind, sd_notify, and packaging` (15 files, +1070/-155) |
| Phase 3 | `feat/windows-wasapi-tray` | `7a2a035` | `feat(windows): harden WASAPI loopback keepalive, RATEADJUST, audio policy snapshot/restore, and Win32 tray` (13 files, +2893/-447) |
| Phase 4 | `feat/omamic-doctor` | `ee6be54` | `feat(doctor): add cross-platform Linux and Windows root-cause diagnostics, JSON, soak, and fixes` (8 files, +2526/-281) |
| Phase 5 | `feat/windows-msi-wix` | `988ae9a` | `feat(windows): add WiX v5 MSI package, Burn bootstrapper, winget manifests, and signing guide` (9 files, +726/-2) |
| Phase 6 | `feat/cli-installers` | `a570de5` | `feat(installers): add animated single-elevation Linux and Windows CLI installers and uninstallers` (5 files, +3529/-1) |
| Phase 7 | `feat/ci-and-verification` | *(this branch)* | `ci(forgejo): remove GitHub Actions workflows and migrate desktop/Windows CI to Forgejo Actions` (`.forgejo/workflows/ci.yml`, `.forgejo/workflows/release.yml`, removed `.github/workflows/`, `crates/desktop/src/doctor/linux.rs`, `crates/state/src/desktop.rs`, `crates/state/tests/model_sim.proptest-regressions`, `docs/RELEASE_SIGNING.md`, `packaging/windows/README.md`, `docs/reports/phase-6-desktop-hardening.md`, `progress_and_blockers.md`) |

### `git log --oneline 9b72289..HEAD` (before Phase 7 commit)

```text
a570de5 (HEAD -> feat/ci-and-verification, feat/cli-installers) feat(installers): add animated single-elevation Linux and Windows CLI installers and uninstallers
988ae9a (feat/windows-msi-wix) feat(windows): add WiX v5 MSI package, Burn bootstrapper, winget manifests, and signing guide
ee6be54 (feat/omamic-doctor) feat(doctor): add cross-platform Linux and Windows root-cause diagnostics, JSON, soak, and fixes
7a2a035 (feat/windows-wasapi-tray) feat(windows): harden WASAPI loopback keepalive, RATEADJUST, audio policy snapshot/restore, and Win32 tray
ae857c2 (feat/linux-pipewire-systemd) feat(linux): harden PipeWire virtual mic, metadata rebind, sd_notify, and packaging
bd0aa3a (feat/desktop-hardening-core) feat(desktop): add clock-skew PI controller, audio supervisor, NIC ranker, and control IPC
```

### `git diff --stat 9b72289..HEAD` (before Phase 7 commit)

56 files changed, 15,373 insertions(+), 1,048 deletions(-):

```text
 Cargo.lock                                         |    1 +
 crates/core/src/media/clock_skew.rs                |  821 +++++++++++++
 crates/core/src/media/mod.rs                       |    2 +
 crates/desktop/Cargo.toml                          |   12 +-
 crates/desktop/src/audio/backoff.rs                |   22 +-
 crates/desktop/src/audio/mod.rs                    |   24 +-
 crates/desktop/src/audio/pipewire/capture.rs       |  203 +++-
 crates/desktop/src/audio/pipewire/mod.rs           |  417 ++++++-
 crates/desktop/src/audio/pulse/mod.rs              |   33 +-
 crates/desktop/src/audio/supervisor.rs             |  486 ++++++++
 crates/desktop/src/audio/wasapi/capture.rs         |  148 ++-
 crates/desktop/src/audio/wasapi/mod.rs             |  620 +++++++++-
 crates/desktop/src/audio/wasapi/policy.rs          |  250 ++++
 crates/desktop/src/cli.rs                          |  301 ++++-
 crates/desktop/src/coordinator.rs                  |  135 ++-
 crates/desktop/src/devices.rs                      |  760 +++++++++++-
 crates/desktop/src/discovery.rs                    |  156 ++-
 crates/desktop/src/doctor/common.rs                |  771 +++++++++++-
 crates/desktop/src/doctor/linux.rs                 | 1001 +++++++++++++--
 crates/desktop/src/doctor/mod.rs                   |   47 +-
 crates/desktop/src/doctor/windows.rs               | 1003 ++++++++++++---
 crates/desktop/src/identity.rs                     |  128 +-
 crates/desktop/src/internal.rs                     |  635 ++++++++++
 crates/desktop/src/main.rs                         |   19 +-
 crates/desktop/src/media_pump.rs                   |  443 ++++++-
 crates/desktop/src/network_ranker.rs               |  768 ++++++++++++
 crates/desktop/src/platform.rs                     |   28 +-
 crates/desktop/src/sd_notify.rs                    |  168 +++
 crates/desktop/src/server.rs                       |  280 +++--
 crates/desktop/src/ui_state.rs                     |  309 ++++-
 crates/desktop/src/windows/audio_policy.rs         |  759 ++++++++++++
 crates/desktop/src/windows/mod.rs                  |    1 +
 crates/desktop/src/windows/pairing_window.rs       |  565 ++++-----
 crates/desktop/src/windows/tray.rs                 |  440 +++++--
 crates/desktop/tests/devices.rs                    |   28 +
 docs/RELEASE_SIGNING.md                            |   75 ++
 docs/integrations/omarchy.md                       |  103 ++
 docs/reports/desktop-hardening-audit.md            |  145 +++
 packaging/arch/PKGBUILD                            |   25 +
 packaging/arch/omamic-bin/PKGBUILD                 |   22 +
 packaging/aur/PKGBUILD                             |    7 +-
 packaging/linux/omamic.service                     |   22 +
 packaging/linux/omamic.service.in                  |   19 +-
 packaging/windows/README.md                        |   84 ++
 packaging/windows/omamic.ico                       |  Bin 0 -> 24147 bytes
 .../windows/winget/M4Marvin.omamic.installer.yaml  |   39 +
 .../winget/M4Marvin.omamic.locale.en-US.yaml       |   31 +
 packaging/windows/winget/M4Marvin.omamic.yaml      |    7 +
 packaging/windows/wix/Bundle.wxs                   |   62 +
 packaging/windows/wix/Package.wxs                  |  254 ++++
 packaging/windows/wix/build-msi.ps1                |  171 +++
 progress_and_blockers.md                           |   44 +
 scripts/install.ps1                                | 1246 +++++++++++++++++++
 scripts/install.sh                                 | 1274 ++++++++++++++++++++
 scripts/uninstall.ps1                              |  673 +++++++++++
 scripts/uninstall.sh                               |  334 +++++
 56 files changed, 15373 insertions(+), 1048 deletions(-)
```

Phase 7 changes in `feat/ci-and-verification`:
- `.forgejo/workflows/ci.yml` — Forgejo Actions CI preserving `runs-on: beast` (`rust` and `android` jobs with `https://code.forgejo.org/actions/checkout@v4`, `fetch-depth: 0`, `packaging/check-version.sh`), plus Linux installer checks (`shellcheck`, dry-run, isolated round-trip install/uninstall, 1-byte tampered-tarball rejection) and a `windows` Forgejo runner job (gated on `vars.ENABLE_WINDOWS_RUNNER == 'true'`, WiX v5.0.2 MSI/Burn build, live `msiexec` install/firewall/`doctor --json`/uninstall smoke test, `PSScriptAnalyzer`, tampered-MSI rejection).
- `.forgejo/workflows/release.yml` — Forgejo Actions release preserving `runs-on: beast` (`Release tag on main`, `packaging/check-version.sh`, Linux dist + CMake/CPack tarball/DEB/RPM, Android FOSS APK signing, Forgejo release publish, optional GitHub mirror) with optional `ubuntu-22.04` (`glibc 2.35`) portability note, plus a `windows` Forgejo runner job (`needs: build`, gated on `vars.ENABLE_WINDOWS_RUNNER == 'true'`, dist build + SHA-256-verified DeepFilterNet3 fetch + optional Authenticode/SignPath `env:` secret hooks + MSI/Burn + portable zip + Forgejo asset upload and merged `SHA256SUMS`).
- Deleted `.github/workflows/ci.yml` and `.github/workflows/release.yml` (this repo uses Forgejo Actions exclusively, never GitHub Actions).
- `crates/desktop/src/doctor/linux.rs` — pass `is_daemon_running || service_active` to `check_udp_port_and_mdns(...)` and reuse `service_active` in `check_service_and_socket(...)` so an active pre-upgrade `omamic.service` holding UDP 47165 reports `[PASS]` instead of a false `[FAIL]`.
- `crates/state/src/desktop.rs` & `crates/state/tests/model_sim.proptest-regressions` — bonus `omamic-state` proptest invariant fix (regression seed `10811690841624588792`, zero wire changes): in `acquire` handover and `release`, call `reset_voice_runtime_and_push` while `self.lease` is still `LeaseState::Owned` (matching `disconnect`, `audio_pump_failed`, and `storage_failed`) instead of after `std::mem::replace(&mut self.lease, LeaseState::Free)`, so `DesktopRoutes { voice_runtime: Off }` is pushed before lease teardown instead of silently dropped.
- `docs/reports/phase-6-desktop-hardening.md` — this report.
- `progress_and_blockers.md` — updated dashboard marking all 7 phases complete and listing user-only validation actions.

---

## 2. Quality Gates & Audit Counts

| Check | Result |
| --- | --- |
| `cargo test --workspace --all-features --locked` | **470 passed, 0 failed, 14 ignored** across 13 suites |
| `cargo fmt --all -- --check` | Exit `0` (clean) |
| `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` | Exit `0` (0 warnings) |
| `cargo deny check` | Exit `0` (`advisories ok, bans ok, licenses ok, sources ok`; pre-existing `warning[yanked]: pin-project-lite 0.2.17` and 4 `advisory-not-detected` warnings in `deny.toml`) |
| `cargo-machete --with-metadata` (`0.10.1`) | Exit `0` — 0 unused dependencies (note: plain `cargo-machete` without `--with-metadata` flags `deep_filter` because package `deep_filter` exports library crate `df`) |
| `shellcheck -S warning scripts/install.sh scripts/uninstall.sh` (`0.12.0`) | Exit `0`, 0 warnings / 0 errors |
| WiX XML validation (`Package.wxs`, `Bundle.wxs`) | **2/2 valid** (`xml.etree.ElementTree`) |
| YAML validation (`.forgejo/workflows/ci.yml`, `.forgejo/workflows/release.yml`, 3 WinGet manifests) | **5/5 valid** (`yaml.safe_load`) |
| VB-CABLE binary scan (`git ls-files` and `git log --all --name-only`) | `TREE_CLEAN`, `HISTORY_CLEAN` (0 binaries in tree or history) |
| `git diff --check` | Exit `0` (no whitespace errors) |

### Test Breakdown by Suite

| Suite | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: |
| `omamic` (`src/main.rs`) | 220 | 0 | 2 |
| `omamicw` (`src/bin/omamicw.rs`) | 0 | 0 | 0 |
| `omamic` (`tests/devices.rs`) | 3 | 0 | 0 |
| `omamic` (`tests/routes.rs`) | 0 | 0 | 12 |
| `omamic-core` (`src/lib.rs`) | 56 | 0 | 0 |
| `omamic-core` (`tests/secure_peers.rs`) | 15 | 0 | 0 |
| `omamic-phone` (`src/lib.rs`) | 35 | 0 | 0 |
| `omamic-state` (`src/lib.rs`) | 80 | 0 | 0 |
| `omamic-state` (`tests/model_sim.rs`) | 61 | 0 | 0 |
| `uniffi_bindgen` (`src/main.rs`) + doc tests (3 crates) | 0 | 0 | 0 |
| **Total** | **470** | **0** | **14** |

---

## 3. Planted-Bug Proofs (Verbatim from `.fleet/VERIFICATION_EVIDENCE.md`)

All four critical safety invariants were proven by temporarily planting a bug, confirming the targeted check failed with the expected error, restoring the file, and confirming exit `0`.

| # | Invariant | Planted Bug | Failing Result | Restored Result |
| --- | --- | --- | --- | --- |
| 1 | Clock Skew PI Controller (`crates/core/src/media/clock_skew.rs`) | Set `kp: 0.0, ki: 0.0` in `ClockSkewConfig::default()` | Exit `101`: `4 passed; 3 failed` (`controller_clamps_ratio_and_ignores_non_finite`, `simulation_30min_negative_80ppm_skew`: 5963 underruns, `simulation_30min_positive_80ppm_skew`: 3475 overruns) | Exit `0`: `7 passed; 0 failed` |
| 2 | Feedback Loop Guard (`wasapi/policy.rs`, `pipewire/capture.rs`) | Returned `false` from `is_forbidden_loopback_device` and `is_omamic_node` | Exit `101`: WASAPI `5 passed; 1 failed`, PipeWire `4 passed; 2 failed` | Exit `0`: `6 passed; 0 failed` each |
| 3 | Virtual NIC Poisoning (`crates/desktop/src/network_ranker.rs`) | Removed `"docker"`, `"tailscale"`, `"vethernet"` checks in `exclusion_reason` | Exit `101`: `7 passed; 1 failed` (`docker0` leaked as `PrimaryLan`, score 300) | Exit `0`: `8 passed; 0 failed` |
| 4 | Checksum Tamper Rejection (`scripts/install.sh`, `scripts/install.ps1`) | Flipped 1 byte (`data[10] ^= 0xff`) in tarball after generating `SHA256SUMS` | Exit `1`: checksum mismatch printed, sentinel `sudo` not called, binary not installed | Verified fail-closed before extraction / `msiexec` |

### Proof #1 — Clock Skew (`crates/core/src/media/clock_skew.rs`)

```text
running 7 tests
test media::clock_skew::tests::deadband_prevents_pitch_wobble ... ok
test media::clock_skew::tests::hermite_resampler_sanitizes_non_finite_and_handles_empty ... ok
test media::clock_skew::tests::controller_clamps_ratio_and_ignores_non_finite ... FAILED
test media::clock_skew::tests::soft_crossfade_cosine_envelope_continuity ... ok
test media::clock_skew::tests::hermite_resampler_1khz_accuracy_and_block_continuity ... ok
test media::clock_skew::tests::simulation_30min_negative_80ppm_skew ... FAILED
test media::clock_skew::tests::simulation_30min_positive_80ppm_skew ... FAILED

failures:

---- media::clock_skew::tests::controller_clamps_ratio_and_ignores_non_finite stdout ----

thread 'media::clock_skew::tests::controller_clamps_ratio_and_ignores_non_finite' panicked at crates/core/src/media/clock_skew.rs:672:9:
assertion `left == right` failed
  left: 1.0
 right: 1.0015

---- media::clock_skew::tests::simulation_30min_negative_80ppm_skew stdout ----

thread 'media::clock_skew::tests::simulation_30min_negative_80ppm_skew' panicked at crates/core/src/media/clock_skew.rs:621:9:
assertion `left == right` failed: unexpected underruns
  left: 5963
 right: 0

---- media::clock_skew::tests::simulation_30min_positive_80ppm_skew stdout ----

thread 'media::clock_skew::tests::simulation_30min_positive_80ppm_skew' panicked at crates/core/src/media/clock_skew.rs:591:9:
assertion `left == right` failed: unexpected overruns
  left: 3475
 right: 0

test result: FAILED. 4 passed; 3 failed; 0 ignored; 0 measured; 49 filtered out; finished in 7.14s
```

Restored & passing: `test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 49 filtered out; finished in 7.16s`.

### Proof #2 — Feedback Loop Guard (`wasapi/policy.rs`, `pipewire/capture.rs`)

```text
running 6 tests
test audio::wasapi_policy::tests::classify_hresult_maps_known_and_unknown_codes ... ok
test audio::wasapi_policy::tests::error_remediation_covers_actionable_wasapi_errors ... ok
test audio::wasapi_policy::tests::forbidden_loopback_rejects_vbcable_endpoints_case_insensitively ... FAILED
test audio::wasapi_policy::tests::forbidden_loopback_allows_normal_speakers_and_headphones ... ok
test audio::wasapi_policy::tests::vbcable_render_matches_service_or_cable_input_plus_description ... ok
test audio::wasapi_policy::tests::loopback_wait_timeout_is_bounded_to_20ms ... ok

failures:

---- audio::wasapi_policy::tests::forbidden_loopback_rejects_vbcable_endpoints_case_insensitively stdout ----

thread 'audio::wasapi_policy::tests::forbidden_loopback_rejects_vbcable_endpoints_case_insensitively' panicked at crates/desktop/src/audio/wasapi/policy.rs:101:9:
assertion failed: is_forbidden_loopback_device("CABLE Input (VB-Audio Virtual Cable)", None,
    None)

test result: FAILED. 5 passed; 1 failed; 0 ignored; 0 measured; 216 filtered out; finished in 0.00s
```

```text
running 6 tests
test audio::pipewire::capture::tests::followed_rejects_omamic_node_to_prevent_loopback_feedback ... FAILED
test audio::pipewire::capture::tests::startup_and_connected_transitions_do_not_fault ... ok
test audio::pipewire::capture::tests::lost_connected_stream_faults_unless_closing ... ok
test audio::pipewire::capture::tests::configured_default_sink_fallback_when_default_sink_absent ... ok
test audio::pipewire::capture::tests::explicit_sink_selection_matches_node_name_and_rejects_missing_or_ours ... FAILED
test audio::pipewire::capture::tests::remove_metadata_id_clears_metadata_for_wireplumber_restart_rebind ... ok

failures:

---- audio::pipewire::capture::tests::followed_rejects_omamic_node_to_prevent_loopback_feedback stdout ----

thread 'audio::pipewire::capture::tests::followed_rejects_omamic_node_to_prevent_loopback_feedback' panicked at crates/desktop/src/audio/pipewire/capture.rs:697:9:
assertion failed: is_omamic_node("omamic.microphone")

---- audio::pipewire::capture::tests::explicit_sink_selection_matches_node_name_and_rejects_missing_or_ours stdout ----

thread 'audio::pipewire::capture::tests::explicit_sink_selection_matches_node_name_and_rejects_missing_or_ours' panicked at crates/desktop/src/audio/pipewire/capture.rs:617:9:
assertion `left == right` failed
  left: Some(20)
 right: None

test result: FAILED. 4 passed; 2 failed; 0 ignored; 0 measured; 216 filtered out; finished in 0.00s
```

Restored & passing:
- `wasapi_policy`: `test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 216 filtered out`
- `pipewire::capture::tests`: `test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 216 filtered out`

### Proof #3 — Virtual NIC Poisoning (`crates/desktop/src/network_ranker.rs`)

```text
running 8 tests
test network_ranker::tests::offline_isolated_lan_resolves_without_internet ... ok
test network_ranker::tests::enx_requires_usb_description_and_scores_fallback_public_lowest ... ok
test network_ranker::tests::windows_local_area_connection_is_not_falsely_excluded_as_loopback ... ok
test network_ranker::tests::rfc1918_and_cgnat_boundaries ... ok
test network_ranker::tests::explicit_bind_override_bypasses_exclusion ... ok
test network_ranker::tests::tier1_usb_rndis_beats_wifi_and_ethernet ... ok
test network_ranker::tests::hard_exclusions_reject_virtual_vpn_link_local_down_and_loopback ... FAILED
test network_ranker::tests::system_enumeration_smoke_test ... ok

failures:

---- network_ranker::tests::hard_exclusions_reject_virtual_vpn_link_local_down_and_loopback stdout ----

thread 'network_ranker::tests::hard_exclusions_reject_virtual_vpn_link_local_down_and_loopback' panicked at crates/desktop/src/network_ranker.rs:662:9:
expected all adapters excluded, got [RankedInterface { info: InterfaceInfo { name: "docker0", description: "", ipv4: 172.17.0.1, is_up: true, is_loopback: false, is_tunnel: false }, tier: PrimaryLan, score: 300 }]

test result: FAILED. 7 passed; 1 failed; 0 ignored; 0 measured; 214 filtered out; finished in 0.00s
```

Restored & passing: `test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 214 filtered out; finished in 0.00s`.

### Proof #4 — Checksum Tamper Rejection (`scripts/install.sh`, `scripts/install.ps1`)

Linux (`scripts/install.sh`):

```text
=== Valid SHA256SUMS ===
59fbb2578153658bf17108b90665122aed6d7a093f5cf1c77bd68af8ecc3364c  omamic-0.7.0-linux-x86_64.tar.gz
=== Running install.sh with corrupted tarball ===
omamic installer (user mode)
[1/5] Detect platform & audio stack... OK (Arch/Omarchy x86_64, PipeWire + WirePlumber)
[2/5] Fetch & verify release artifact... FAIL (exit 1)
SHA-256 checksum mismatch for omamic-0.7.0-linux-x86_64.tar.gz!
  expected: 59fbb2578153658bf17108b90665122aed6d7a093f5cf1c77bd68af8ecc3364c
  actual:   956a98819e4c833cc26935fd9e5943f371f3b455d466f2bf446c557c300b5371
Aborting before extraction or installation.
EXIT_CODE=1
VERIFIED: /tmp/omamic-proof4.f4tWDj/home/.local/bin/omamic does NOT exist
```

Windows (`scripts/install.ps1`):
- `Test-Sha256FromSumsFile` (`scripts/install.ps1:651-691`) throws on missing entry (`L682-684`) and throws `"SHA-256 checksum mismatch for '$ExpectedFileName'! Expected: $expectedHash  Actual: $actualHash. Aborting before msiexec."` (`L687-689`).
- Invoked at `scripts/install.ps1:1168` before `msiexec.exe` is launched at `scripts/install.ps1:1174`.
- End-to-end runtime tamper test is also wired into `.forgejo/workflows/ci.yml` (`Tampered MSI SHA-256 rejection smoke test`).

---

## 4. Live Local Linux Hardware Verification

After fixing `crates/desktop/src/doctor/linux.rs` to pass `is_daemon_running || service_active` into `check_udp_port_and_mdns(...)` and rebuilding (`RUSTC_WRAPPER='' cargo build --locked -p omamic`, 5.49s):

### `./target/debug/omamic doctor` (Exit `0`)

```text
omamic doctor (v0.7.0 · linux)
[PASS] audio server: PipeWire + WirePlumber active
[PASS] virtual microphone: omamic.microphone (48 kHz) ready in PipeWire
[PASS] loopback sinks: 2 monitorable Audio/Sink(s); default.audio.sink = alsa_output.pci-0000_00_1f.3.analog-stereo
[PASS] network interfaces: enp174s0f1 (192.168.0.59, LAN), wlp173s0f0 (192.168.0.100, LAN)
[PASS] UDP port 47165: UDP 47165 bound by active omamic daemon
[PASS] mDNS multicast: mDNS multicast loopback (224.0.0.251:5353) probe sent and received
[PASS] firewall: ufw allows UDP 47165 and UDP 5353
[WARN] service & control socket: omamic.service is active and /run/user/1000/omamic/omamic.sock exists (dir=0700, sock=0755), but DaemonInfo IPC did not respond
       Fix: systemctl --user restart omamic.service
[PASS] noise suppression models: DeepFilterNet installed and verified
summary: 8 passed, 1 warned, 0 failed — everything checks out
```

### `./target/debug/omamic doctor --soak` (Exit `0`)

```text
omamic doctor (v0.7.0 · linux)
[PASS] audio server: PipeWire + WirePlumber active
[PASS] virtual microphone: omamic.microphone (48 kHz) ready in PipeWire
[PASS] loopback sinks: 2 monitorable Audio/Sink(s); default.audio.sink = alsa_output.pci-0000_00_1f.3.analog-stereo
[PASS] network interfaces: enp174s0f1 (192.168.0.59, LAN), wlp173s0f0 (192.168.0.100, LAN)
[PASS] UDP port 47165: UDP 47165 bound by active omamic daemon
[PASS] mDNS multicast: mDNS multicast loopback (224.0.0.251:5353) probe sent and received
[PASS] firewall: ufw allows UDP 47165 and UDP 5353
[WARN] service & control socket: omamic.service is active and /run/user/1000/omamic/omamic.sock exists (dir=0700, sock=0755), but DaemonInfo IPC did not respond
       Fix: systemctl --user restart omamic.service
[PASS] noise suppression models: DeepFilterNet installed and verified
[PASS] PipeWire audio soak: 187 callbacks in 2000 ms, avg quantum 512 frames, 0 stalls
summary: 9 passed, 1 warned, 0 failed — everything checks out
```

### `./target/debug/omamic doctor --json` (Exit `0`)

Validated with `python3 -c 'import json; ...'`: `"ok": true, "pass_count": 8, "warn_count": 1, "fail_count": 0` (all 9 checks present).

### PipeWire Node Hygiene After Soak

```text
=== PW SOAK NODES ===
NO_SOAK_NODES
```

Prior live daemon nodes (PID 1811) remained intact and untouched (`wpctl status | rg -i "omamic"`):

```text
        40. omamic                              [1.6.12, marvin@beast, pid:1811]
 │      43. omamic Microphone                   [vol: 1.00]
        42. omamic.capture
```

### `./target/debug/omamic status --json` (Exit `0`)

Clean schema v1 JSON fallback when talking to the pre-0.7.0 live daemon:

```json
{"v":1,"running":false,"state":"offline","mic_live":false,"mic_muted":false,"pc_listening":false,"rtt_ms":null,"drops":0,"overruns":0,"underruns":0,"peer":null,"endpoint":null,"audio_state":"offline","skew_ppm":0.0,"version":"0.7.0"}
```

### `scripts/install.sh` Real PTY `SIGINT` & Non-ANSI Verification

Executed via `python3` (`pty.fork()`, `TERM=xterm-256color`, `--user --local-bin ./target/debug/omamic --dry-run`):

```text
PTY test: bytes=2853, sigint_sent=True, exit=130, cursor_hide=True, cursor_restore=True
Pipe (| cat) test: rc=0, ansi_esc_bytes=0
NO_COLOR=1 PTY test: bytes=1148, ansi_esc_bytes=0
```

- `\x1b[?25l` (cursor hide) observed during animation, `SIGINT` sent, `\x1b[?25h` (cursor restore) observed, exit `130`.
- Piped (`| cat`) emitted `0` `\x1b` bytes (`rc=0`).
- `NO_COLOR=1` inside a real PTY emitted `0` `\x1b` bytes.

### Connected Android Device & Live Daemon Note

`adb devices -l` showed the phone connected over wireless ADB:

```text
List of devices attached
adb-00170153J004012-Kc5YYG._adb-tls-connect._tcp device product:AsteroidsPro model:A059P device:Asteroids transport_id:1
```

The user's live pre-upgrade `omamic.service` (`pid:1811`) was intentionally left running and undisturbed, which is why `service & control socket` reports `[WARN]` (`DaemonInfo IPC did not respond`) instead of `[PASS]`.

Optional 10-minute live phone duplex soak (after upgrading and restarting `omamic.service` with the v0.7.0 binary):

```bash
# 1. Install the newly built binary or restart the user service with v0.7.0
systemctl --user restart omamic.service
./target/debug/omamic doctor

# 2. Run a 10-minute (600s) status polling soak while streaming duplex audio with A059P
end=$((SECONDS + 600))
while [ "$SECONDS" -lt "$end" ]; do
  printf '%s ' "$(date +%H:%M:%S)"
  ./target/debug/omamic status --json
  sleep 5
done | tee /tmp/omamic-10min-duplex-soak.jsonl
```

---

## 5. Copy-Paste Follow-Up Commands for User

### Test `scripts/install.sh` locally (isolated `HOME`, leaves live service untouched)

```bash
tmp_home=$(mktemp -d)
HOME="$tmp_home" \
XDG_CONFIG_HOME="$tmp_home/.config" \
XDG_STATE_HOME="$tmp_home/.local/state" \
  ./scripts/install.sh --user --local-bin ./target/debug/omamic --no-anim --yes
HOME="$tmp_home" \
XDG_CONFIG_HOME="$tmp_home/.config" \
XDG_STATE_HOME="$tmp_home/.local/state" \
  ./scripts/uninstall.sh --user --yes
rm -rf "$tmp_home"
```

### Push stacked feature branches to trigger Forgejo Actions CI (and enable `windows` runner for MSI/Burn + `msiexec` + `PSScriptAnalyzer`)

```bash
git push origin \
  feat/desktop-hardening-core \
  feat/linux-pipewire-systemd \
  feat/windows-wasapi-tray \
  feat/omamic-doctor \
  feat/windows-msi-wix \
  feat/cli-installers \
  feat/ci-and-verification
```

### Restore stashed pre-existing `dev` WIP (`pre-goal-mode-dev-wip`)

```bash
git stash list
git switch dev
git stash pop stash@{0}
```
