# Omamic Audit Remediation Plan — First-Principles Master Blueprint

> **Audience:** This document is a self-contained, step-by-step execution specification written so a smaller/weaker coding agent can implement every fix cleanly without guessing, improvising patches, or breaking invariants.
>
> **Rules for the executing agent:**
> 1. **Follow waves strictly in order (Wave 1 → Wave 7).** Do not start a wave until the previous wave's verification command passes with zero errors and zero warnings.
> 2. **Follow the First-Principles Invariants.** Do not add ad-hoc boolean flags or workarounds; replace broken abstractions with the exact types and ownership boundaries specified below.
> 3. **Do not break already-fixed code from commit `45fb5bb`.** Read Section 1 carefully to know what `45fb5bb` already fixed vs. what it partially fixed vs. what remains unfixed.
> 4. **Never use `Thread.sleep` in Android tests.** Use deterministic latches, `TestCoroutineScheduler`, `Condition` waits, or Robolectric shadows.
> 5. **Translate every new Android string in BOTH `values/strings.xml` and `values-es/strings.xml`** with matching format placeholders (`%1$s`).

---

## 0. Current Repository Baseline (Verified Against Working Tree at HEAD `45fb5bb`)

- **HEAD commit:** `45fb5bb9b879d8fd16c82169c055eab8cc315a58` — `"Wave 1: audit remediation for crates/state"`.
  - Commit `45fb5bb` modified ONLY 4 files:
    - `crates/state/src/phone.rs`
    - `crates/state/src/desktop.rs`
    - `crates/state/src/types.rs`
    - `crates/state/tests/model_sim.rs`
- **Current compile status (BROKEN right now):**
  - `cargo check -p omamic --tests --locked` passes.
  - `cargo check -p omamic-phone --tests --locked` **FAILS with 3 errors** because `45fb5bb` changed `crates/state` without updating `crates/phone`:
    1. `crates/phone/src/engine.rs:314-317`: `AudioRouteConfig` missing `path: AudioPathPrefs`.
    2. `crates/phone/src/failure.rs:75-107`: non-exhaustive match missing `StateFailure::LocalStorageFailed`.
    3. `crates/phone/src/failure.rs:149-178`: exhaustive mapping test missing `StateFailure::LocalStorageFailed`.
- **Working tree note:** `crates/phone`, `crates/desktop`, `crates/core`, and `android/` currently contain pre-existing uncommitted work from Phase 3 (the codebase the 12-agent audit ran against). Do **not** revert or `git checkout` those uncommitted files — build directly on top of the current working tree.
- **Extra bugs discovered during deep verification (included in this plan):**
  - **B1 (`crates/state/src/phone.rs:2460-2467`):** `adopt_ownership(!owned)` resets `mic`/`playback` tracks but does **not** reset `self.stage = IntentStage::Synced`. If another phone takes over while streaming, `user_start` (including explicit Takeover) hits `IntentStage::StartingStreams => ensure_streams_started` which sees `!owned_by_self()` and silently no-ops forever!
  - **B2 (`crates/state/src/phone.rs:2533, 2568`):** Wave 1's `Code::Busy` backoff computes `attempt` by matching `self.mic.state` against `Backoff { attempt, .. }` *inside* an `if matches!(self.mic.state, Starting { .. })` block — so `attempt` is ALWAYS `0` and backoff never escalates past 250 ms!
  - **B3 (`crates/state/src/phone.rs:1905-1925`):** `on_audio_opened` uses `if ... else if ...` (hiding dual failure) AND sets `HardwareAudioState::Open { has_mic: false, has_playback: false, .. }` when neither direction opened!
  - **B4 (`crates/desktop/src/server.rs:374-440, 807-817`):** `release_session_hardware` and `force_reset_audio_hardware` spawn two unsynchronized `release_inner` tasks. If force-reset fires while normal release already took `parts.pump`, the second task sees `taken_pump == None`, `had_pump == false`, and immediately sends `AudioHardwareReleased` while the first task still holds the pump/rig — tripping the fatal engine restart on the next `Acquire`!
  - **B5 (`android/app/build.gradle.kts:225, 301`):** Both `BuildRust` and `BuildHostLibrary` omit `fileTree("../../crates/state")` from `rustInputs`, so Gradle skips rebuilding Rust/UniFFI when only `crates/state` changes!
  - **B6 (`android/app/src/main/res/values-es/strings.xml:259-261`):** Spanish strings `failure_pairing_unavailable`, `failure_pairing_declined`, `failure_pairing_full` omit `%1$s` while English `values/strings.xml:297-299` include `%1$s`!

---

## 1. Master Status Ledger (All 33 Findings + Test Gaps + Bonus Findings)

| ID | Summary | Current Status at HEAD `45fb5bb` | Remaining Work Wave |
|---:|---|---|---|
| **#1** | Audio path/device prefs ignored while open; `raw_supported` missing from `changes_audio_path` | **PARTIAL** — `crates/state` fixed (`AudioPathPrefs`), `crates/phone` UNFIXED (`engine.rs` ignores `OpenAudio.config`, `changes_audio_path` omits `raw_supported`, compile broken) | Wave 1, Wave 3 |
| **#2** | Audio-open timeout leaks opened backend/mic | **PARTIAL** — `crates/state` emits `CloseAudio` on timeout and on late `AudioOpened` when `Closed`, but misses late `AudioOpened` in non-`Closed` states + `oboe_actor.rs` has no op/generation staleness drop & blocks inside `Open` | Wave 1, Wave 3 |
| **#3** | Silence kill-switch incomplete (`shutdown`, buffered ring/pending, `Open` clearing `silenced`) | **UNFIXED** | Wave 3 |
| **#4** | Provisional pairing connection corrupting live session / `in_flight` | **FIXED IN `45fb5bb`** (`send_pairing`, `on_pairing_push`, conn+gen guarded `in_flight`). Verify regression tests stay green. | Wave 1 (verify), Wave 6 (sim) |
| **#5** | Sent-epoch markers permanently latching after desktop stop/recovery | **PARTIAL** — `StreamTrack`/`StreamSignalState` added in `45fb5bb`, but a `Status { running: None }` reply to `StartMic`/`StartPlayback` leaves track wedged in `Starting` forever | Wave 1 |
| **#6** | Stale handshake/Acquire RPCs surviving `UserStop` | **FIXED IN `45fb5bb`** (`session_gen` + `in_flight` filtering + `fold_untracked_reply` ignoring `Ownership`). Minor cleanup with #15/#16. | Wave 1 (verify + #15/#16) |
| **#7** | Non-RouteConflict Start errors causing unbounded synchronous Start loop | **PARTIAL** — synchronous spin fixed, but `Backoff` attempt counter is unreachable (always `0` — B2) and `LatchedError` is wrongly cleared on revision bump | Wave 1 |
| **#8** | Disconnect during `PersistingTrust` loses committed trust | **PARTIAL** — `crates/state/src/desktop.rs` fixed (`PendingTrustCommit`), minor `touch_persisted` overwrite edge; `crates/desktop/src/coordinator.rs` STILL UNFIXED (`State.trust` shadow mutated optimistically before persist) | Wave 1, Wave 4 |
| **#9** | Handover timeout frees lease before forced audio reset completes | **PARTIAL** — `crates/state/src/desktop.rs` fixed (`LeaseState::Resetting`), but `crates/desktop/src/server.rs` has concurrent `release_inner` race (B4) and `FakeRuntime` doesn't gate/record force resets | Wave 1, Wave 4 |
| **#10** | Android `SessionService.onDestroy` does not stop engine | **UNFIXED** | Wave 5 |
| **#11** | Identity/engine construction crashes startup; existing-file `FileNotFoundException` overwrites identity | **UNFIXED** | Wave 5 |
| **#12** | FGS/locks not reconciled on terminal or core-stopped snapshots; stale `_view.settings`/`lastSent` | **PARTIAL** — `crates/state/src/phone.rs` fixed (`Forgotten`/`Storage`/`Moved`/`Failed`/`IdentityChanged`/`pairing_committed` stop intent); Android `SessionController`/`SessionService` UNFIXED | Wave 5 |
| **#13** | Android service START runs with `engine == null` holding FGS/locks forever | **UNFIXED** | Wave 5 |
| **#14** | Soft mute hides partial-open `AudioFault` | **PARTIAL** — `reconcile` fixed (`mic_wanted`), but `direction_view` returns `Stopped` before checking `audio_failures` while muted, and `on_audio_opened` `if/else if` hides dual failure (B3) | Wave 1 |
| **#15** | `UserStop` stale ownership; fast restart before lease | **PARTIAL** — fast restart gated on `StartingStreams` + `min_ownership_gen`, but: (a) `UserStop` while `Acquire` in-flight leaks desktop lease, and (b) `adopt_ownership(!owned)` leaves `stage == StartingStreams` wedging takeover (B1) | Wave 1 |
| **#16** | Repeated `UserStop` duplicate Stop/Release -> `OwnedByOther(self)` | **PARTIAL** — fixed for immediate double-stop, but `session_gen` bumps before `in_flight.retain`, leaving retained Stop/Release invisible to `has_inflight` | Wave 1 |
| **#17** | Reconnect never rotates bad candidate; `Ended` backoff resets | **PARTIAL** — pruning + `reconnect_attempt` added, but no true candidate rotation/cycle, `Ended` after healthy session skips attempt 0, and `on_connected` resets only at `advance_apply` | Wave 1 |
| **#18** | `audio_failures` survive reconnect; `epoch_exhausted` omits reset | **FIXED IN `45fb5bb`** (`reset_desktop_scoped` clears `audio_failures`, called from `epoch_exhausted` and `on_connected`). Verify in Wave 1/6. | Wave 1 (verify) |
| **#19** | Truncated control record classified as clean EOF | **UNFIXED** (`crates/core/src/transport.rs` & `crates/phone/src/engine.rs`) | Wave 2, Wave 3 |
| **#20** | Live telemetry frozen; stale audio info persists after close | **UNFIXED** (`oboe_actor.rs`, `engine.rs`, `SessionController.kt`) | Wave 3, Wave 5 |
| **#21** | Desktop QR lapse at `PairConfirm` stalls pairing | **FIXED IN `45fb5bb`** (`desktop.rs:1851-1872` sends `PairFinal::Expired` + closes; `phone.rs` handles it). Verify in Wave 6. | Wave 6 (verify) |
| **#22** | Desktop outbound queue-full drops `Ended`/`PairFinal`; preemptive close queued behind writes; `State.trust` optimistic; pairing abort vs auth conn | **PARTIAL** — `desktop.rs` added `used_for_session` + `holds_or_acquiring`, still add defense-in-depth guard in `abort_pairing`; `coordinator.rs` ALL 3 bugs UNFIXED | Wave 1, Wave 4 |
| **#23** | Android stale snapshot projection race in `project()` | **UNFIXED** | Wave 5 |
| **#24** | Failed second/fresh START leaves UI/engine settings out of sync | **UNFIXED** | Wave 5 |
| **#25** | Stale queued START restarts mic after Stop | **UNFIXED** | Wave 5 |
| **#26** | Android permission/onboarding/discovery/headphones/connectivity lifecycle issues | **UNFIXED** | Wave 5 |
| **#27** | Android `initEngine()` on Main, cold-launch URI lost when `Unavailable`, `EngineClosed` wedge, `shutdownEngineForTest` | **UNFIXED** | Wave 5 |
| **#28** | Stale `protocol::ALPN = omamic/2` and legacy transport wrappers | **UNFIXED** | Wave 2 |
| **#29** | Stale duplicate `crates/core/src/pairing_uri.rs` | **UNFIXED** | Wave 2 |
| **#30** | `PairingFailed` outcome discarded at UniFFI boundary; `PairingRejected` unreachable | **UNFIXED** | Wave 3, Wave 5 |
| **#31** | `AudioSettings.gain_db`/`voice` accepted by `start()` but never applied | **UNFIXED** (remove dead fields from `AudioSettings` & `AudioRouteConfig`) | Wave 1, Wave 3, Wave 5 |
| **#32** | Registry persist failures misreported and never clear on success | **PARTIAL** — `crates/state` fixed (`LocalStorageFailed` + `RegistryPersisted`), `crates/phone` & Android UNFIXED (compile broken) | Wave 3, Wave 5 |
| **#33** | Smaller issues: actor tick bursts/select bias; muted notification contradiction; stale `usb`/`link`; `WeakHashMap` leak; `PermissionGate` static launcher leak; second START FGS contract; `satisfyFreshStartContractSafely` missing `stopSelf` | **UNFIXED** | Wave 3, Wave 5 |
| **T1** | `crates/state/tests/model_sim.rs` oracle & fuzz coverage gaps (a–g) | **UNFIXED / PARTIAL** | Wave 6 |
| **T2** | Android tests (`FakePhoneEngine`, `SessionServiceTest`, `SessionControllerLifecycleTest`, `SessionControllerRegressionTest`, `NativeBridgeTest`, `PairingTrustTest`, `IdentityStoreTest`, `ViewTest`, `FailureTextTest`) | **UNFIXED** | Wave 7 |
| **B5** | `android/app/build.gradle.kts` omits `crates/state` from `rustInputs` | **UNFIXED** | Wave 5 |

---

## 2. Core First-Principles Architectural Laws (Read Before Editing Anything)

Every change in Waves 1–7 enforces these **7 invariants**:

1. **Single Owner per Stateful Resource:**
   - `PhoneCore` is the sole authority for desired `AudioPathPrefs`, stream signaling (`StreamTrack`), hardware lifecycle, and session ownership. `EngineLoop` MUST NOT keep a duplicate `LocalAudioPrefs` shadow for device/path fields.
   - `DesktopCore` is the sole authority for committed `TrustStore`. `coordinator::State` MUST NOT hold a duplicate `self.trust: TrustStore` field.
   - `LiveCoordinatorRuntime` has ONE serialized owner per `session_op` for releasing/force-resetting the `SessionAudioRig`. Two concurrent release tasks for the same session are unrepresentable.

2. **Explicit Generation / Token Fencing (Never Unfenced Booleans):**
   - `PhoneEngine` ↔ `OboeActor` audio kill-switch uses a monotonic `AtomicU64` `audio_gen` paired with `silenced: Arc<AtomicBool>`. `OboeCmd::Open` NEVER clears `silenced`, and drops any opened backend whose `audio_gen` or `op` was superseded before or during blocking open.
   - `SessionController` ↔ `SessionService` asynchronous `START` intents carry a monotonic `start_token: Long`. Any `START` whose token was invalidated by `stop()`, `forget()`, a newer `authorize()`, or `engine == null` is cleanly rejected without acquiring locks or calling `engine.start()`.
   - `SessionController.project()` enforces strict monotonic `snapshot.version` ordering centrally (allowing equal-version updates ONLY for live telemetry refresh without re-running side effects).

3. **No Leaked Leases or Hardware at Quiescence:**
   - A `PhoneCore` with `AudioIntent::Stopped` NEVER holds a desktop lease (even if `UserStop` raced an in-flight `Acquire`) and NEVER leaves hardware open (even if `Opening` timed out or neither direction opened).
   - A `DesktopCore` whose handover timed out stays in `LeaseState::Resetting` until the ONE serialized hardware release returns the rig and emits `AudioHardwareReleased`.

4. **Preemptive vs. Graceful Transport Close Separation:**
   - Preemptive desktop close codes (`Forgotten`, `Storage`, `Moved`, `Failed`) MUST preempt queued records and blocked writes immediately in a single QUIC `CONNECTION_CLOSE` packet.
   - Graceful close (`Ended`) MUST drain all already-queued records (including terminal `PairFinal` / `Unauthorized`) via channel closure (`drop(out_tx)`), never aborting the task on a full bounded queue.

5. **Typed Errors Across Every Crate & FFI Boundary:**
   - `omamic_core::transport::ControlError::{Closed, Truncated, Protocol}` replaces `"control closed"` string matching.
   - `omamic_phone::failure::Failure` preserves every `PairFinalOutcome` and `LocalStorageFailed` across UniFFI into `Failures.kt`.
   - `IdentityStore` distinguishes *genuinely absent* files from *existing but unreadable* files (`FileNotFoundException` after existence check → `Unavailable`, never `MissingOrCorrupt`).

6. **Eliminate Dead Contracts Rather Than Patching Around Them:**
   - Remove dead `gain_db` and `voice` from `AudioSettings` / `AudioRouteConfig` (voice edits belong exclusively to `apply_voice`; listening gain belongs exclusively to `playback_gain`).
   - Remove dead `crates/core/src/pairing_uri.rs` and dead `omamic/2` ALPN wrappers.
   - Remove dead `PermissionGate.deferredLocalNetwork`; gate directly on `!PermissionGate.needsLocalNetwork(app)`.

7. **Non-Vacuous Oracles & Real Test Doubles:**
   - `model_sim.rs` shadows update ONLY on callback delivery, track `ConnId` (not phone index), keep per-direction/per-subsystem FIFO, assert pairing failure unconditionally, and measure random-fuzzer coverage without pre-scripted setup.
   - `FakePhoneEngine.nextSnapshot` blocks like the real engine; `SessionServiceTest` injects the fake controller BEFORE `onCreate()`; `NativeBridgeTest` verifies threads are actually blocked before waking them.

---

## 3. Execution Waves

---

### WAVE 1 — Finish & Harden `crates/state` (`phone.rs`, `desktop.rs`)

**Allowed files:**
- `crates/state/src/phone.rs`
- `crates/state/src/desktop.rs`

**Do NOT edit** `crates/phone`, `crates/desktop`, `crates/core`, or `android/` in Wave 1. (We will update `crates/state/tests/model_sim.rs` in Wave 1 only minimally if needed to compile with the `AudioRouteConfig` change, then do the full simulator overhaul in Wave 6.)

#### Task 1.1 — Remove dead `voice` / `gain` from `AudioRouteConfig` (#31)
- **Where:** `crates/state/src/phone.rs:45-50`, `2867-2871`, and `crates/state/tests/model_sim.rs` (`AudioRouteConfig` initializers at lines `936`, `3242`, `3821`, `3918`, `4722`).
- **Action:**
  1. Replace `AudioRouteConfig` in `crates/state/src/phone.rs:45-50` so it holds ONLY the real audio path config (or keep `AudioRouteConfig { pub path: AudioPathPrefs }` — keeping the struct name avoids churn while removing the dead `voice: VoiceSettings` and `gain: GainDb` fields!).
     ```rust
     #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
     pub struct AudioRouteConfig {
         pub path: AudioPathPrefs,
     }
     ```
  2. Remove unused `GainDb` import in `crates/state/src/phone.rs` if no longer referenced (check clippy!).
  3. Update all `AudioRouteConfig { ... }` initializers in `crates/state/src/phone.rs` tests and `crates/state/tests/model_sim.rs` to `AudioRouteConfig { path: AudioPathPrefs::default() }` (or `AudioRouteConfig::default()`).

#### Task 1.2 — Fix `StreamTrack` Backoff Escalation & `LatchedError` Clearing (#7, B2)
- **Where:** `crates/state/src/phone.rs:602-639`, `1325-1344`, `1433-1451`, `2412-2447`, `2525-2585`.
- **Exact changes:**
  1. Add `busy_attempts: u32` to `StreamTrack`:
     ```rust
     #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
     struct StreamTrack {
         epoch: u32,
         state: StreamSignalState,
         busy_attempts: u32,
     }
     ```
  2. In `StreamTrack::clear_on_disconnect(&mut self)` and `StreamTrack::reset_desktop_state(&mut self)`: set `self.busy_attempts = 0;`.
  3. In `user_start` (`:1325-1344`): reset `self.mic.busy_attempts = 0;` and `self.playback.busy_attempts = 0;`.
  4. In `user_set_muted` (`:1433-1451`): when `unmuted_active` is true, also clear `self.mic.busy_attempts = 0;` and if `matches!(self.mic.state, StreamSignalState::Backoff { .. } | StreamSignalState::LatchedError)`, reset `self.mic.state = StreamSignalState::Idle;`.
  5. In `adopt_status` (`:2412-2447`):
     - When `running.mic` is `Some(epoch)`: set `self.mic.state = StreamSignalState::Running { epoch }; self.mic.busy_attempts = 0;`.
     - When `running.mic` is `None`:
       - If `!self.mic.is_starting() && self.mic.state != StreamSignalState::BlockedRoute`:
         - If `matches!(self.mic.state, StreamSignalState::LatchedError)`: **DO NOT CLEAR** (keep `LatchedError` until user action or reconnect!).
         - If `matches!(self.mic.state, StreamSignalState::Backoff { .. })`: clear to `Idle` ONLY if `rev_advanced` is true.
         - Otherwise (`Running` or `Idle`): set `self.mic.state = StreamSignalState::Idle`.
     - Apply the exact same logic to `running.playback` (`Some(epoch)` resets `busy_attempts = 0`; `None` never clears `LatchedError`; clears `Backoff` only on `rev_advanced`).
  6. In `reply_for_kind` (`:2525-2585`):
     - For `InFlightKind::StartMic`:
       - On `ServerReply::Error { code }`:
         ```rust
         Code::Busy => {
             let attempt = self.mic.busy_attempts;
             self.mic.busy_attempts = attempt.saturating_add(1);
             StreamSignalState::Backoff {
                 attempt,
                 retry_at: MonoMs(now.0.saturating_add(start_retry_delay(attempt).0)),
             }
         }
         ```
       - On non-error reply (`_ =>`): **FIX #5 residual!** If `matches!(self.mic.state, StreamSignalState::Starting { req: r, .. } if r == req)` (meaning `adopt_status` ran above and did NOT set `Running`, e.g., desktop replied `Status { running.mic: None }` or an unexpected reply), transition `self.mic.state = StreamSignalState::Idle;` so the track NEVER wedges in `Starting`!
     - Apply the exact same two fixes (`busy_attempts` escalation AND non-error `Starting` un-wedging) to `InFlightKind::StartPlayback`!

#### Task 1.3 — Fix `adopt_ownership(!owned)` Stage Wedge & `UserStop`-During-`Acquire` Lease Leak (#15, #16, B1)
- **Where:** `crates/state/src/phone.rs:1075-1079`, `1365-1431`, `1627-1693`, `2449-2468`.
- **Exact changes:**
  1. In `adopt_ownership` (`:2460-2467`):
     ```rust
     if newer {
         let owned = ownership.owned_by_self();
         self.ownership = Some(ownership);
         if !owned {
             self.mic.reset_desktop_state();
             self.playback.reset_desktop_state();
             if self.stage == IntentStage::StartingStreams {
                 self.stage = IntentStage::Synced;
             }
         }
     }
     ```
  2. Fix `UserStop` while `Acquire` is in flight (#15):
     - In `user_stop` (`:1407-1431`), BEFORE setting `self.stage = IntentStage::Synced` and retaining `in_flight`:
       - Capture `let was_acquiring = self.stage == IntentStage::Acquiring || self.has_inflight(InFlightKind::Acquire);`
     - Bump `self.session_gen = self.session_gen.saturating_add(1);`.
     - Retain `StopMic | StopPlayback | Release` in `self.in_flight` AND update each retained RPC's `rpc.session_gen = self.session_gen;` so `has_inflight` continues guarding against duplicate `Stop`/`Release` across repeated `UserStop` calls (#16)!
     - Pass `was_acquiring` to `stop_active_streams(now, was_acquiring, fx)`:
       - In `stop_active_streams`, release if `(self.owned_by_self() || was_acquiring) && !self.has_inflight(InFlightKind::Release)`:
         - If `let Some(current) = self.ownership.take()`: raise `self.min_ownership_gen = Generation(current.generation.0.saturating_add(1))`.
         - Send `ClientMessage::Release {}`!
         - (Why safe: QUIC control stream is strictly FIFO; if the desktop granted the in-flight `Acquire`, `Release` arrives immediately after it and frees the lease; if `Acquire` failed, `Release` is a harmless no-op.)
  3. Defense-in-depth in `reconcile` (`:1627-1693`):
     - If `!self.intent.is_active() && self.owned_by_self() && !self.has_inflight(InFlightKind::Release)`: call `self.stop_active_streams(now, false, fx);`! This guarantees a stopped phone NEVER holds a desktop lease even if a `ServerPush::Ownership(OwnedBySelf)` arrives after stop!

#### Task 1.4 — Fix Partial-Open Audio Faults & `HardwareAudioState::Open { false, false }` (#2, #14, B3)
- **Where:** `crates/state/src/phone.rs:979-1022`, `1875-1936`.
- **Exact changes:**
  1. In `direction_view(&self, stream: Stream)` (`:979-1022`):
     ```rust
     let wanted = match stream {
         Stream::Mic => self.intent.mic_wanted(),
         Stream::Playback => self.intent.playback_effective(),
     };
     if !wanted {
         return DirectionView::Stopped;
     }
     let effective = match stream {
         Stream::Mic => self.intent.mic_effective(),
         Stream::Playback => self.intent.playback_effective(),
     };
     // Surface latched audio faults even while soft-muted (#14).
     if matches!(&self.error, Some(Failure::AudioFault { stream: fault }) if *fault == stream) {
         return DirectionView::Error(Failure::AudioFault { stream });
     }
     if self.audio_failures.contains(stream) {
         let err = match &self.error {
             Some(Failure::AudioUnavailable) => Failure::AudioUnavailable,
             _ => Failure::AudioFault { stream },
         };
         return DirectionView::Error(err);
     }
     if !effective {
         return DirectionView::Stopped;
     }
     ```
     Then keep the existing `connected && hw_open && track.running_epoch().is_some() => Running`, `opening || track.is_starting() => Starting`, and `ComputerRefused => Error` checks!
  2. In `on_audio_opened` (`:1875-1936`):
     - For the mismatch arm (`_ =>`, `:1891-1903`):
       - If `(has_mic || has_playback)` and `matches!(self.hardware, HardwareAudioState::Closed)` -> emit `CloseAudio` and transition to `Closing` (keep existing behavior).
       - Note: when `hardware` is `Closing`, a `CloseAudio` is already in-flight in the FIFO actor behind the stale open; when `hardware` is `Opening { op: newer }`, the actor's `Open` drops any existing backend before opening AND Wave 3's `latest_audio_op` guard drops the stale backend immediately before emitting `AudioOpened`.
     - Replace the `if ... else if ...` block (`:1905-1920`) with independent checks so dual failure marks BOTH directions:
       ```rust
       let mic_failed = want_mic && !has_mic;
       let playback_failed = want_playback && !has_playback;
       if mic_failed {
           self.audio_failures.mark_stream(Stream::Mic);
       }
       if playback_failed {
           self.audio_failures.mark_stream(Stream::Playback);
       }
       if mic_failed && playback_failed {
           self.error = Some(Failure::AudioUnavailable);
       } else if mic_failed {
           self.error = Some(Failure::AudioFault { stream: Stream::Mic });
       } else if playback_failed {
           self.error = Some(Failure::AudioFault { stream: Stream::Playback });
       } else if matches!(
           self.error,
           Some(Failure::AudioUnavailable | Failure::AudioFault { .. })
       ) {
           self.error = None;
       }
       if !has_mic && !has_playback {
           self.hardware = HardwareAudioState::Closed;
           return;
       }
       self.hardware = HardwareAudioState::Open {
           has_mic,
           has_playback,
           path,
       };
       ```

#### Task 1.5 — Fix Reconnect Candidate Rotation & `Ended` Backoff (#17)
- **Where:** `crates/state/src/phone.rs:641-666`, `1145-1151`, `1253-1323`, `1938-1975`, `2050-2134`.
- **Exact changes:**
  1. Add `failed_candidates: std::collections::BTreeSet<SocketAddr>` to `PhoneCore` (cleared in `advance_apply`, `user_select`, `user_forget`, `user_start`, `user_stop`, `user_disconnect`, and whenever every discovery candidate + verified endpoint has been tried so a new full cycle begins!).
  2. In `start_connecting` (`:1291-1323`):
     - Build candidate list for `selected`: all `discovery` candidates (newest first, `.iter().rev()`) followed by `selected.verified_endpoint()` (deduplicated).
     - Pick the first candidate NOT in `self.failed_candidates`.
     - If ALL candidates are in `self.failed_candidates`, clear `self.failed_candidates` and pick the first candidate (full rotation cycle!).
  3. Replace `prune_failed_candidate` calls (`:1261`, `:1954`) with `self.failed_candidates.insert(failed_endpoint);` — this preserves discovery entries for later cycles while guaranteeing every bad candidate is rotated past to the next candidate and finally to `verified_endpoint`!
  4. In `on_disconnected` (`:2114-2126`, `CloseCode::Ended`):
     ```rust
     if self.intent.is_active() && self.registry.selected().is_some() {
         let delay_attempt = self.reconnect_attempt;
         self.reconnect_attempt = self.reconnect_attempt.saturating_add(1);
         self.set_lifecycle(
             ConnLifecycle::Reconnecting {
                 attempt: delay_attempt,
                 retry_at: MonoMs(
                     now.0.saturating_add(reconnect_delay(delay_attempt, self.jitter_sample).0),
                 ),
             },
             fx,
         );
     }
     ```
     - Trace: After a healthy session (`advance_apply` reset `reconnect_attempt = 0`), the first `Ended` retries at `attempt = 0` (500–749 ms) and increments `reconnect_attempt` to `1`. If the reconnect connects and immediately dies with `Ended` before `advance_apply` finishes, the next retry uses `attempt = 1` (1000–1249 ms), then `2`, `3`, ..., capped at 15 s! No infinite 1 s spin, and fast first recovery after healthy disconnects!

#### Task 1.6 — Harden `crates/state/src/desktop.rs` (#8, #9, #22)
- **Where:** `crates/state/src/desktop.rs:184-186`, `485-515`, `690-715`, `764-785`, `800-864`, `1948-1991`.
- **Exact changes:**
  1. Add a read-only trust accessor on `DesktopCore` so `coordinator.rs` can delete its duplicate `State.trust` shadow (#8, #22):
     ```rust
     pub fn trust(&self) -> &TrustStore {
         &self.trust
     }
     ```
  2. In `trust_persisted` (`:1953-1956`), preserve any newer `last_seen` timestamps applied by `touch_persisted` while the commit was in flight (#8 minor edge):
     ```rust
     if result.is_ok() && commit.trust_gen == self.trust_gen {
         let mut merged = commit.next_trust;
         for existing in self.trust.phones() {
             let fp = existing.fingerprint();
             if let Some(updated) = merged.phones().iter().find(|p| p.fingerprint() == fp)
                 && existing.last_seen().0 > updated.last_seen().0
                 && let Some(next) = merged.set_last_seen(&fp, existing.last_seen())
             {
                 merged = next;
             }
         }
         self.trust = merged;
         self.trust_gen = self.trust_gen.saturating_add(1);
         ...
     }
     ```
  3. Defense-in-depth in `abort_pairing` (`:826-864`, #22):
     - Before emitting `CloseConnection` and removing `pending.conn` from `self.connections`/`self.peers`, check `let is_session_conn = self.connections.get(&pending.conn).is_some_and(|i| i.used_for_session);` and only emit `CloseConnection` / remove `connections`/`peers` when `!is_session_conn`!
  4. Add unit tests in `crates/state/src/phone.rs` for:
     - `busy_backoff_escalates_250_500_1000_2000_and_resets_on_running`
     - `latched_error_survives_revision_bump_until_user_start`
     - `ownership_loss_resets_stage_so_takeover_succeeds`
     - `user_stop_during_in_flight_acquire_emits_release`
     - `muted_partial_open_exposes_audio_fault_in_direction_view_and_dual_fail_closes_hw`
     - `reconnect_rotates_candidates_and_backs_off_on_flapping_ended`
     - `status_none_reply_to_start_unwedges_starting_state`

#### Wave 1 Verification Gate
```sh
cargo test -p omamic-state --locked
cargo clippy -p omamic-state --all-targets --locked -- -D warnings
```
All tests in `omamic-state` (including `model_sim`) MUST pass with zero warnings before proceeding to Wave 2.

---

### WAVE 2 — Clean Up `crates/core` (#19, #28, #29)

**Allowed files:**
- `crates/core/src/transport.rs`
- `crates/core/src/protocol.rs`
- `crates/core/src/lib.rs`
- `crates/core/src/pairing_uri.rs` (**DELETE**)
- `crates/core/tests/secure_peers.rs`

#### Task 2.1 — Typed `ControlError` for Clean EOF vs. Mid-Frame Truncation (#19)
- **Where:** `crates/core/src/transport.rs:563-642`.
- **Action:**
  1. Add public `ControlError` enum in `crates/core/src/transport.rs`:
     ```rust
     #[derive(Clone, Copy, Debug, PartialEq, Eq)]
     pub enum ControlError {
         /// Clean stream FIN at a record boundary (`filled == 0`).
         Closed,
         /// Stream FIN mid-record (`filled > 0`: truncated length prefix or payload).
         Truncated,
         /// Rate limit or framing error.
         Protocol(&'static str),
     }

     impl std::fmt::Display for ControlError {
         fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
             match self {
                 Self::Closed => f.write_str("control closed"),
                 Self::Truncated => f.write_str("control truncated"),
                 Self::Protocol(reason) => f.write_str(reason),
             }
         }
     }

     impl std::error::Error for ControlError {}
     ```
  2. In `Control::fill_to` (`transport.rs:617-620`):
     ```rust
     Ok(Ok(None)) => {
         self.poison();
         if self.filled == 0 {
             return Err(Box::new(ControlError::Closed));
         } else {
             return Err(Box::new(ControlError::Truncated));
         }
     }
     ```
  3. Add unit/integration tests in `crates/core/tests/secure_peers.rs` (or `transport.rs` unit tests):
     - Peer sends valid frame then FIN → next `read_frame()` returns `Err` whose `downcast_ref::<ControlError>() == Some(&ControlError::Closed)`.
     - Peer sends 2 bytes of a 4-byte length prefix then FIN → `read_frame()` returns `Err` whose `downcast_ref::<ControlError>() == Some(&ControlError::Truncated)`.
     - Peer sends a 4-byte length prefix claiming 10 bytes, sends 4 bytes of payload, then FIN → `read_frame()` returns `Err` whose `downcast_ref::<ControlError>() == Some(&ControlError::Truncated)`.

#### Task 2.2 — Fix Stale `protocol::ALPN` & Remove Legacy v2 Transport Wrappers (#28)
- **Where:** `crates/core/src/protocol.rs:8`, `crates/core/src/transport.rs:13-33, 248-254, 331-337, 400-406`, `crates/core/tests/secure_peers.rs`.
- **Action:**
  1. In `crates/core/src/protocol.rs:8`:
     ```rust
     pub const ALPN: &[u8] = omamic_state::wire::ALPN;
     ```
  2. In `crates/core/src/transport.rs`: remove the duplicate legacy wrappers (`server`, `client`, `provisional_client`, `server_endpoint`, `client_endpoint`) that previously passed `omamic/2`, leaving only the canonical `*_v3` functions (or make `server`/`client`/`provisional_client` delegate directly to `*_v3` — deleting them and updating `crates/core/tests/secure_peers.rs` to call `server_v3`, `client_v3`, `server_endpoint_v3`, `client_endpoint_v3` is cleaner and leaves zero legacy surface!).
  3. Update `crates/core/tests/secure_peers.rs` to call the `*_v3` constructors. Add an assertion `assert_eq!(omamic_core::protocol::ALPN, omamic_state::wire::ALPN);`.

#### Task 2.3 — Delete Duplicate `crates/core/src/pairing_uri.rs` (#29)
- **Where:** `crates/core/src/pairing_uri.rs`, `crates/core/src/lib.rs:2`.
- **Action:**
  1. Remove `pub mod pairing_uri;` from `crates/core/src/lib.rs`.
  2. Delete `crates/core/src/pairing_uri.rs`.
  3. Verify with `rg "omamic_core::pairing_uri"` that zero callers remain.

#### Wave 2 Verification Gate
```sh
cargo test -p omamic-state -p omamic-core --locked
cargo clippy -p omamic-state -p omamic-core --all-targets --locked -- -D warnings
```

---

### WAVE 3 — Fix `crates/phone` (`engine.rs`, `oboe_actor.rs`, `failure.rs`, `audio.rs`)

**Allowed files:**
- `crates/phone/src/failure.rs`
- `crates/phone/src/oboe_actor.rs`
- `crates/phone/src/engine.rs`
- `crates/phone/src/audio.rs` (only if needed for RT silence clarity)

**Goal:** Restore full workspace compilation AND fix **#1, #2, #3, #19 (engine side), #20 (Rust side), #30 (Rust side), #31 (engine side), #32 (engine side), #33 (actor)** from first principles.

#### Task 3.1 — Lossless UniFFI `Failure` Mapping (#30, #32)
- **Where:** `crates/phone/src/failure.rs`.
- **Exact changes:**
  1. Add `PairOutcome` enum and `Failure::LocalStorageFailed`, and give `Failure::PairingFailed` its typed `outcome: PairOutcome`:
     ```rust
     #[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
     pub enum PairOutcome {
         Busy,
         Full,
         Cancelled,
     }
     ```
     In `pub enum Failure`:
     - Keep `PairingRejected,` (now actually produced for `PairFinalOutcome::Declined`!).
     - Keep `PairingTimedOut,` (produced for `StateFailure::PairingTimedOut` AND `PairFinalOutcome::Expired`!).
     - Change `PairingFailed,` → `PairingFailed { outcome: PairOutcome },`.
     - Add `LocalStorageFailed,`.
  2. In `impl From<StateFailure> for Failure`:
     ```rust
     StateFailure::LocalStorageFailed => Failure::LocalStorageFailed,
     StateFailure::PairingFailed { outcome } => match outcome {
         PairFinalOutcome::Declined => Failure::PairingRejected,
         PairFinalOutcome::Expired => Failure::PairingTimedOut,
         PairFinalOutcome::Busy => Failure::PairingFailed { outcome: PairOutcome::Busy },
         PairFinalOutcome::Full => Failure::PairingFailed { outcome: PairOutcome::Full },
         PairFinalOutcome::Cancelled | PairFinalOutcome::Committed => {
             Failure::PairingFailed { outcome: PairOutcome::Cancelled }
         }
     },
     ```
  3. Update `crates/phone/src/failure.rs` unit tests (`every_state_failure_variant_maps_exhaustively`) to cover `StateFailure::LocalStorageFailed` AND every `PairFinalOutcome` (`Declined`, `Expired`, `Busy`, `Full`, `Cancelled`).

#### Task 3.2 — Generation-Guarded Silence Kill-Switch, Non-Leaking Open/Close, Cleared Telemetry, & Tick/Playback Fairness (`oboe_actor.rs`) (#1, #2, #3, #20, #33)
- **Where:** `crates/phone/src/oboe_actor.rs`.
- **Exact changes:**
  1. **Shared audio control atomics & synchronized command gate:** Add `audio_gen: Arc<AtomicU64>` and `latest_audio_op: Arc<AtomicU64>` alongside `silenced: Arc<AtomicBool>` on `OboeHandle` and `Actor` (the RT audio callback continues reading ONLY lock-free `silenced: Arc<AtomicBool>`):
     - `OboeCmd::Open` carries `gen: u64`:
       ```rust
       Open {
           op: OpId,
           gen: u64,
           want_mic: bool,
           want_playback: bool,
           prefs: LocalAudioPrefs,
       }
       ```
     - Add helper methods on `OboeHandle`:
       - `pub fn set_latest_op(&self, op: OpId)` → `self.latest_audio_op.fetch_max(op.0, Ordering::AcqRel);`
       - `pub fn silence_and_invalidate(&self)` → sets `self.silenced.store(true, Ordering::Release)` and `self.audio_gen.fetch_add(1, Ordering::AcqRel)`.
  2. **NEVER clear `silenced` inside `OboeCmd::Open` (`oboe_actor.rs:490`)!**
     - **DELETE line 490** (`self.silenced.store(false, Ordering::Release);`).
     - In `Actor::handle(OboeCmd::Open { op, gen, want_mic, want_playback, prefs })`:
       - Define staleness predicate:
         ```rust
         let is_stale = |op: OpId, gen: u64| {
             op.0 < self.latest_audio_op.load(Ordering::Acquire)
                 || gen != self.audio_gen.load(Ordering::Acquire)
                 || self.silenced.load(Ordering::Acquire)
         };
         ```
       - **Pre-open staleness gate:**
         ```rust
         self.close_backend().await;
         if is_stale(op, gen) {
             // Do NOT emit AudioOpened or AudioOpenFailed:
             // - If op < latest_audio_op, PhoneCore already left Opening { op }.
             // - If gen != audio_gen or silenced, Cmd::Stop / Cmd::Disconnect /
             //   Cmd::Shutdown is already queued FIFO on cmd_tx and will emit CloseAudio
             //   (or exit the loop), avoiding any spurious Failure::Cancelled or reconcile bounce.
             return true;
         }
         ```
       - Run `spawn_blocking(move || open_and_start(prefs, want_mic, want_playback, silenced)).await`.
       - **Post-open staleness gate (fixes #2 & #3 backend leak!):**
         - If `Ok(Ok((backend, has_mic, has_playback)))`:
           - Re-check `if is_stale(op, gen)`:
             - Immediately drop `backend` on a blocking thread (`let _ = tokio::task::spawn_blocking(move || drop(backend)).await;`), NEVER store in `self.backend`, and return `true` without emitting `AudioOpened`!
           - Otherwise store `self.backend = Some(backend)`, install receiver, and report `PhoneEvent::AudioOpened { op, has_mic, has_playback }`.
  3. **Gate ALL actor capture/encode/send paths on `silenced` (#3):**
     - In `drain_capture(&mut self)` (`:390-404`):
       ```rust
       let Some(backend) = &mut self.backend else { return; };
       let mut blocks = Vec::new();
       while let Some(captured) = backend.capture() {
           blocks.push(captured);
       }
       if self.silenced.load(Ordering::Acquire) {
           self.pending.clear();
           self.shared.level.store(0, Ordering::Relaxed);
           return;
       }
       for captured in blocks {
           if self.silenced.load(Ordering::Acquire) {
               self.pending.clear();
               self.shared.level.store(0, Ordering::Relaxed);
               return;
           }
           if captured.gap {
               self.pending.clear();
           }
           self.pump_samples(&captured.samples[..captured.len]).await;
       }
       ```
     - In `pump_frame(&mut self, frame: &[f32])` (`:345-388`): at the very top:
       ```rust
       if self.silenced.load(Ordering::Acquire) {
           self.pending.clear();
           self.shared.level.store(0, Ordering::Relaxed);
           return;
       }
       ```
     - In `on_tick(&mut self)` (`:462-474`, `#[cfg(test)]` Null pump): gate on `!self.silenced.load(Ordering::Acquire)`.
     - In `OboeHandle::shutdown(&mut self)` (`:697-708`): call `self.silence_and_invalidate();` BEFORE sending `OboeCmd::Shutdown`!
  4. **Clear stale shared telemetry & stream state in `close_backend()` (#3, #20):**
     - Inside `close_backend(&mut self)` (`:268-286`):
       - Keep `accumulated_capture_drops` monotonic (existing test relies on this).
       - Clear:
         ```rust
         self.pending.clear();
         self.encoder = None;
         self.mic_epoch = None;
         self.playback_epoch = None;
         self.fault_reported = false;
         self.shared.level.store(0, Ordering::Relaxed);
         self.shared.callback_frames.store(0, Ordering::Relaxed);
         *lock_unpoisoned(&self.shared.info) = None;
         *lock_unpoisoned(&self.shared.listening) = ListeningStats::default();
         ```
     - Drain playback queue in `close_backend()` (`while self.playback_rx.try_recv().is_ok() {}`) so stale playback packets from the previous session aren't pushed into a newly opened backend.
  5. **Fix tick bursts & biased select playback starvation (#33):**
     - At `oboe_actor.rs:585`:
       ```rust
       let mut tick = tokio::time::interval(Duration::from_millis(5));
       tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
       ```
     - Inside the `_ = tick.tick()` arm (`:599-602`), drain up to 16 immediately-ready playback packets (`for _ in 0..16 { match self.playback_rx.try_recv() { Ok(bytes) => self.push_playback(&bytes), Err(_) => break } }`) BEFORE `self.drain_capture().await; self.on_tick().await;`. Keep `cmd = self.rx.recv()` as the FIRST arm in `biased; select!` so control commands are never starved!

#### Task 3.3 — Fix `crates/phone/src/engine.rs` (#1, #3, #19, #20, #31, #32)
- **Where:** `crates/phone/src/engine.rs`.
- **Exact changes:**
  1. **Remove dead `gain_db` and `voice` from `AudioSettings` (#31):**
     - Remove `pub gain_db: i8` and `pub voice: VoiceSettings` from `pub struct AudioSettings` (`:103-143`).
     - Update `start_event(settings: &AudioSettings)` (`:308-319`) to populate `AudioRouteConfig` with `AudioPathPrefs`:
       ```rust
       fn start_event(settings: &AudioSettings) -> PhoneEvent {
           PhoneEvent::UserStart {
               takeover: settings.takeover.map(Generation),
               mic: settings.mic,
               muted: settings.muted,
               playback: settings.playback,
               config: AudioRouteConfig {
                   path: omamic_state::phone::AudioPathPrefs {
                       input: settings.input,
                       source: settings.source,
                       output: settings.output,
                       raw_supported: settings.raw_supported,
                   },
               },
           }
       }
       ```
  2. **Include `raw_supported` in `changes_audio_path` (#1):**
     - At `engine.rs:154-160`:
       ```rust
       #[uniffi::export]
       pub fn changes_audio_path(current: AudioSettings, next: AudioSettings) -> bool {
           current.mic != next.mic
               || current.playback != next.playback
               || current.source != next.source
               || current.input != next.input
               || current.output != next.output
               || current.raw_supported != next.raw_supported
       }
       ```
     - Update `changes_audio_path_only_when_the_open_device_changes` test (`:2147-2188`) to assert `raw_supported: true` DOES return `true` (and remove deleted `gain_db`/`voice` fields).
  3. **Use `PhoneEffect::OpenAudio.config.path` directly instead of shadow `self.prefs` (#1):**
     - Replace `prefs: LocalAudioPrefs` on `EngineLoop` (`:890`) with `playback_gain: f32` (default `1.0`) and `active_audio_gen: u64` (default `0`).
     - In `Cmd::Start { settings, gen }`:
       - `self.playback_gain = clamp_gain(settings.playback_gain);`
       - `self.active_audio_gen = gen;`
       - `self.oboe.send(OboeCmd::SetGain(self.playback_gain));`
       - `self.oboe.send(OboeCmd::SetMuted(settings.muted));`
       - `self.apply(start_event(&settings));`
     - In `EngineLoop::execute(PhoneEffect::OpenAudio { op, want_mic, want_playback, config })` (`:999-1011`):
       ```rust
       self.oboe.set_latest_op(op);
       self.oboe.send(OboeCmd::Open {
           op,
           gen: self.active_audio_gen,
           want_mic,
           want_playback,
           prefs: LocalAudioPrefs {
               input: config.path.input,
               source: config.path.source,
               output: config.path.output,
               raw_supported: config.path.raw_supported,
               playback_gain: self.playback_gain,
           },
       });
       ```
     - In `EngineLoop::execute(PhoneEffect::CloseAudio { op })` (`:1012-1014`):
       ```rust
       self.oboe.set_latest_op(op);
       self.oboe.send(OboeCmd::Close { op });
       ```
  4. **Wire generation-guarded kill-switch into `PhoneEngine::start`, `stop`, `disconnect`, `shutdown`, and `run_loop` teardown (#3):**
     - Store `audio_gen: Arc<AtomicU64>` (shared with `OboeHandle`/`Actor` via `spawn_with_shared_controls`) AND `gate_lock: Mutex<bool>` (`bool` = `shutting_down`, default `false`) on `PhoneEngine`.
     - **Critical invariant:** Hold `gate_lock` across BOTH the `(silenced, audio_gen)` update AND the non-blocking `cmd_tx.send(...)` call! Because `UnboundedSender::send` is O(1) and never awaits, holding `gate_lock` guarantees that `audio_gen` order and `cmd_tx` FIFO order are strictly identical even under concurrent `start()`/`stop()`/`shutdown()` calls, and ensures a late `start()` after `shutdown()` can NEVER clear `silenced`!
     - In `PhoneEngine::start(&self, settings: AudioSettings)`:
       ```rust
       let shutting_down = lock_unpoisoned(&self.gate_lock);
       if *shutting_down {
           return;
       }
       if settings.mic || settings.playback {
           // Bump audio_gen ONLY on a silenced -> active transition so two
           // back-to-back Start calls without a Stop do not invalidate each other.
           let gen = if self.silenced.swap(false, Ordering::AcqRel) {
               self.audio_gen.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
           } else {
               self.audio_gen.load(Ordering::Acquire)
           };
           self.send(Cmd::Start { settings, gen });
       } else {
           self.silenced.store(true, Ordering::Release);
           self.audio_gen.fetch_add(1, Ordering::AcqRel);
           self.send(Cmd::Stop);
       }
       ```
     - In `PhoneEngine::stop(&self)`:
       ```rust
       let _guard = lock_unpoisoned(&self.gate_lock);
       self.silenced.store(true, Ordering::Release);
       self.audio_gen.fetch_add(1, Ordering::AcqRel);
       self.send(Cmd::Stop);
       ```
     - In `PhoneEngine::disconnect(&self)`:
       ```rust
       let _guard = lock_unpoisoned(&self.gate_lock);
       self.silenced.store(true, Ordering::Release);
       self.audio_gen.fetch_add(1, Ordering::AcqRel);
       self.send(Cmd::Disconnect);
       ```
     - In `PhoneEngine::shutdown(&self)` (`:850-864`):
       - **FIRST:** Acquire `gate_lock`, mark `*shutting_down = true`, set `self.silenced.store(true, Ordering::Release)`, bump `self.audio_gen.fetch_add(1, Ordering::AcqRel)`, send `Cmd::Shutdown`, drop `gate_lock`, then join the worker thread!
     - In `run_loop` teardown (`:1542-1555`):
       1. Immediately call `state.oboe.silence_and_invalidate();`.
       2. Call `state.oboe.shutdown().await;` **FIRST** (before waiting on connections!).
       3. Close all connections concurrently (send `ConnCmd::Close` to all, then await all `handle.task` concurrently under one single 1 s timeout instead of sequential `1 s * N`!).
  5. **Typed EOF classification (#19):**
     - Replace `is_clean_control_eof` (`:1268-1274`) with:
       ```rust
       fn is_clean_control_eof(error: &(dyn std::error::Error + 'static)) -> bool {
           std::iter::successors(Some(error), |e| e.source()).any(|e| {
               e.downcast_ref::<transport::ControlError>()
                   == Some(&transport::ControlError::Closed)
           })
       }
       ```
  6. **Live `rtt_ms` refresh in `Published::current` (#20):**
     - Store `active_quinn: Arc<Mutex<Option<quinn::Connection>>>` shared between `EngineLoop` (updated in `sync_streams()`) and `Published`.
     - In `refresh(snapshot, shared, active_quinn)` (`:520-528`), also refresh `snapshot.rtt_ms`:
       ```rust
       if let Some(conn) = lock_unpoisoned(active_quinn).as_ref() {
           snapshot.rtt_ms = Some(conn.rtt().as_secs_f64() * 1000.0);
       } else {
           snapshot.rtt_ms = None;
       }
       ```
     - Keep `Published::offer` monotonic (`if snapshot.version < latest.version { return; }`).
  7. **Emit `PhoneEvent::RegistryPersisted { seq }` on save success (#32):**
     - In `persist_task` (`:1476-1487`):
       ```rust
       let succeeded = matches!(
           tokio::task::spawn_blocking(move || storage.save(blob)).await,
           Ok(Ok(()))
       );
       if succeeded {
           let _ = persist_evt.send(PhoneEvent::RegistryPersisted { seq });
       } else {
           let _ = persist_evt.send(PhoneEvent::RegistryPersistFailed { seq });
       }
       ```
  8. **Add Rust unit/integration tests in `crates/phone/src/{engine.rs, oboe_actor.rs}`:**
     - `start_with_changed_audio_path_reopens_hardware_including_raw_supported` (#1)
     - `shutdown_sets_silenced_immediately_and_stops_audio_before_conn_drain` (#3)
     - `queued_open_from_old_generation_does_not_clear_silenced_after_stop` (#3)
     - `silenced_actor_drops_buffered_capture_and_pending_samples_without_sending` (#3)
     - `close_backend_clears_shared_info_listening_callback_frames_and_level` (#20)
     - `truncated_control_stream_maps_to_failed_not_ended` (#19)
     - `registry_persist_failure_reports_local_storage_failed_and_clears_on_later_success` (#32)

#### Wave 3 Verification Gate
```sh
cargo test -p omamic-state -p omamic-core -p omamic-phone --locked
cargo clippy -p omamic-state -p omamic-core -p omamic-phone --all-targets --locked -- -D warnings
```

---

### WAVE 4 — Fix `crates/desktop` (`coordinator.rs`, `server.rs`)

**Allowed files:**
- `crates/desktop/src/coordinator.rs`
- `crates/desktop/src/server.rs`

**Goal:** Fix **#8 (coordinator side), #9 (runtime race B4 + test runtime), #22 (all 3 coordinator defects)**.

#### Task 4.1 — Eliminate Duplicate `State.trust` Shadow (`coordinator.rs`) (#8, #22)
- **Where:** `crates/desktop/src/coordinator.rs:259-275, 298-313, 402-408, 434-437, 619-652, 678-680`.
- **Exact changes:**
  1. Remove `trust: TrustStore` field from `struct State` (`:302`) and from `spawn(...)` (`:262`). Pass `trust` directly by value into `DesktopCore::new(config, trust)`.
  2. In `DesktopEffect::PersistTrust { op, trust }` (`:434-437`):
     ```rust
     DesktopEffect::PersistTrust { op, trust } => {
         self.persistence.save_trust(op, trust);
     }
     ```
     **DO NOT assign any coordinator copy here!** `DesktopCore` updates its internal `trust` ONLY when `DesktopEvent::TrustPersisted { op, result: Ok(()) }` succeeds.
  3. Replace ALL 4 reads of `self.trust` with `self.core.trust()`:
     - `RequestHumanApproval` (`:403`)
     - `CoordinatorInput::ForgetPeer` (`:622`) — clone the matched `(cert, name)` before calling `self.step(...)` so borrows don't conflict!
     - `CoordinatorInput::ForgetAll` (`:645`)
     - `CoordinatorInput::ListTrusted` (`:679`)

#### Task 4.2 — Split Preemptive Close vs. Graceful Drained Close + Reserved Terminal Slot (`coordinator.rs`) (#22)
- **Where:** `crates/desktop/src/coordinator.rs:283-297`, `364-395`, `590-618`, `777-904`.
- **Exact changes:**
  1. Replace `Outbound` + `ConnHandle` with separated record vs. preemptive-close channels:
     ```rust
     struct ConnHandle {
         quinn: quinn::Connection,
         remote_addr: std::net::SocketAddr,
         /// Dropping `out_tx` signals a graceful `CloseCode::Ended` close after draining all queued records.
         out_tx: mpsc::Sender<ServerRecord>,
         /// High-priority preemptive close (`Forgotten`, `Storage`, `Moved`, `Failed`).
         preempt_tx: Option<oneshot::Sender<CloseCode>>,
         task: JoinHandle<()>,
     }
     ```
     Channel capacity: `mpsc::channel::<ServerRecord>(33)` (32 normal slots + 1 slot reserved for terminal replies!).
  2. Helper `fn is_terminal_record(record: &ServerRecord) -> bool`:
     Returns `true` for `ServerRecord::Reply { message: ServerReply::PairFinal { .. } | ServerReply::Error { code: Code::Unauthorized }, .. }` or `ServerRecord::Push { message: ServerPush::PairFinal { .. } }`.
  3. In `DesktopEffect::Send { conn, record }` (`:368-382`):
     - If `!is_terminal_record(&record)` and `handle.out_tx.capacity() <= 1`: treat as stalled (do not consume the reserved terminal slot!):
       - Remove `conn`, send `CloseCode::Failed` on `preempt_tx`, close QUIC `CloseCode::Failed`, abort task.
     - Otherwise call `handle.out_tx.try_send(record)`. If it still fails (`Full` or `Closed`), remove `conn`, close `CloseCode::Failed`, abort task.
  4. In `DesktopEffect::CloseConnection { conn, code }` (`:383-394`):
     ```rust
     DesktopEffect::CloseConnection { conn, code } => {
         if let Some(mut handle) = self.connections.remove(&conn) {
             if code == CloseCode::Ended {
                 // Graceful close: drop `out_tx` so `run_connection` drains every
                 // already-queued record (e.g. PairFinal / Unauthorized), finishes
                 // the stream, waits up to 250 ms, then sends CloseCode::Ended.
                 drop(handle.out_tx);
                 // Keep preempt_tx dropped or untouched; do NOT abort handle.task!
                 let _ = handle.preempt_tx.take();
             } else {
                 // Preemptive close (Forgotten / Storage / Moved / Failed):
                 // bypass queued records and any blocked write immediately!
                 if let Some(tx) = handle.preempt_tx.take() {
                     let _ = tx.send(code);
                 }
                 handle.quinn.close(code.wire_value().into(), b"closed");
                 handle.task.abort();
             }
         }
     }
     ```
  5. In `run_connection` (`:777-904`):
     - Accept `mut out_rx: mpsc::Receiver<ServerRecord>` and `mut preempt_rx: oneshot::Receiver<CloseCode>`.
     - Track `preempted = false` (or `let mut preempt_rx = std::pin::pin!(preempt_rx);` — wait: if `preempt_tx` is dropped on graceful close, `preempt_rx` resolves to `Err(RecvError)`! So only poll `preempt_rx` while `preempt_open == true`, and on `Err(_)` set `preempt_open = false` and continue draining `out_rx`!).
     - In the `loop`:
       ```rust
       tokio::select! {
           biased;
           res = &mut preempt_rx, if preempt_open => {
               match res {
                   Ok(code) => {
                       conn.close(code.wire_value().into(), b"closed");
                       break;
                   }
                   Err(_) => preempt_open = false,
               }
           }
           record = out_rx.recv() => {
               let Some(record) = record else {
                   // Coordinator dropped `out_tx` for graceful CloseCode::Ended.
                   let _ = control.send.finish();
                   let _ = tokio::time::timeout(
                       Duration::from_millis(250),
                       control.send.stopped(),
                   ).await;
                   conn.close(CloseCode::Ended.wire_value().into(), b"closed");
                   break;
               };
               let framed = match wire::encode_server(&record) {
                   Ok(framed) => framed,
                   Err(_) => continue,
               };
               // Race the write against preemptive close AND WRITE_TIMEOUT!
               let write_outcome = tokio::select! {
                   biased;
                   res = &mut preempt_rx, if preempt_open => {
                       match res {
                           Ok(code) => {
                               conn.close(code.wire_value().into(), b"closed");
                               break;
                           }
                           Err(_) => {
                               preempt_open = false;
                               tokio::time::timeout(WRITE_TIMEOUT, control.write_frame(&framed[4..])).await
                           }
                       }
                   }
                   w = tokio::time::timeout(WRITE_TIMEOUT, control.write_frame(&framed[4..])) => w,
               };
               if !matches!(write_outcome, Ok(Ok(()))) {
                   conn.close(CloseCode::Failed.wire_value().into(), b"write");
                   break;
               }
           }
           frame = control.read_frame() => { ... }
           _reason = conn.closed() => break,
       }
       ```

#### Task 4.3 — Serialize Desktop Audio Release & Force-Reset (`server.rs` & `coordinator.rs`) (#9, B4)
- **Where:** `crates/desktop/src/server.rs:268-283`, `341-440`, `732-743`, `807-817`, and `crates/desktop/src/coordinator.rs:944-1128`.
- **Exact changes in `crates/desktop/src/server.rs`:**
  1. Add an active-release tracker to `LiveCoordinatorRuntime`:
     ```rust
     struct ActiveRelease {
         session_op: OpId,
         force_tx: watch::Sender<bool>,
     }
     ```
     Add field `active_release: Arc<Mutex<Option<ActiveRelease>>>` to `LiveCoordinatorRuntime` and `ReleaseParts`.
  2. In `LiveCoordinatorRuntime::release_session_hardware(&self, tx, session_op, force)`:
     ```rust
     let force_rx = {
         let mut active = lock(&self.active_release);
         if let Some(current) = active.as_ref()
             && current.session_op == session_op
         {
             if force {
                 let _ = current.force_tx.send(true);
             }
             return; // Already being released by the single owner task!
         }
         let (force_tx, force_rx) = watch::channel(force);
         *active = Some(ActiveRelease { session_op, force_tx });
         force_rx
     };
     let parts = ReleaseParts::from_runtime(self);
     let tx = tx.clone();
     tokio::spawn(async move {
         release_inner(parts, tx, session_op, force_rx).await;
     });
     ```
  3. In `force_reset_audio_hardware(&self, tx, session_op)`:
     - Simply call `self.release_session_hardware(tx, session_op, true);`!
  4. In `release_inner(parts, tx, session_op, mut force_rx: watch::Receiver<bool>)`:
     - When `let Some(mut pump) = taken_pump`:
       - If `*force_rx.borrow()` is already `true` → call `pump.abort()` immediately and await `rig_return_rx` (2 s timeout).
       - Else race `pump.shutdown()` against `force_rx.changed()` (when `*force_rx.borrow()` becomes `true`) AND 2 s timeout:
         - If `force_rx` flips to `true` mid-shutdown, immediately call `pump.abort()` and await `rig_return_rx` (2 s timeout)!
     - Restore `rig` into `parts.rig` (or `parts.trip_fatal(); return;` if `had_pump && rig.is_none()`).
     - Clear `active_release` if `session_op` matches (`let mut active = lock(&parts.active_release); if active.as_ref().is_some_and(|r| r.session_op == session_op) { *active = None; }`).
     - ONLY THEN emit `DesktopEvent::AudioHardwareReleased { session_op }`!
- **Exact changes in `crates/desktop/src/coordinator.rs` (`FakeRuntime` & tests):**
  1. Add `pub(crate) force_resets: Vec<OpId>` to `Records` and make `FakeRuntime::force_reset_audio_hardware` record `session_op` and honor `self.release_gate` (not auto-acking immediately) so coordinator tests can verify `LeaseState::Resetting` rejects `Acquire` until hardware release completes!
  2. Add coordinator integration tests in `crates/desktop/src/coordinator.rs`:
     - `failed_trust_persist_does_not_leak_phone_into_list_trusted_or_forget` (#8, #22)
     - `graceful_ended_close_flushes_final_record_even_when_32_records_queued` (#22)
     - `preemptive_forgotten_close_preempts_queued_records` (#22)
     - `handover_timeout_keeps_lease_resetting_until_force_reset_ack` (#9)

#### Wave 4 Verification Gate
```sh
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all -- --check
```
At the end of Wave 4, **the ENTIRE Rust workspace compiles cleanly and all Rust tests pass!**

---

### WAVE 5 — Fix Android App & Build (`android/app/src/main/...`, `build.gradle.kts`, `strings.xml`)

**Allowed files:**
- `android/app/build.gradle.kts`
- `android/app/src/main/res/values/strings.xml`
- `android/app/src/main/res/values-es/strings.xml`
- `android/app/src/main/java/audio/omamic/Failures.kt`
- `android/app/src/main/java/audio/omamic/IdentityStore.kt`
- `android/app/src/main/java/audio/omamic/OmamicApplication.kt`
- `android/app/src/main/java/audio/omamic/PermissionGate.kt`
- `android/app/src/main/java/audio/omamic/Connectivity.kt`
- `android/app/src/main/java/audio/omamic/MainActivity.kt`
- `android/app/src/main/java/audio/omamic/SessionService.kt`
- `android/app/src/main/java/audio/omamic/SessionController.kt`
- `android/app/src/main/java/audio/omamic/SessionUi.kt` (only if needed for helper methods)

**Goal:** Fix **#10, #11, #12, #13, #20 (Android), #23, #24, #25, #26, #27, #30 (Android), #31 (Android), #32 (Android), #33 (Android), B5, B6**.

#### Task 5.1 — Fix `android/app/build.gradle.kts` Rust Input Tracking (B5)
- **Where:** `android/app/build.gradle.kts:225-226` and `301-302`.
- **Action:** Add `fileTree("../../crates/state")` to `rustInputs.from(...)` in BOTH `registerRustTask` (`BuildRust`) AND `hostLibrary` (`BuildHostLibrary`).
- Regenerate UniFFI bindings right after (or let `:app:testFossDebugUnitTest` run `generateBindingsDebug` + `buildHostLibrary`).

#### Task 5.2 — Localized Strings & Exhaustive `Failures.kt` (#30, #32, #33, B6)
- **Where:** `values/strings.xml`, `values-es/strings.xml`, `Failures.kt`.
- **Exact changes:**
  1. In `values/strings.xml`:
     - Add `<string name="notification_unmute">Unmute microphone</string>` next to `notification_mute` (`:250`).
     - Add `<string name="failure_local_storage_failed">Could not save your paired computer on this phone. Check free storage and try again.</string>` near `failure_desktop_storage_failed` (`:292`).
  2. In `values-es/strings.xml`:
     - Add `<string name="notification_unmute">Activar micrófono</string>` next to `notification_mute` (`:212`).
     - Add `<string name="failure_local_storage_failed">No se pudo guardar la computadora vinculada en este teléfono. Revisa el espacio disponible e inténtalo de nuevo.</string>` near `failure_desktop_storage_failed` (`:255`).
     - Fix `values-es/strings.xml:259-261` so format placeholders match English (`values/strings.xml:297-299`) (B6):
       - `failure_pairing_unavailable`: `La vinculación no está disponible en %1$s. Inténtalo de nuevo en un momento.`
       - `failure_pairing_declined`: `Se rechazó la vinculación en %1$s.`
       - `failure_pairing_full`: `%1$s alcanzó el límite de teléfonos vinculados. Quita un teléfono en la computadora.`
  3. In `Failures.kt`:
     - Import `audio.omamic.native.PairOutcome`.
     - Map `is Failure.LocalStorageFailed -> FailureSurface(text(R.string.failure_local_storage_failed), FailureKind.BANNER, FailureAction.RETRY)`.
     - Map `is Failure.PairingFailed ->`:
       ```kotlin
       is Failure.PairingFailed ->
           when (failure.outcome) {
               PairOutcome.BUSY ->
                   FailureSurface(hostText(R.string.failure_pairing_unavailable), FailureKind.INLINE, FailureAction.TRY_AGAIN)
               PairOutcome.FULL ->
                   FailureSurface(hostText(R.string.failure_pairing_full), FailureKind.INLINE, FailureAction.TRY_AGAIN)
               PairOutcome.CANCELLED ->
                   FailureSurface(text(R.string.failure_pairing_failed), FailureKind.INLINE, FailureAction.TRY_AGAIN)
           }
       ```
     - Keep `is Failure.PairingRejected` (now live for `Declined`!) and `is Failure.PairingTimedOut` (now live for both timeout and `Expired`!).

#### Task 5.3 — Fix `IdentityStore.kt` (#11)
- **Where:** `android/app/src/main/java/audio/omamic/IdentityStore.kt:33-74`.
- **Exact changes:**
  1. Add optional internal constructor parameter `private val file: AtomicFile = AtomicFile(File(context.noBackupFilesDir, "identity.gcm"))` (keeping existing 2-arg call sites source-compatible via default value!).
  2. In `readLocked()` (`:51-73`):
     ```kotlin
     val baseExists = file.baseFile.exists()
     val bakExists = File(file.baseFile.path + ".bak").exists()
     if (!baseExists && !bakExists) {
         return IdentityLoadResult.MissingOrCorrupt
     }
     val minCiphertext = IV_BYTES + TAG_BITS / 8
     val bytes =
         try {
             file.openRead().use {
                 val fileSize = it.channel.size()
                 if (fileSize < minCiphertext || fileSize > MAX_CIPHERTEXT) {
                     discardCorrupt("invalid protected identity size=$fileSize")
                     return IdentityLoadResult.MissingOrCorrupt
                 }
                 it.readBytes()
             }
         } catch (e: java.io.FileNotFoundException) {
             // File or .bak existed milliseconds ago: on Android FileNotFoundException
             // also signals permission/locking/unreadable existing file. NEVER overwrite!
             Log.e("OmamicStore", "existing identity file unreadable; keeping identity.gcm", e)
             return IdentityLoadResult.Unavailable(e)
         } catch (e: IOException) {
             Log.e("OmamicStore", "transient identity read failure; keeping identity.gcm", e)
             return IdentityLoadResult.Unavailable(e)
         } catch (e: RuntimeException) {
             Log.e("OmamicStore", "identity read failed; keeping identity.gcm", e)
             return IdentityLoadResult.Unavailable(e)
         }
     ```

#### Task 5.4 — Fix `OmamicApplication.kt` Test Cache Leak (#33)
- **Where:** `android/app/src/main/java/audio/omamic/OmamicApplication.kt:24-31`.
- **Exact changes:**
  - Because `SessionController` holds a strong reference to `app: Application`, `WeakHashMap<Application, SessionController>` can NEVER collect entries.
  - Replace with `WeakHashMap<Application, WeakReference<SessionController>>` AND expose `internal fun clear(app: Application)` (called by test teardowns) + `internal fun clearAll()` so test controllers are explicitly shut down and never retained across tests!
    - Note: `OmamicApplication.controller` remains a strong `by lazy` property for the real app process; only `TestControllerCache` (for plain test `Application` instances) uses `WeakReference` + explicit `remove(app)`!

#### Task 5.5 — Rebuild `PermissionGate.kt`, `MainActivity.kt`, and `Connectivity.kt` (#26, #33)
- **Where:** `PermissionGate.kt`, `MainActivity.kt`, `Connectivity.kt`.
- **Exact changes in `PermissionGate.kt`:**
  1. Remove `deferredLocalNetwork` and `deferLocalNetwork()` completely (gate directly on `needsLocalNetwork(context)`).
  2. Replace single `waiting` slot with a synchronized FIFO queue of `PendingRequest(val permissions: List<String>, val onResult: (Map<String, Boolean>) -> Unit)` plus `private var activeRequest: PendingRequest? = null`.
  3. Change `launcher` signature to `((permissions: List<String>) -> Unit)?` and add scoped install/clear helpers so a destroyed Activity NEVER stays retained and a newer Activity's launcher isn't accidentally cleared by an older Activity's `onDispose`:
     ```kotlin
     fun installLauncher(fn: (List<String>) -> Unit): () -> Unit {
         synchronized(lock) {
             launcher = fn
             dispatchNextLocked()
         }
         return {
             synchronized(lock) {
                 if (launcher === fn) launcher = null
             }
         }
     }
     ```
  4. Change `answered(results: Map<String, Boolean>)`:
     ```kotlin
     fun answered(results: Map<String, Boolean>) {
         val current = synchronized(lock) {
             val done = activeRequest
             activeRequest = null
             dispatchNextLocked()
             done
         }
         current?.onResult?.invoke(results)
     }
     ```
     Notice: `activeRequest` is cleared and next queued request dispatched BEFORE invoking `onResult`, so re-entrant permission asks inside `onResult` are never clobbered!
  5. Replace `ask(...)` with an explicit continuation API:
     ```kotlin
     fun request(
         context: Context,
         permissions: List<String>,
         onResult: (Map<String, Boolean>) -> Unit,
     )
     ```
     - Filter `permissions` to those not already `PERMISSION_GRANTED` (respecting API level: `POST_NOTIFICATIONS` only on API >= 33; `ACCESS_LOCAL_NETWORK` only on API >= 37).
     - Build base map of already-granted permissions (`perm to true`).
     - If `missing.isEmpty()` → invoke `onResult(alreadyGranted)` immediately!
     - Else enqueue `PendingRequest(missing) { grantedMap -> onResult(alreadyGranted + grantedMap) }`. If `launcher == null`, fail gracefully with `missing.associateWith { false }` (or wait? No, immediately report `false` for missing so caller does not hang forever).
  6. Keep `requestLocalNetwork(context: Context)` calling `request(context, listOf(LOCAL_NETWORK)) { res -> val granted = res[LOCAL_NETWORK] == true; if (granted) onStartDiscovery?.invoke() else onPermissionOutcome?.invoke(false, true) }`.
- **Exact changes in `MainActivity.kt`:**
  1. Remove `pendingLocalNetwork` boolean.
  2. In `RequestMultiplePermissions` callback (`:42-45`): pass raw `results` straight to `PermissionGate.answered(results)` (NO `results.values.all { it }`!).
  3. Replace `LaunchedEffect(Unit) { PermissionGate.launcher = ... }` (`:46-51`) with:
     ```kotlin
     DisposableEffect(permissions) {
         val clear = PermissionGate.installLauncher { needed ->
             permissions.launch(needed.toTypedArray())
         }
         onDispose { clear() }
     }
     ```
  4. In `allowLocalNetwork` (`:94-97`), keep `PermissionGate.requestLocalNetwork(this@MainActivity)` and also update `onboarding` when `PermissionGate` finishes (e.g. re-check `PermissionGate.needsLocalNetwork(this@MainActivity)` via an observed trigger or `onStartDiscovery`/callback so `onboarding` flips off immediately upon grant without waiting for `ON_RESUME`!).
- **Exact changes in `Connectivity.kt`:**
  1. Replace the `activeNetwork`-only `hasLocal()` check with a set of matching networks tracked by `NetworkCallback` PLUS a non-loopback LAN/USB interface fallback:
     ```kotlin
     fun isLocalCaps(caps: NetworkCapabilities?): Boolean =
         caps != null && (
             caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
             caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) ||
             (Build.VERSION.SDK_INT >= 33 && caps.hasTransport(NetworkCapabilities.TRANSPORT_USB))
         )
     ```
  2. Maintain `val localNetworks = LinkedHashSet<Network>()` (guarded by main thread / synchronized):
     - Seed initial state: check `connectivity.activeNetwork` AND iterate `connectivity.allNetworks` (suppress deprecation warning with clear comment — needed to detect non-default Wi-Fi/Ethernet when cellular is default before callback arrives!) adding any network with `isLocalCaps(getNetworkCapabilities(n))`.
     - In `onAvailable(network)`: if `isLocalCaps(manager?.getNetworkCapabilities(network))` (or always for the filtered request), add `network`, set `available.value = true`.
     - In `onCapabilitiesChanged(network, caps)`: if `isLocalCaps(caps)` add `network` else remove `network`; set `available.value = localNetworks.isNotEmpty()`.
     - In `onLost(network)`: remove `network`; set `available.value = localNetworks.isNotEmpty()`.

#### Task 5.6 — Fix `SessionService.kt` (#10, #12, #13, #24, #25, #33)
- **Where:** `android/app/src/main/java/audio/omamic/SessionService.kt`.
- **Exact changes:**
  1. Track `private var destroying = false`, `private var lastNotification: Notification? = null`, `private var lastTypes: Int = 0`.
  2. Helper `private fun satisfyExistingForegroundContract()` (for rejected second `START` when `wasForeground == true`, #33):
     - Re-posts `lastNotification` (or a minimal safe notification) with `startForeground(NOTIFICATION, n, lastTypes)` (wrapped in `runCatching`) so Android's per-`startForegroundService()` contract is ALWAYS satisfied without disturbing the active session!
  3. In `onStartCommand(START)` (`:112-144`):
     - Read `val token = intent.getLongExtra(EXTRA_START_TOKEN, -1L)`.
     - Read `settings`.
     - Check `val allowedByController = controller.acceptsServiceStart(token)`:
       - If `!allowedByController` (stale queued START after `stop()` (#25), OR `engine == null` (#13)):
         - If `wasForeground`: `satisfyExistingForegroundContract(); return START_NOT_STICKY`.
         - Else: `satisfyFreshStartContractSafely(); return START_NOT_STICKY`.
     - Validate `settings != null && (settings.mic || settings.playback) && (!settings.mic || hasRecordAudio())`:
       - If invalid: call `controller.onServiceStartedFailed(token, keepExisting = wasForeground)`.
         - If `wasForeground`: `satisfyExistingForegroundContract(); return START_NOT_STICKY`.
         - Else: `satisfyFreshStartContractSafely(); return START_NOT_STICKY`.
     - Call `if (!promote(settings))`:
       - Call `controller.onServiceStartedFailed(token, keepExisting = wasForeground)`.
       - If `wasForeground`: `satisfyExistingForegroundContract(); return START_NOT_STICKY`.
       - Else: `satisfyFreshStartContractSafely(); return START_NOT_STICKY`.
     - Set `foreground = true`, `holdLocks()`, and call `controller.onServiceStarted(token, settings)`.
  4. In `onStartCommand(STOP)` (`:146-151`):
     - Call `controller.stop()` ONLY (if `controller.stop()` already calls `service?.teardownForeground()`, OR check `if (foreground) teardownForeground()` to avoid double teardown!).
  5. In `onDestroy()` (`:158-166`) (**FIX #10!**):
     ```kotlin
     override fun onDestroy() {
         destroying = true
         val wasActive = foreground
         if (wasActive) {
             controller.stop()
         }
         notificationManager()?.cancel(NOTIFICATION)
         unregisterAudioDeviceCallback()
         releaseLocks()
         foreground = false
         lastNotification = null
         controller.detachServiceIf(this)
         controllerOverride = null
         super.onDestroy()
     }
     ```
     And in `teardownForeground()` (`:233-239`):
     ```kotlin
     internal fun teardownForeground() {
         releaseLocks()
         if (!destroying) {
             removeForeground()
             notificationManager()?.cancel(NOTIFICATION)
             stopSelf()
         } else {
             foreground = false
         }
         lastNotification = null
     }
     ```
  6. In `satisfyFreshStartContractSafely()` (`:206-230`) (**FIX #33!**):
     - If fallback `startForeground` throws `SecurityException` (`!satisfied`), **DO NOT return early leaving the service alive**:
       ```kotlin
       if (!satisfied) {
           releaseLocks()
           foreground = false
           stopSelf()
           return
       }
       foreground = true
       teardownForeground()
       ```
  7. In `promote(s)` (`:182-199`): store `lastNotification = n; lastTypes = types` on success, and reflect muted state accurately (`if (s.mic && s.muted) R.string.diagnostics_muted else if (s.mic) R.string.diagnostics_on else R.string.diagnostics_off`).
  8. In `notify(...)` and `notification(...)` (`:264-365`) (**FIX #33 muted contradiction!**):
     - Accept `micWanted: Boolean` (or derive cleanly):
       ```kotlin
       val microphone =
           when {
               muted && (micWanted || microphoneRunning) -> R.string.diagnostics_muted
               microphoneRunning -> R.string.diagnostics_on
               else -> R.string.diagnostics_off
           }
       val word =
           if (muted && (micWanted || microphoneRunning) && !listeningRunning)
               getString(R.string.notification_muted)
           else getString(stateText(state))
       ```
     - In `notification(...)` action block (`:352-363`):
       - When `microphone == R.string.diagnostics_on`: add `R.string.notification_mute` (`action(MUTE, 2)`).
       - When `microphone == R.string.diagnostics_muted`: add `R.string.notification_unmute` (`action(MUTE, 2)`).
     - Update `lastNotification = notification`.
  9. Add `internal const val EXTRA_START_TOKEN = "start_token"` in `companion object`.

#### Task 5.7 — Rebuild `SessionController.kt` Lifecycle, Projection, Start Tokens, & Onboarding Gating (#11, #12, #13, #20, #23, #24, #25, #26, #27, #31, #33)
- **Where:** `android/app/src/main/java/audio/omamic/SessionController.kt`.
- **Exact changes:**
  1. **Remove `gainDb` and `voice` from `toAudioSettings(settings)` (`:461-474`)** (#31 — matches Wave 3 UniFFI change!).
  2. **Move `initEngine()` off Main thread & catch all failures (#11, #27):**
     - Remove synchronous `initEngine()` call from `init { ... }` (`:192`).
     - Replace `collectorStarted: Boolean` with `private var collectorJob: Job? = null`, `private var engineInitRunning = false`, `private var closedForTest = false`.
     - Create `private suspend fun initEngineAsync()`:
       - If `engine != null || engineInitRunning` return.
       - `engineInitRunning = true`; `try { ... } finally { engineInitRunning = false }`.
       - Inside `withContext(engineDispatcher)`:
         ```kotlin
         val loaded = runCatching { identityStore.read() }
             .getOrElse { IdentityLoadResult.Unavailable(it) }
         val created: Result<PhoneEngineInterface>? = when (loaded) {
             is IdentityLoadResult.Loaded ->
                 runCatching { engineFactory(loaded.bytes, identityStore.asRegistryStorage()) }
             IdentityLoadResult.MissingOrCorrupt ->
                 runCatching { engineFactory(null, identityStore.asRegistryStorage()) }
             is IdentityLoadResult.Unavailable -> {
                 Log.w("OmamicVM", "identity unavailable; keeping identity.gcm", loaded.cause)
                 null
             }
         }
         ```
       - Back on `mainDispatcher`:
         - If `created != null && created.isSuccess`: call `attachEngine(created.getOrThrow())`.
         - Else (either `Unavailable` OR `engineFactory` threw `Failure.Internal` / any error — rethrow `CancellationException` first!):
           - `engine = null`
           - `_view.value = _view.value.copy(message = UiText(R.string.identity_unavailable), messageKind = NoteKind.ERROR_TEXT)`
     - Call `initEngineAsync()` inside `bootstrap()` (before draining `pendingPairingUri`).
     - Update `retryIdentityLoad()` (`:263-267`): launches `scope.launch { initEngineAsync() }` when `engine == null && !engineInitRunning`.
     - **Cold-launch `pendingPairingUri` retention (#27):**
       - In `handlePairingUri(rawUri, fromCamera)`: if `!bootstrapComplete || engine == null`, store `pendingPairingUri = rawUri to fromCamera` and return!
       - In `bootstrap()` AND in `attachEngine()`: call `drainPendingPairingUri()` which checks `if (bootstrapComplete && engine != null)` and ONLY THEN pops `pendingPairingUri` and calls `handlePairingUri(...)`!
     - **`EngineClosed` recovery (#27):**
       - In `collectSnapshots(active: PhoneEngineInterface)`: when `catch (_: Failure.EngineClosed)` runs:
         ```kotlin
         if (engine === active) {
             engine = null
             collectorJob = null
             if (!closedForTest) {
                 lastSent = null
                 pendingStart = null
                 startToken++
                 service?.teardownForeground()
                 _view.value = _view.value.copy(
                     settings = _view.value.settings.copy(mic = false, playback = false, muted = false),
                     message = UiText(R.string.identity_unavailable),
                     messageKind = NoteKind.ERROR_TEXT,
                 )
             }
         }
         break
         ```
     - **`shutdownEngineForTest()` + `closeForTest()` (#27, T2):**
       - In `shutdownEngineForTest()`: set `closedForTest = true`, cancel `collectorJob`, `collectorJob = null`, `engine?.shutdown()`, `engine = null`.
       - Add `internal fun closeForTest()`: calls `shutdownEngineForTest()`, stops `screensDiscovery` and `reconnectDiscovery`, cancels `scope` and `usbScope`, quits `nsdThread`, unregisters `usbReceiver` (wrapped in `runCatching`), clears `PermissionGate.onPermissionOutcome` / `onStartDiscovery`, and removes from `TestControllerCache.clear(app)`.
  3. **Monotonic `project()` + Live Equal-Version Telemetry Refresh (#20, #23):**
     ```kotlin
     private fun project(snapshot: PhoneStateSnapshot, telemetryOnly: Boolean = false) {
         val previous = _view.value
         if (snapshot.version < previous.version) return
         if (snapshot.version == previous.version) {
             if (!telemetryOnly) return
             _view.value = previous.copy(snapshot = snapshot)
             return
         }
         val connected = snapshot.connection is ConnectionView.Connected
         val selectionChanged = previous.snapshot?.selected != snapshot.selected
         var next = previous.copy(version = snapshot.version, snapshot = snapshot, ready = true)
         if (!connected || selectionChanged) {
             next = next.copy(voiceDraft = null, voicePending = emptyList())
         }
         if (connected) {
             snapshot.desktopRoutes?.let { routes ->
                 val current = next.voiceDraft ?: voiceFromSettings(routes.voice)
                 val rebased = voiceRebase(routes.voice, current, next.voicePending)
                 next = next.copy(voiceDraft = rebased.draft, voicePending = rebased.pending)
             }
         }
         _view.value = next
         reconcileService(snapshot)
         syncDiscovery()
     }
     ```
     And in `refreshReadings()` (`:760-771`):
     ```kotlin
     if (snapshot.version >= _view.value.version) {
         project(snapshot, telemetryOnly = snapshot.version == _view.value.version)
     }
     ```
  4. **Service Reconciliation on Core-Stopped & Terminal Snapshots (#12):**
     - Track `private var wasServiceActive = false`.
     - In `reconcileService(snapshot)`:
       ```kotlin
       val terminal =
           snapshot.connection is ConnectionView.Revoked ||
           snapshot.connection is ConnectionView.NoDesktop
       val intentActive = snapshot.intent !is AudioIntentView.Stopped && !terminal
       val runningMic = snapshot.mic == DirectionView.RUNNING
       val runningPlayback = snapshot.playback == DirectionView.RUNNING
       val nowActive = intentActive || runningMic || runningPlayback
       val shouldHold =
           !terminal && (nowActive || (snapshot.connection is ConnectionView.Reconnecting && intentActive))
       if (shouldHold) service?.holdLocks() else service?.releaseLocks()
       if (nowActive) {
           val micWanted =
               snapshot.intent is AudioIntentView.MicOnly || snapshot.intent is AudioIntentView.Duplex
           service?.notify(
               snapshot.toServiceState(),
               runningMic,
               micWanted,
               intentMuted(snapshot),
               runningPlayback,
               desktopLabel(snapshot),
           )
       } else {
           // Active -> inactive or core-stopped/terminal transition: tear down FGS
           // and clear stale requested settings/lastSent so applyGains cannot resurrect audio.
           val noStartInFlight = pendingStart == null
           if ((wasServiceActive || service?.foregroundActive == true) && noStartInFlight) {
               service?.teardownForeground()
           }
           if (noStartInFlight &&
               (_view.value.settings.mic || _view.value.settings.playback || lastSent != null)
           ) {
               _view.value = _view.value.copy(
                   settings = _view.value.settings.copy(mic = false, playback = false, muted = false)
               )
               lastSent = null
           }
       }
       wasServiceActive = nowActive
       ```
  5. **Start-Generation Token & Pending-Start Settings Atomicity (#13, #24, #25):**
     - Add:
       ```kotlin
       private data class PendingStart(
           val token: Long,
           val requested: Settings,
           val routed: Settings,
           val previousUiSettings: Settings,
       )
       private var startToken: Long = 0L
       private var pendingStart: PendingStart? = null
       private var askedNotificationsOnce = false
       ```
     - In `authorize(settings)`:
       1. `if (engine == null)` → surface `identity_unavailable` (if message null) and `return` (NEVER start FGS when `engine == null` — #13!).
       2. Refresh `headphonesConnected = headphonesPresent()` (#26!).
       3. If `!next.mic && !next.playback` → `edit(next); applyGains(); return`.
       4. Build required + optional permissions:
          - Need `RECORD_AUDIO` if `next.mic` and not granted.
          - Optionally include `POST_NOTIFICATIONS` on API >= 33 if not granted and `!askedNotificationsOnce` (set `askedNotificationsOnce = true`).
          - If any needed, call `PermissionGate.request(app, needed) { results -> ... }`:
            - Check ONLY required permission (`!next.mic || results[RECORD_AUDIO] == true`)! If optional `POST_NOTIFICATIONS` was denied while `RECORD_AUDIO` was granted, STILL proceed to start! (#26).
            - If `RECORD_AUDIO` denied: leave `_view.settings.mic = false` and show `PERMISSION_DENIED`.
       5. Mint `val token = ++startToken`, compute `val routedNext = routed(next)`, store `pendingStart = PendingStart(token, requested = next, routed = routedNext, previousUiSettings = _view.value.settings)`.
       6. **DO NOT mutate `_view.value.settings` yet!** Wait until `onServiceStarted(token, ...)` confirms promotion! (#24).
       7. Call `serviceStart(routedNext, token)` (attaching `EXTRA_START_TOKEN`).
     - `internal fun acceptsServiceStart(token: Long): Boolean`:
       - Returns `engine != null && token == startToken && pendingStart?.token == token`.
       - Never allow `token == -1L` to bypass stale-start rejection; in Wave 7 `SessionServiceTest` routes through `controller.authorize(...)` or uses an internal test helper to mint a valid token.
     - `fun onServiceStarted(token: Long, settings: Settings)`:
       - Verify `val active = engine; val pending = pendingStart`.
       - If `active == null || token != startToken || pending == null || pending.token != token`:
         - If `lastSent?.let { it.mic || it.playback } != true`: `service?.teardownForeground()`.
         - Return!
       - `pendingStart = null`
       - `_view.value = _view.value.copy(settings = pending.requested)`
       - `lastSent = settings`
       - `active.start(toAudioSettings(settings))`
     - `fun onServiceStartedFailed(token: Long, keepExisting: Boolean = false)`:
       - If `pendingStart?.token == token`:
         - `val previous = pendingStart!!.previousUiSettings`
         - `pendingStart = null`
         - If `keepExisting`: restore `_view.value = _view.value.copy(settings = previous)`!
         - Else: restore `_view.value = _view.value.copy(settings = previous.copy(mic = false, playback = false, muted = false))` and `lastSent = null`! (#24 completely solved!)
     - In `stop()` (`:702-710`) and `forget()` (`:736-758`):
       - Increment `startToken++`, clear `pendingStart = null`, clear `lastSent = null`! (#25!).
       - In `forget()` AND `select()` (`:588-591`): clear `usb = UsbView(), link = Link.NONE` (#33!).
  6. **Permission-Gated Discovery, Onboarding Gate, & Fresh Headphones (#26):**
     - Helper `private fun hasLocalNetworkPermission(): Boolean = !PermissionGate.needsLocalNetwork(app)`.
     - In `visible(value)`:
       - `visible = value`
       - If `value`: `headphonesConnected = headphonesPresent()`.
       - Only call `reconnectIfIdle()` if `value && hasLocalNetworkPermission()`!
       - Call `syncDiscovery()`.
     - In `syncDiscovery()` (`:839-853`):
       - If `!hasLocalNetworkPermission()`: stop BOTH `screensDiscovery` and `reconnectDiscovery`, clear `discovering = false`, and return! (Enforces Android 17 onboarding gate!)
     - In `bootstrap()` (`:293`): replace the unconditional `startDiscoveryNow()` with `syncDiscovery()` so discovery respects both `visible` and `hasLocalNetworkPermission()`.
     - In `startDiscovery()` (`:505-508`):
       ```kotlin
       fun startDiscovery() {
           _view.value = _view.value.copy(discovering = true, message = null)
           PermissionGate.request(app, listOf(PermissionGate.LOCAL_NETWORK)) { results ->
               if (results[PermissionGate.LOCAL_NETWORK] == true) {
                   startDiscoveryNow()
               } else {
                   _view.value = _view.value.copy(
                       discovering = false,
                       message = UiText(R.string.message_local_network_needed),
                       messageKind = NoteKind.LOCAL_NETWORK_NEEDED,
                   )
               }
           }
       }
       ```
     - In `refreshDiscovery()` (`:510-513`): if `!hasLocalNetworkPermission()`, call `startDiscovery()` instead of bypassing `PermissionGate`!
     - In `PermissionGate.onStartDiscovery` (`:221`): invoke `scope.launch { if (visible) reconnectIfIdle(); startDiscoveryNow(); syncDiscovery() }` so granting local network on onboarding immediately starts both discovery and idle auto-connect!
     - In `applyGains()` (`:669-700`): refresh `headphonesConnected = headphonesPresent()` before calling `routed(requested)`.

#### Wave 5 Verification Gate (Compile + Lint Check Before Test Overhaul)
```sh
android/gradlew -p android :app:compileFossDebugKotlin :app:compilePlayDebugKotlin :app:lintFossDebug :app:lintPlayDebug --no-daemon
```
(Existing unit tests will be updated and expanded in Wave 7 right after Wave 6.)

---

### WAVE 6 — Overhaul `crates/state/tests/model_sim.rs` Oracle & Fuzzing (T1)

**Allowed files:**
- `crates/state/tests/model_sim.rs`

**Goal:** Close every single simulator oracle and coverage gap (a–g) so the model simulator catches regressions immediately.

#### Exact Changes in `crates/state/tests/model_sim.rs`
1. **Unconditional pairing-failure oracle (gap a):**
   - Replace `last_pairing_failure`-gated assertion (`:1474-1504`) with `untrusted_pair_in_progress: Vec<bool>`:
     - Set `true` in `PairStart` / `PairStartTofu` when phone starts from `Idle` and is neither trusted on desktop nor saved on phone.
     - Clear `false` ONLY when `PairFinalOutcome::Committed` is committed (or phone becomes trusted via an explicit commit).
     - At quiescence (`self.queue.is_empty() && !snapshot.pairing_active`), whenever `untrusted_pair_in_progress[index]` is true (EVEN IF `PairFinal` was dropped!), assert:
       - `!snapshot.trusted_fingerprints.contains(&self.phone_certs[index].fingerprint())`
       - `!snap.saved.iter().any(|s| s.fingerprint == self.desktop_fp())`
       - `matches!(snap.pairing, PairingView::Idle)`
2. **Callback-driven hardware shadows (gap b):**
   - **Phone shadow (`phone_hw`):**
     - Do NOT mutate `self.phone_hw[phone]` inside `process_phone_effects` on `OpenAudio` / `CloseAudio` (`:673-674`, `:685`)!
     - Instead, track `pending_hw_open: BTreeMap<(usize, OpId), (bool, bool)>` (the real simulated hardware state opened by the actor):
       - On `OpenAudio`: record what hardware actually opened into `real_phone_hw[phone]` AND enqueue `PhoneEvent::AudioOpened`.
       - On `CloseAudio`: clear `real_phone_hw[phone]` ONLY when the actor executes the close (upon delivering `AudioClosed` OR even if `AudioClosed` callback is dropped after hardware closed!).
       - When `drop_next_audio_opened` drops `AudioOpened`, `real_phone_hw[phone]` STAYS OPEN until `PhoneCore` times out and emits `CloseAudio` — proving `PhoneCore` closes leaked hardware!
       - In `oracle()` / `quiescence_oracle()`: assert at quiescence that `AudioIntent::Stopped => !real_phone_hw[phone].open_mic && !real_phone_hw[phone].open_playback` AND `snap.mic == Running => real_phone_hw[phone].open_mic`!
   - **Desktop shadow (`hw_owner_session`, `hw_owner_conn`):**
     - Do NOT clear `hw_owner_session` / `hw_owner_conn` inside `process_desktop_effects` on `ForceResetAudioHardware` (`:544-552`)!
     - Clear them ONLY when `DesktopEvent::AudioHardwareReleased { session_op }` is delivered (`:718-722`)!
     - This proves `DesktopCore` NEVER grants `OwnedBySelf` or emits `AcquireAudioHardware` while `Resetting` is waiting for `AudioHardwareReleased`!
3. **Connection/session-level lease oracle (gap c):**
   - Replace `hw_owner_phone: Option<usize>` with `hw_owner_conn: Option<ConnId>` (set from `snapshot.lease_owner` on `AcquireAudioHardware`, cleared on `AudioHardwareReleased`).
   - In `DesktopEffect::Send` (`:420-432`): when sending `OwnedBySelf` on `conn`, assert `self.hw_owner_conn == Some(conn)`!
   - In `oracle()` (`:1375-1396`): when `let Some(owner_conn) = snapshot.lease_owner`, assert `self.hw_owner_conn == Some(owner_conn)` AND `self.hw_owner_session.is_some()`!
   - In muted-lease assertion (`:1432-1448`): check `snapshot.lease_owner == phone.active_conn()`!
4. **True typed-stream FIFO in `deliver_random_one()` (gap d):**
   - Replace numeric `Option<u64>` `stream_key` (`:869-889`) with an explicit enum:
     ```rust
     #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
     enum StreamKey {
         DesktopConn(ConnId),
         PhoneConn(usize, ConnId),
         PhoneAudio(usize),
         DesktopPersist,
         DesktopHardware,
     }
     ```
     Map:
     - `ToDesktop(ConnectionOpened | ConnectionAuthenticated | WireIn | Disconnected { conn })` → `Some(StreamKey::DesktopConn(*conn))`
     - `ToDesktop(TrustPersisted | TrustTouchPersisted | SettingsPersisted)` → `Some(StreamKey::DesktopPersist)`
     - `ToDesktop(AudioHardwareReleased)` → `Some(StreamKey::DesktopHardware)`
     - `ToPhone(phone, Connected | HandoffConnected | Disconnected | RpcReply { conn })` → `Some(StreamKey::PhoneConn(*phone, *conn))`
     - `ToPhone(phone, AudioOpened | AudioOpenFailed | AudioClosed)` → `Some(StreamKey::PhoneAudio(*phone))`
     - Independent timer/worker/approval events → `None` (free to interleave).
5. **Drop-before-close pairing race coverage (gap e):**
   - Add `drop_next_pair_final: bool` fault flag + test `dropped_pair_final_before_close_still_clears_pairing_and_trusts_nothing` verifying that if `PairFinal` is lost before `Disconnected(Ended)` arrives, the phone returns to `PairingView::Idle` with zero saved desktop and desktop trusts nothing.
6. **Non-vacuous coverage test & missing fuzz actions (gaps f & g):**
   - Add `Action::UserDisconnect { phone }`, `Action::UserCancelPair { phone }`, and `Action::AudioPathChange { phone, input, source, output, raw_supported }` to `Action`, `FuzzAction`, `fuzz_action()`, `rng_fuzz_action()`, and `run_fuzz_action()`.
   - Add `FuzzAction::PairStartTofu { phone }` and `FuzzAction::PartialOpen` to BOTH `fuzz_action()` AND `rng_fuzz_action()`.
   - Separate `desktop_close_codes_seen: BTreeSet<u32>` (populated ONLY inside `process_desktop_effects` on `DesktopEffect::CloseConnection`, NEVER in synthetic `Action::DisconnectCode`) and `saw_pairing_decline_or_expire: bool` (populated ONLY on `Declined`/`Expired`/`Cancelled`, NOT `Busy`).
   - Rewrite `coverage_counters_fire_across_seeded_runs` so the coverage assertions check ONLY events organically triggered by the random fuzzer loop (no pre-scripted setup feeding the counters before the loop!).

#### Wave 6 Verification Gate
```sh
cargo test -p omamic-state --locked
cargo clippy -p omamic-state --all-targets --locked -- -D warnings
```

---

### WAVE 7 — Overhaul Android Unit Tests (T2)

**Allowed files:**
- `android/app/src/test/java/audio/omamic/FakePhoneEngine.kt`
- `android/app/src/test/java/audio/omamic/SessionServiceTest.kt`
- `android/app/src/test/java/audio/omamic/SessionControllerLifecycleTest.kt`
- `android/app/src/test/java/audio/omamic/SessionControllerRegressionTest.kt`
- `android/app/src/test/java/audio/omamic/NativeBridgeTest.kt`
- `android/app/src/test/java/audio/omamic/PairingTrustTest.kt`
- `android/app/src/test/java/audio/omamic/IdentityStoreTest.kt`
- `android/app/src/test/java/audio/omamic/ViewTest.kt`
- `android/app/src/test/java/audio/omamic/FailureTextTest.kt`
- `android/app/src/test/java/audio/omamic/DiscoveryLifecycleTest.kt`

#### Task 7.1 — Real Blocking `FakePhoneEngine.kt`
- Replace `MutableStateFlow` + immediate `throw Failure.EngineClosed()` with a `ReentrantLock` + `Condition`:
  - `nextSnapshot(seenVersion)`:
    ```kotlin
    override fun nextSnapshot(seenVersion: ULong): PhoneStateSnapshot = lock.withLock {
        waitingReaders++
        try {
            while (!closed && current.version <= seenVersion) {
                changed.await()
            }
            if (closed) throw Failure.EngineClosed()
            current
        } finally {
            waitingReaders--
        }
    }
    ```
  - `snapshotValue` setter acquires `lock`, sets `current = value`, calls `changed.signalAll()`.
  - `shutdown()` acquires `lock`, sets `closed = true`, calls `changed.signalAll()`.
  - Track `disconnected: Int`, `routeRefreshes: Int`.
  - After `closed == true`: mutating commands are no-ops; `pair()` and `nextSnapshot()` throw `Failure.EngineClosed()`.
  - Validate `pair(target)` inputs matching `crates/phone/src/engine.rs:759-802` (reachable IPv4/port, valid 64-char lowercase hex fingerprint if present, `CameraQr` requires fingerprint + 32-char lowercase hex token, non-blank valid names) throwing `Failure.Internal(...)` without appending to `pairs`.
  - **Important for coroutine tests using `StandardTestDispatcher`:** `FakePhoneEngine.nextSnapshot` blocks an `engineDispatcher` thread! Therefore, tests that use `FakePhoneEngine` MUST pass a real background/IO dispatcher (`Dispatchers.IO` or a single-thread `Executors.newSingleThreadExecutor().asCoroutineDispatcher()` shut down in `@After`) for `engineDispatcher` so the blocking `nextSnapshot` loop never starves `StandardTestDispatcher`!

#### Task 7.2 — Fix & Expand `SessionServiceTest.kt`
1. **Fix `attachService`:** Call `service.attachControllerForTest(controller)` **BEFORE** `serviceController.create()` and remove `app.sessionController().detachServiceIf(service)`! Assert `controller.serviceAttached` immediately after `create()`.
2. Update `start(...)` helper to route through `controller.authorize(...)` (or inject a valid token) so real start-token validation is exercised.
3. Add tests for:
   - `onDestroyWhileForegroundStopsEngineAndReleasesLocksAndCallback` (#10)
   - `freshInvalidStartSatisfiesContractAndStopsSelf` (null bundle, both-off, mic without permission) (#24, #33)
   - `fallbackStartForegroundSecurityExceptionStillCallsStopSelf` (#33)
   - `promoteSecurityExceptionPreservesActiveSessionAndRevertsUiSettings` using `shadowOf(service).setThrowInStartForeground(SecurityException("denied"))` (#24, #33)
   - `startWithNullEngineDoesNotHoldForegroundOrLocks` (#13)
   - `staleQueuedStartAfterStopIsRejectedAndDoesNotRestartMic` (#25)
   - `mutedNotificationShowsMutedBodyAndUnmuteAction` (#33)
   - `audioDeviceCallbackGatedByForegroundAndUnregisteredOnDestroy` (T2)
   - `foregroundServiceTypesMatchMicAndPlaybackPermissions` (API 33 + API 29) (T2)
   - `coreStoppedAndRevokedSnapshotsTearDownForegroundAndClearLastSent` (#12)

#### Task 7.3 — Fix `SessionControllerLifecycleTest.kt`
- Inject `FakePhoneEngine` + `IdentityStore(app, keyProvider = { key })` (NEVER instantiate real native engine via `app.sessionController()` without cleanup!).
- Call `controller.closeForTest()` in `@After` (zero leaked threads/receivers!).
- Test 1: Start active stream with attached `SessionService`, call `onUiDetached()`, send notification `STOP` -> assert `engine.stopped == 1`, settings cleared, `service.foregroundActive == false`, `controller.scopeActive == true`, and subsequent command still reaches `engine`.
- Test 2: Drive real `ViewModelStore` + `ViewModelProvider` recreation -> clear first `ViewModelStore` (`store1.clear()`, triggering `SessionViewModel.onCleared()`), create second ViewModel -> assert same `StateFlow`, active session preserved, zero engine shutdown.

#### Task 7.4 — Strengthen `SessionControllerRegressionTest.kt`
- **`switchingComputersSelectsOnTheSameEngineInsteadOfRecreatingIt`:** Count `factoryCalls` returning a fresh `FakePhoneEngine` per call; assert `factoryCalls == 1` before and after switching twice, and `engines.single().selected == [a, b]`.
- **`applyGainsPersistsRequestedAutoSourceNotRoutedFallback`:** After setup `edit()`, await `persistenceIdle`, overwrite `Preferences(app).writeSettings(source = 6, newGain = 0.25f)`, THEN call `applyGains()` and assert `Preferences(app).read()` has `source = 0, playbackGain = 1.5f` (proving `applyGains()`'s own persist ran!).
- Add regression tests for:
  - `engineFactoryFailureIsCaughtAndRetryableWithoutCrashingInit` (#11)
  - `equalVersionRefreshReadingsUpdatesLiveTelemetryWithoutReconcilingService` (#20, #23)
  - `staleSnapshotVersionFromDelayedCollectorNeverOverwritesNewerState` (#23)
  - `failedFreshStartRevertsUiSettingsToStopped` (#24)
  - `coldLaunchPairingUriSurvivesUnavailableIdentityAndReplaysOnRetry` (#27)
  - `engineClosedResetsEngineAndAllowsRetryIdentityLoad` (#27)
  - `startDiscoveryStartsScanWhenPermissionAlreadyGrantedOrNewlyGranted` (#26)
  - `optionalNotificationDenialDoesNotBlockMicAuthorize` (#26)
  - `selectAndForgetClearStaleUsbAndLinkState` (#33)
  - `continuousCollectorProjectsSnapshotsWithoutManualRefreshReadings` (proving `FakePhoneEngine.nextSnapshot` truly drives `collectSnapshots()`!)

#### Task 7.5 — Fix `NativeBridgeTest.kt`, `PairingTrustTest.kt`, `IdentityStoreTest.kt`, `ViewTest.kt`, `FailureTextTest.kt`
1. **`NativeBridgeTest.kt`:**
   - Remove `gainDb` and `voice` from `AudioSettings(...)` constructor calls (#31).
   - In `aSnapshotChangeReachesAWaitingReaderAndShutdownReleasesIt`:
     - Verify the real blocking condvar behavior in Rust (already deterministically tested via `engine.published.entered_wait` in `crates/phone/src/engine.rs:2124`) AND harden the Kotlin JNI bridge test cleanly without polluting the UniFFI surface:
       1. Before calling `nextSnapshot(first.version)` on `waiting`, await an `entered` `CountDownLatch`, assert `waiting.isAlive` and `result.get() == null` (confirming it has entered JNI and has not returned early), then call `engine.stop()`, `waiting.join(5_000)`, **`assertFalse(waiting.isAlive)`**, and assert `result.get()!!.version > first.version`.
       2. Add an `enteredShutdown` `CountDownLatch` to `shutdownWaiter` as well, assert `shutdownWaiter.isAlive` and `shutdownError.get() == null` before calling `engine.shutdown()`, then `shutdownWaiter.join(5_000)`, **`assertFalse(shutdownWaiter.isAlive)`**, and assert `shutdownError.get() is Failure.EngineClosed`.
2. **`PairingTrustTest.kt`:**
   - Assert `endpoint`, `expectedFingerprint`, `desktopName`, `phoneName` on every URI/camera test.
   - Add negative token/fingerprint format cases (`""`, short/long/uppercase/non-hex tokens & fingerprints).
   - Test `setTrusted(true)` and `setTrusted(false)` persistence via `await { controller.persistenceIdle }`, verifying `Preferences(app).trustedMode()`, and creating a second controller to prove bootstrap restores `trusted`.
3. **`IdentityStoreTest.kt`:**
   - Inject a subclass/wrapper of `AtomicFile` into `IdentityStore(context, keyProvider, file)` to test:
     - File-read `IOException` inside `openRead()` → `IdentityLoadResult.Unavailable`, file preserved.
     - Existing-file `FileNotFoundException` inside `openRead()` while `identity.gcm` exists → `IdentityLoadResult.Unavailable` (NOT `MissingOrCorrupt`), file preserved! (#11).
     - `.bak` restore: write valid blob, rename `identity.gcm` → `identity.gcm.bak`, call `read()` → `IdentityLoadResult.Loaded` with original bytes!
4. **`ViewTest.kt`:**
   - Keep existing `emptySnapshot()` and `view()` helpers AND add a `class ViewTest` with JUnit `@Test` methods covering `UiState.state`, `connected`, `pending`, `audioPending`, `microphoneError`/`listeningError`, `revoked`, `inUse`, `desktop`, `selectedOnUsb`, `pairingName`/`pairingCode`/`pairingConfirm`, `Snapshot.*`, `SessionStatus.*`, and `Computer.compatible()`/`newer()`.
5. **`FailureTextTest.kt`:**
   - Update `allVariants()` for `Failure.LocalStorageFailed()` and `Failure.PairingFailed(PairOutcome.BUSY / FULL / CANCELLED)`.
   - Assert every variant resolves non-blank text with no `MissingFormatArgumentException` in BOTH English (`"en"`) AND Spanish (`"es"`)!

#### Wave 7 Final Full-Repo Verification Gate
Run EVERY check from `CONTRIBUTING.md` and `.forgejo/workflows/ci.yml`:
```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
android/gradlew -p android checkKotlinFormat :app:testFossDebugUnitTest :app:testPlayDebugUnitTest :app:lintFossDebug :app:lintPlayDebug --no-daemon
```
If Kotlin formatting fails, run:
```sh
android/gradlew -p android formatKotlin --no-daemon
```
and re-run the full verification gate above.

---

## 4. "DO NOT" Guardrails for the Executing Agent

1. **DO NOT** call `self.silenced.store(false, ...)` inside `OboeCmd::Open`. Only `PhoneEngine::start` (with a fresh `audio_gen`) clears `silenced`.
2. **DO NOT** re-introduce a duplicate `trust: TrustStore` field on `coordinator::State` or duplicate `input/source/output/raw_supported` prefs on `EngineLoop`.
3. **DO NOT** return `IdentityLoadResult.MissingOrCorrupt` when `openRead()` throws `FileNotFoundException` after checking that `identity.gcm` or `identity.gcm.bak` exists.
4. **DO NOT** run `IdentityStore.read()` or `PhoneEngine(...)` synchronously in `SessionController.init` on the Main thread.
5. **DO NOT** use `results.values.all { it }` in `MainActivity` permission launcher callbacks — optional `POST_NOTIFICATIONS` denial must never block `RECORD_AUDIO`.
6. **DO NOT** queue preemptive close codes (`Forgotten`, `Storage`, `Moved`, `Failed`) behind pending records in `coordinator.rs`, and **DO NOT** abort the connection task on graceful `CloseCode::Ended` before draining queued records.
7. **DO NOT** call `Robolectric.buildService(SessionService::class.java).create()` before calling `service.attachControllerForTest(controller)`.
8. **DO NOT** leave `Thread.sleep(...)` in any Android test or pre-script fuzz coverage counters in `model_sim.rs`.
9. **DO NOT** edit files outside a wave's `Allowed files` list — if an external file fails to compile, stop and verify you finished the previous wave completely.
