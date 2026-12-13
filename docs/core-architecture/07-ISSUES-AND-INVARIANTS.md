# 07 — Master Issue Register, Invariants, Tech Debt

Synthesis of `01`–`06` by the orchestrator. **Verification method:** every
CRITICAL and HIGH below was re-checked against the cited source lines by the
orchestrator (not just the subagent's reading); the two subagent docs that
described the same mechanism were merged. MEDIUM/LOW items are carried as
reported, with citations preserved; full mechanism text lives in the source
document (doc + line given per row).

**Phase 2 corrections applied to source docs:** doc 01's `UiState` mutex count
was stated as 15; orchestrator grep verifies 14 (all 14 are `.lock().unwrap()`), and its `omamicw`
HIGH was qualified: `spawn()` failure *does* propagate via `?`
(`crates/desktop/src/bin/omamicw.rs:13::main`); the defect is that a daemon
dying after a successful spawn is invisible. One banned-phrase `etc.` in
doc 01 was removed. No other CRITICAL/HIGH was dropped as a false positive —
all 4 CRITICAL and all 20 HIGH survived spot-checks.

**Deduplication (raw 116 findings → verified 111):**

| Merge | Kept as | Dropped duplicate |
|---|---|---|
| Receiver push errors swallowed (03 HIGH + 04 HIGH) | HIGH-12 | 04 L1836 |
| Retired `Receiver` freed on RT thread (04 HIGH + 06 MEDIUM) | HIGH-15 | 06 L727 |
| USB/discovery handoff stubbed (02 HIGH + 06 HIGH) | HIGH-10 | 06 L692 |
| Corrupt `settings.json` silently reset (01 HIGH part + 01 MEDIUM) | HIGH-04 | 01 L1628 |
| `omamicw` exits `Ok` (01 HIGH + 01 MEDIUM) | HIGH-01 | 01 L1633 |

**Counts (verified, deduplicated): CRITICAL 4 · HIGH 20 · MEDIUM 43 · LOW 44 = 111.**

## Cross-reference verdict (packet formats 03 ↔ 04 ↔ 06)

No mismatch found. All three agree, and agree with code: 20-byte big-endian
header (`crates/core/src/protocol.rs:96::Header`), `sequence: u32`,
`timestamp: u64` counted in **samples per channel** (+480/packet),
48 kHz, 480-sample/10 ms frames, redundant tail implemented as
`[primary][previous][len u16 BE]` (`crates/core/src/media/codec.rs:143::Encoder::encode`).
Two *code comments* contradict that implementation (flag "set on every
packet", `crates/core/src/protocol.rs:89::FLAG_REDUNDANT`; tail byte order,
`crates/core/src/media/codec.rs:110::Encoder::encode`) — logged as LOWs, no
wire impact today because both receivers branch on the flag/last-two-bytes.

## Master Issue Register

### CRITICAL (4)

| # | Title | Citation | Doc |
|---|---|---|---|
| C-1 | Android pairing always runs in phone-side trusted mode, disabling SAS confirmation for discovered and QR computers | `crates/phone/src/pairing.rs:312::exchange` | 02 L437 |
| C-2 | WaveRT DPC can run on a freed stream object after stop | `drivers/windows/omamic-vad/minwavert.cpp:374::CMiniportWaveRtStreamOmamicVad::SetState` | 05 L478 |
| C-3 | Wake/Wi-Fi locks and service notifications are never driven because the ViewModel's service field is never set | `android/app/src/main/java/audio/omamic/SessionViewModel.kt:527::SessionViewModel::applyStatus` | 06 L667 |
| C-4 | Blocking engine calls run on the main thread (30 s reply wait) | `android/app/src/main/java/audio/omamic/SessionViewModel.kt:456::SessionViewModel::authorize` | 06 L672 |

### HIGH (20)

| # | Title | Citation | Doc |
|---|---|---|---|
| H-01 | `omamicw` spawns a detached, unsupervised daemon; wrapper exits 0 once spawn succeeds regardless of daemon outcome (spawn failure itself propagates via `?`) | `crates/desktop/src/bin/omamicw.rs:13::main` | 01 L1603 |
| H-02 | Pairing-window paint runs full PnP + COM enumeration every 50 ms on the tray thread | `crates/desktop/src/windows/pairing_window.rs:416::paint_window` | 01 L1608 |
| H-03 | `UiState` mutexes are unwrapped everywhere (14 sites) and the refresh callback runs under its lock | `crates/desktop/src/ui_state.rs:56::UiState::notify_ui` | 01 L1613 |
| H-04 | Oversized/unreadable `settings.json` bricks startup into an endless restart loop; malformed JSON silently resets to defaults then overwrites | `crates/desktop/src/settings.rs:62::read` | 01 L1618 |
| H-05 | Linux doctor UFW check false-fails when the rule file is readable (requires literal `"allow"` substring) | `crates/desktop/src/doctor/linux.rs:137::ufw` | 01 L1623 |
| H-06 | Desktop durably pins the phone before the phone user confirms the code; no rollback message exists | `crates/desktop/src/server.rs:621::settle` | 02 L442 |
| H-07 | Six-digit SAS is offline-grindable by an active MITM via desktop-nonce substitution | `crates/core/src/session.rs:18::verification_code` | 02 L447 |
| H-08 | Windows QR-pairing window auto-approves any pairing requester for as long as it stays open (no expiry, `token` never bound) | `crates/desktop/src/server.rs:542::pair` | 02 L457 |
| H-09 | Phone identity store writes are non-atomic and un-fsynced; torn write bricks the registry | `android/app/src/main/java/audio/omamic/IdentityStore.kt:58::IdentityStore.write` | 02 L462 |
| H-10 | USB transport + discovery/USB endpoint handoff into Rust are dead code/stubs; supervisor handoff machinery unreachable (merged 02+06) | `android/app/src/main/java/audio/omamic/UsbMdns.kt:13::UsbMdns.resolve`; `SessionViewModel.kt:564::onDiscovered` | 02 L452, 06 L692 |
| H-11 | No AEC or interlock guards listen-back echo into the live microphone (no Android media effects in code; only input-preset platform behaviour, unverified) | `crates/phone/src/audio.rs:333::omamic_capture` | 04 L1816 |
| H-12 | Receiver push/render errors silently discarded at both endpoints; dead direction still reports running (merged 03+04) | `crates/desktop/src/stream.rs:794::Streaming::datagram` | 03 L1050, 04 L1836 |
| H-13 | Corrupt DeepFilterNet model file rejects microphone start with no fallback (availability = `is_file()` only) | `crates/desktop/src/stream.rs:599::Streaming::start` | 04 L1821 |
| H-14 | A >40 ms stall in `fill_mic` terminates the whole streaming session (timeout error propagated as fatal) | `crates/desktop/src/stream.rs:837::Streaming::fill_demand` | 04 L1826 |
| H-15 | Retired `Receiver` can be freed on the phone realtime render thread when the 4-slot retired ring rejects the push (merged 04+06) | `crates/phone/src/audio.rs:373::omamic_render` | 04 L1831, 06 L727 |
| H-16 | Stream destructor frees the MDL without unmapping pages first | `drivers/windows/omamic-vad/minwavert.cpp:187::CMiniportWaveRtStreamOmamicVad::~CMiniportWaveRtStreamOmamicVad` | 05 L483 |
| H-17 | Wi-Fi lock release guard is inverted — held Wi-Fi locks can never be released (currently masked by C-3) | `android/app/src/main/java/audio/omamic/SessionService.kt:170::SessionService::releaseLocks` | 06 L677 |
| H-18 | Failed foreground-service START leaves a started service that never promotes (catch never starts foreground or stops self) | `android/app/src/main/java/audio/omamic/SessionService.kt:103::SessionService::onStartCommand` | 06 L682 |
| H-19 | Engine-initiated stop can never dismiss the foreground service (dead branch: `_view.settings` just assigned `desired`) | `android/app/src/main/java/audio/omamic/SessionViewModel.kt:534::SessionViewModel::applyStatus` | 06 L687 |
| H-20 | Engine failures silently swallowed (`runCatching{}.getOrNull()`) and `statusLoop` dies permanently on first exception | `android/app/src/main/java/audio/omamic/SessionViewModel.kt:544::SessionViewModel::statusLoop` | 06 L697 |

### MEDIUM (43)

From 01: tray icon never recreated after Explorer restart
(`crates/desktop/src/windows/tray.rs:211::add_or_update_tray`, 01 L1638);
`TrayHandle` drop joins tray thread unbounded behind modal menu
(`tray.rs:76::impl Drop`, L1643); tray/update spawn failures degrade silently
to headless (`tray.rs:111::start`, L1648); Windows doctor passes exit 0 with
agent down/autostart missing (`doctor/windows.rs:169::service`, L1653);
Linux doctor false passes (`doctor/linux.rs:102::audio`, L1658); Linux doctor
mislabels missing `systemctl`, Arch-only remediation (`doctor/linux.rs:71`,
L1663); WASAPI health probe `Healthy` on API failure
(`doctor/windows.rs:322::check_omamic_vad_health`, L1668); logging/CLI panic
on failed stderr/stdout writes (`log.rs:72::write`, L1673); update check
stamps 24 h window before fetching (`update_check.rs:105`, L1678); update
checking absent on Linux despite settings contract (`update_check.rs:94`,
L1683); empty/relative state-dir env vars relocate all state
(`platform.rs:11::directory`, L1688).

From 02: pairing quota burnable by unauthenticated requesters
(`crates/desktop/src/pairing.rs:77::Hub::begin_pairing`, 02 L467); QR/mDNS
endpoint stale on IP change (`server.rs:213::listen`, L472); IPv4-only bind
vs Android IPv6 endpoints (`identity.rs:101::load_or_create`, L477); pairing
prompt shows desktop's own advertised name as phone's name
(`crates/phone/src/pairing.rs:275::exchange`, L482); replacement-slot
negotiation races trust mutations during 60 s prompt (`server.rs:536::pair`,
L487); Kotlin pairing-URI parser diverges from Rust parser
(`PairingUri.kt:40::parse`, L492).

From 03: phone `captured_len == FRAME` residue can panic on next handoff
(`crates/phone/src/engine.rs:606::Media::handoffs`, 03 L1055);
`MediaSender` path-limit error kills session (`transport.rs:511::send`,
L1060); control-record 5 s completion deadline wedges framing
(`transport.rs:436::Control::fill_to`, L1065); route-apply persistence
failure reported to phone as success (`stream.rs:476::route_finished`, L1070);
deferred mic/voice prep has no timeout/cancellation (`stream.rs:210::serve`,
L1075).

From 04: jitter adaptation quantised to ≥4 s cycles, −10 ms/cycle cap
(`receiver.rs:263::evaluate`, 04 L1841); voice 20 ms deadline checked after
expensive reset (`worker.rs:503::Voice::answer`, L1846); `delay` telemetry
unclamped EMA never used for scheduling (`receiver.rs:321`, L1851); render
quantum only shrinks on 4 s cycle (`receiver.rs:138`, L1856); parked DPDFNet
allocates per frame if ever routed (`suppression.rs:405`, L1861).

From 05: no occupancy feedback between two 10 ms VAD clocks
(`wasapi/vad.rs:36::IOCTL_OMAMIC_VAD_WRITE_PCM`, 05 L488);
`IOCTL_WRITE_PCM` unbounded length under ring spinlock
(`adapter.cpp:53::OmamicDeviceControl`, L493); second device add reinitializes
global ring (`adapter.cpp:208::AddDevice`, L498); PulseAudio capture holes
discarded without gap flag (`pulse/capture.rs:153`, L503); `VadSink` reset
never issued on stream restart, stale audio plays first
(`wasapi/mod.rs:228::write_period`, L508); `DataRangeIntersection`
unimplemented in both miniports [STUB] (`mintopo.cpp:98`, L513); `drvinst`
uninstall skips devices after removing one (`crates/drvinst/src/main.rs:358`,
L518).

From 06: panic sites in exported functions, no `catch_unwind` in assigned
sources (`helpers.rs:181::voice_to_settings`, 06 L702); supervisor channel
capacity 2 → fake "engine closed" (`engine.rs:423::Engine::start`, L707);
unsynchronized Engine construction can create two engines
(`SessionViewModel.kt:318::connect`, L712); engine/pairing/receiver/statics
leak across teardown (`SessionViewModel.kt:139::onCleared`, L717); STOP
tears down service before async engine stop (`SessionService.kt:112`, L722);
audio-device removal forwarding is a no-op (`SessionViewModel.kt:135`, L732);
no audio-focus anywhere, Media/Music unducked (`SessionService.kt:47`, L737);
`stop()` constructs/connects an Engine just to apply stopped settings
(`SessionViewModel.kt:441::stop`, L742); stored preferences bypass validated
reader (`Preferences.kt:104::load`, L747).

### LOW (44)

From 01 (16): orphan temp files from `write_atomic`
(`platform.rs:130`, 01 L1693); `--first-run` undocumented/discarded
(`cli.rs:60::parse`, L1698); parse errors print no usage (`main.rs:25`, L1703);
doctor models check conflates unreadable/corrupt, can panic
(`doctor/common.rs:71`, L1708); Windows doctor firewall probe hardcodes path/port
(`doctor/windows.rs:387`, L1713); `firewalld` zone-blind, `nft` text match
(`doctor/linux.rs:162`, L1718); pairing window hides QR failures, GDI churn
(`pairing_window.rs:563`, L1723); "set as default mic" leaks COM/PWSTRs
(`pairing_window.rs:710`, L1728); `UiState` toggle/connect races
(`ui_state.rs:108`, L1733); power-event post failures discarded
(`ui_state.rs:70`, L1738); welcome marker/nofity has no timeout
(`notification.rs:36`, L1743); console-close handler failure ignored
(`wasapi/mod.rs:492::run`, L1748); `omamicw` log rotation failure swallowed
(`omamicw.rs:29::log`, L1753); `readiness()` mislabels every Warn
(`doctor/windows.rs:45`, L1758); update-check clock/version edge cases
(`update_check.rs:81`, L1763); HKCU grow-between-reads reported as allowed
(`doctor/windows.rs:156`, L1768).

From 02 (5): pairing `token` dead end-to-end (`phone/pairing.rs:279`, 02 L497);
Android discovery no staleness expiry (`NearbyDiscovery.kt:127`, L502);
`ForgetAll` reports total failure after partial forget (`devices.rs:204`,
L507); `IdentityStore` logs sizes to logcat (`IdentityStore.kt:76`, L512);
`UsbTether.open` misreports fallback success, USB invisible pre-API-33
(`UsbTether.kt:32`, L517).

From 03 (7): any reply consumed as "late" while `unanswered > 0`
(`engine.rs:720`, 03 L1080); biased select starves wake branch
(`stream.rs:238`, L1085); `WakeListener::wait` doesn't clear on drain failure
(`wake.rs:112`, L1090); unbounded reconnect retries, silent jitter failure
(`engine.rs:1770`, L1095); `FAILED`/`STORAGE` close never auto-reconnects
(`engine.rs:1222::retryable`, L1100); redundant-flag comment vs conditional
encoder (`protocol.rs:89`, L1105); epoch exhaustion parks in Manual
(`engine.rs:1124`, L1110).

From 04 (6): capture block popped before samples, gap flag lost
(`audio.rs:111::Ends::capture`, 04 L1866); redundant-tail comment order vs
implemented order (`codec.rs:110`, L1871); compressor comment 5 ms vs 15 ms
constant (`worker.rs:28`, L1876); audit scoring delays 3×FRAME vs 4×FRAME
(`audit.rs:244`, L1881); DRED is libopus default, not pinned decision
(`codec.rs:57`, L1886); unvalidated playback `gain` can poison limiter
(`audio.rs:235`, L1891).

From 05 (9): `SetFormat`/`NewStream` ignore format tag/subtype
(`minwavert.cpp:340`, 05 L523); clock registers stubbed, HW latency zero
(`minwavert.cpp:308`, L528); device thread silent/fatal on COM failures
(`wasapi/mod.rs:389`, L533); Linux demand accounting discards results
(`pipewire/mod.rs:364`, L538); per-frame Arc clones/`Instant::now`/eventfd in
callbacks (`pipewire/capture.rs:389`, L543); concurrent streams would drain
one ring (`minwavert.cpp:493`, L548); `build.ps1` unchecked makecab
(`build.ps1:116`, L553); unchecked stack-location deref
(`adapter.cpp:48`, L558); VB-CABLE detection collapses errors to absent
(`wasapi/mod.rs:106`, L563).

From 06 (1): adapter symbol lookup caches failure forever; separate-.so
narrative vs shipped single library (`android/mod.rs:46::adapter`, 06 L752).

## Critical Invariants (do not break when modifying)

1. **Header parse bounds depend on operand order.** Short-circuit `||` makes
   `bytes[2..8]` accesses safe only because `len <= HEADER` is first
   (`crates/core/src/protocol.rs:121::Header::parse`). Reordering checks can
   introduce an OOB panic on untrusted datagrams. (03 §5)
2. **A `Receiver` is bound to exactly one `Config` (stream+epoch)** and
   validates timestamps by exact equality in samples, not wall-clock
   (`crates/core/src/media/receiver.rs:178`, 03 §5.2). Sender restarts must
   change epoch or the receiver rejects — currently silently (H-12).
3. **Redundant tail wire order is implemented, not commented:**
   `[primary][previous][len u16 BE]`, flag conditional on fit
   (`codec.rs:129,143`). Follow the parser, not the comments at
   `codec.rs:110` / `protocol.rs:89`. (04 §4.3)
4. **SAS confirmation gating lives in two places that must move together:**
   phone `trusted` skip (`pairing.rs:312`) and Kotlin derivation of
   `trusted` from fingerprint shape (`SessionViewModel.kt:210,224`). Fixing
   only one side leaves C-1 alive.
5. **Desktop persists trust before sending `PairResult::Accepted`**
   (`server.rs:621::settle` → `pairing.rs:150::Hub::approve`). Any
   "confirm first, then pin" redesign needs a new rollback message and a
   phone-side state change together. (02 §4)
6. **Pinned verification is byte-exact, empty chain, expiry ignored by
   design** (`transport.rs:274`, test-pinned, 02 §6). Do not "fix" expiry
   without understanding the stored-pin model.
7. **Desktop trust persistence is rename-atomic + double-fsynced and
   in-memory state is replaced only after a successful save**
   (`pairing.rs:229::Hub::persist`, 02 §4.10). The phone store has no such
   guarantee (H-09) — do not copy its pattern.
8. **Realtime contract:** audio callbacks must not allocate, free, lock, or
   log (`crates/phone/src/audio.rs:75,320` comments state it as invariant).
   Currently violated on exactly one path (H-15); treat the contract as the
   invariant and the path as the bug.
9. **48 kHz is a hard boundary on Android:** Oboe streams are rejected
   unless 48000/Float/1-in-2-out (`oboe_adapter.cpp:151`). Codec, DSP and
   desktop rings all assume 480-sample frames end-to-end. (06 §5.1, 04 §1)
10. **Driver DPC lifetime:** a queued timer DPC must be flushed before the
    stream object or its MDL pages are freed. `SetState` STOP currently
    breaks this pairing with the destructor (C-2/H-16) — the fix belongs in
    both places together (flush in `SetState`, unmap before `FreePagesFromMdl`).
11. **Trust-store lock ordering (identity → lease) shows no cycle** (02
    verified-not-defective). New locks taken while holding either must
    respect it.
12. **Single global VAD ring + spinlock** (`adapter.cpp:18::g_DeviceContext`):
    any second device/stream silently shares it. Instance counting must be
    added before multi-stream support can exist. (05 L498/L548)

## Tech Debt Inventory

- **TODO/FIXME/HACK markers: zero** in the audited scope (orchestrator grep
  over `crates/{core,desktop,phone}/src`, `SessionService.kt`,
  `SessionViewModel.kt`, `drivers/windows/omamic-vad/*.{cpp,h}` returned no
  hits). Debt is expressed as code, not comments.
- **`.unwrap()`/`.expect(` density:** orchestrator grep over
  `crates/**/*.rs` (excluding lines mentioning tests) ≈ 353 sites; audio-path
  files alone (`phone/audio.rs`, `core/media/{codec,receiver}.rs`,
  `desktop/audio/voice/worker.rs`, `desktop/stream.rs`) ≈ 121. Highest-risk
  clusters: `UiState` (14/14 lock sites unwrap, H-03), exported FFI helpers
  indexing `VoiceDraft.eq[..]` (06 L702), `Published` mutex/condvar in
  `engine.rs:249,299,314`.
- **[DEAD CODE] / [STUB] inventory:** pairing `token` fields end-to-end
  (02 L497); Kotlin `UsbMdns`/`UsbRoutes`/`IdentityStore.updateAddress` and
  Rust supervisor handoff callers (H-10); `GET_STATS` IOCTL handler with no
  user caller (05 §5.1); DPDFNet variant unreachable via settings
  (04 L1861); `DataRangeIntersection` both miniports (05 L513); WaveRT clock
  registers (05 L528); `omamicw` off-Windows empty main (01 §7); Rust
  `parse_pairing_uri` with no Android caller (02 §4.8); `FollowUsb`/
  `onDiscovered` bodies (06 L692); `reconnectDiscovery` browser never started
  (02 §2.3). Full lists: 03 §12, 06 §13.
- **Hardcoded magic:** UDP 47165 + mDNS 5353 (02 §1, 05 §7 parity);
  `settings.json` 4096-byte cap (H-04); APPROVAL_WINDOW 60 s
  (`protocol.rs:14`); 40 ms `fill_mic` deadline (H-14); 30 s engine reply
  timeout (`engine.rs:476`); 64/16 discovery caps (02 L502);
  `ROOT\omamic_vad` + `{1,1,0}` pin counts unconfirmed (05 L548).

## Contradictions: code vs docs/comments (verified)

1. **README pairing claim vs code:** "Both screens show the same six-digit
   code… Only allow it if they match" — false on the shipped Android paths
   (C-1: `trusted` skips `Confirming` whenever the fingerprint is 64-hex,
   which is always). (02 L437)
2. **README "USB tethering works too" vs code:** USB discovery/handoff is
   dead code (H-10). (02 L452, 06 L692)
3. **README "Calls and meetings mode uses phone echo cancellation" vs code:**
   no `AcousticEchoCanceler`/`NoiseSuppressor`/`audiofx` anywhere (grep
   zero); only input-preset-dependent platform behaviour, unverified.
   (06 §5.3, H-11)
4. **`protocol.rs:89` comment** "fork sets the flag on every packet" vs
   conditional encoder (`codec.rs:129`). (03 L1105)
5. **`codec.rs:110` comment** tail order `[primary][length][previous]` vs
   implemented `[primary][previous][length]`. (04 L1871)
6. **`worker.rs:28` comment** compressor attack 5 ms vs constant
   `1/720 = 15 ms` one-pole at `worker.rs:31`. (04 L1876)
7. **`audio.rs:75,320` contract comments** "nothing allocated/freed on the
   realtime thread" vs retired-ring drop (H-15). (04 L1831, 06 §5.5)
8. **`SessionService.kt` class doc** "engine lives there [in the core]" vs
   `Engine` owned by `SessionViewModel` (`SessionViewModel.kt:70`). (06 §13 C-4)
9. **`holdLocks` doc** "held exactly as long as audio flows" vs caller also
   holds during RECONNECTING — and, per C-3, never holds at all. (06 §13 C-3)
10. **`android/mod.rs` comments** separate `libomamic_audio.so` narrative vs
    CMake single-library linkage (`CMakeLists.txt:17,24`). (06 L752)

## Areas too ambiguous to verify from code alone

- libopus DRED behaviour at encoder complexity 7 / decoder 5 (library
  default, no setter, no test): [UNVERIFIED / AMBIGUOUS] (04 L1886).
- rcgen key/validity defaults, mdns-sd `enable_addr_auto`, quinn transport
  defaults where omamic sets nothing explicitly (02, marked in-doc).
- PortCls `{1,1,0}` pin-instance enforcement for the VAD (05 L548) — needs
  WDK headers/Windows test; all Windows findings are static (no MSVC/WDK on
  the audit box).
- Whether UniFFI 0.32.2 generated wrappers catch Rust panics (generated code
  not in repo) — determines worst case of 06 L702.
- Whether `Worker::try_new`/`warm` can actually hang (03 L1075 relies on
  it only optionally; H-13 is the verified failure mode).
- Android Doze/wake-lock *magnitudes* for C-3: mechanism code-verified,
  on-device impact device-dependent (no emulator/device run in this audit).
- Input preset 6/9 platform AEC behaviour per device (H-11).
