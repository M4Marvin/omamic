# omamic (repo `omamic`) — Toggle-touch issue: root-caused, fixed, verified on device

Date: 2026-11-30. Companion to the original report; supersede it. Written for a reader who
has not seen this repo.

---

## 1. TL;DR

| # | Bug | Root cause | Status |
|---|---|---|---|
| A | Mic-toggle tap: ripple but no click; whole UI seconds-late | **A self-sustaining ~1 kHz event loop inside the core** starved the main thread (frames 2.3–3.0 s, input dispatched seconds late, gestures cancelled in transit) | **FIXED + verified on device** |
| B | Even a working tap could never start the mic (no permission ask, no service) | `SessionViewModel` called raw `UiCore.process` and **dropped the returned effects** (`Effect::RequestPermissions` etc. ride the return value for shell-side events) | **FIXED + verified** |
| B2 | Toggling the last direction OFF never reached the engine (service stuck foreground, "Connecting…" forever, streams would resume on reconnect) | `update.rs`'s `ApplySettings` only pushed `EngineOp::Apply` when `mic || playback` | **FIXED + verified** |
| C | NSD/mDNS parse+publish ran on the main thread per record update (bursts) | main-thread confinement of the whole NSD callback body | **FIXED (coalesced)** |
| D | Gradle `BuildRust` UP-TO-DATE despite Rust edits | **Not reproducible** (2026-11-30 experiment: touching `update.rs` → `:app:buildRustDebug` executed, cargo recompiled, the `.a` mtime moved; the recursive `fileTree("../../crates/phone")` covers new directories and is content-hashed). The earlier staleness pre-dates this registration. Keep the delete-`generated/rust` workaround in the drawer; if it reappears, check the configuration cache and the `GenerateBindings`→CMake chain, not the task inputs | resolved by evidence |
| E | Mute row (expanded mic card) does nothing | `authorize()` ignores muted-only settings; nothing sends the core's `Event::Mute` (which also can't unmute) | **new finding, not fixed** |

Verification (fresh install, pid 18114, desktop offline):
- Tap mic ON → `event Mic` → `effect RequestPermissions` → `event PermissionOutcome` →
  `effect ServiceStart` → `event ServiceStarted` → switch ON, card expands, foreground
  service `types=0x00000080` (microphone). 50 ms end to end.
- Tap mic OFF → `event EditSettings`/`ApplySettings` → switch OFF → **foreground service
  gone** (`dumpsys` empty), mic icon gone from the status bar.
- Idle CPU: every app thread 0.0% (was: pump 96%, engine 26%, control 18%, shell 15%).
- JNA thread-rename churn: `Thread-N` max 66 in the fresh process (was **795,998**,
  growing ~1000/s). Choreographer: clean after startup (was: one frame per ~2.5 s,
  `Skipped 235 frames!`, Davey 3.0 s, `Displayed +18.7 s`).

---

## 2. The confirmed Bug A mechanism (so the fix makes sense)

The core (`crates/phone/src/ui/core.rs`) runs every event through `Shared::dispatch`, which
bumps the view version whenever the **whole `Model` differs** (`before != after`) and, for
pump-side events, calls `UiShell.onCoreUpdate(view, effects)` — a JNA callback into Kotlin.

The loop that ate the phone:

1. Any idle-connected status arrives with `desired` = no audio.
2. `update.rs::publish()` pushed `Effect::ServiceStop` + `Effect::Engine(EngineOp::Stop)`
   **on every such status** (level-triggered, not edge-triggered).
3. `EngineOp::Stop` → `engine.stop()` → its reply is **another idle status** → the version
   gate in the `Event::EngineStatus` arm was `update.version >= model.shown_version`
   (**`>=`**), so the equal-version reply was processed → back to step 2. The engine's own
   `Published::offer`/`settled()` correctly refused to bump *its* version (stuck at v3 —
   which is exactly what the on-device probe showed: `pump EngineStatus(v3)` every sample).
4. Each cycle's reply carried a fresh `rtt_ms` (a per-packet reading). `publish()` stores
   the **full** status in `model.session.status`, and the whole-`Model` compare treats the
   jittering reading as a UI state change → view bump → `onCoreUpdate` at ~1 kHz.
5. Each JNA callback re-attaches the native pump thread to ART, which renames it
   `Thread-<n+1>` → the measured ~1000 renames/s on one thread (tid 9134, `Thread-N` going
   306818 → 378277 → 795998), ~8m38s of CPU in ~13 min, GC churn (HeapTaskDaemon 26%),
   and ~1000 `UiView` publications/s → full-tree recomposition flood on a Helio G85 →
   frames of 2.3–3.0 s → injected and physical taps died between down and click
   (ripple on, handler never run — the model proof: `pending`/`settings.mic` never moved).

Feeding the loop from outside: `discovered()` re-asserted `EngineOp::Address` on **every**
`DiscoveryResults` (4 Hz forever — the screens' discovery also never stopped while
connected), each producing another status with a fresh reading; and the `UsbChanged` arm's
level-triggered `Effect::CheckUsb` ("the shell looks again soon") plus an instant-failing
`UsbMdns.resolve` could cycle `followUsb` unbounded.

**Fixes applied (all in the working tree, uncommitted):**

| File | Change |
|---|---|
| `crates/phone/src/ui/update.rs` | `publish()`: capture `service_wanted` (previous status's desired) **before** overwriting `model.session.status`; push `ServiceStop`/`EngineOp::Stop` only on the desired-audio **transition** |
| `crates/phone/src/ui/update.rs` | `discovered()`: skip the `EngineOp::Address` re-assert when the session is already connected to that endpoint |
| `crates/phone/src/ui/update.rs` | `ApplySettings`: push `EngineOp::Apply` **unconditionally** (B2); `pending = mic || playback` |
| `android/.../SessionViewModel.kt` | all events route through `Core.process` (B); `init { Core.ensure(application) }` |
| `android/.../NearbyDiscovery.kt` | stage record-update bursts; parse + publish once per 100 ms flush (`FLUSH_MS`); `onServiceLost` drops staged entries; `clear()` cancels the flusher (C) |
| `android/.../EffectSink.kt` | `followUsb` loop paced with `delay(1_000)` (C) |
| `crates/phone/src/ui/core.rs` | probe: full `event_name` coverage + `pump_sample()` (every 100th pump event logs its name) — kept, it earned its keep |

52/52 Rust tests green, host clippy clean after all changes. Note for reviewers: the
Android-`cfg` probe code compiles at APK build time only.

Two observability gaps that hid this bug (worth fixing, tiny):
- `CoreShell.onCoreUpdate` runs pump-delivered effects **without any logging** (the
  `effect X` log exists only on the `Core.process` executor path). One `Log.d` there
  would have exposed the loop immediately.
- Nothing logged `EngineStatus` events at all.

---

## 3. Remaining defects / cleanups found along the way

1. **Mute row is dead** (E): expanded mic card → Mute → `start(settings.copy(muted =
   !muted))` → `authorize()` sends nothing (mic/playback unchanged). The core's
   `Event::Mute` is mute-only (no unmute) and nothing sends it. Needs either
   `Event::Mute(bool)` or routing muted through `EditSettings`+`Apply`.
2. **Screens' discovery never stops while connected** (design question): with the loop
   fixed, `publish()`'s `Discover{start:false}` does stop it — but only after the first
   real engine status. Decide whether Home should stop discovery when connected, and
   whether the quiet reconnect should be the only discoverer then.
3. **Recompositions at retry cadence**: the reconnect bookkeeping (`retry_failures`,
   `address_attempt`, `last_attempt`) mutates the model per attempt → whole-tree
   recomposition per attempt. Harmless at backoff rates, but a candidate for the
   settled/ephemeral split below.
4. **BuildRust staleness** (D) — not reproducible as of 2026-11-30; see the TL;DR row.
5. **Zero-idle-CPU regression test**: a Rust integration test that connects the core to
   the in-memory test server (the pattern already exists in `crates/core/tests/
   secure_peers.rs`), leaves it idle-connected for a few seconds, and asserts the view
   version did not move and no effects fired. This would have caught Bug A permanently.

---

## 4. Refactor roadmap (the five principles, agreed — with sequencing notes)

The structural fixes map onto what exists today:

1. **One event pipe / one effect path** — `UiCore.process` becomes fire-and-forget
   enqueue into the same mailbox as pump events; one `dispatch` loop; `UiCore` stays
   private to `Core.kt`. The 52 tests currently assert on `process`'s returned effects;
   they convert to the existing `RecordingShell` pattern (drain + assert).
2. **Conflatable view vs lossless effects** — `onCoreUpdate(view, effects)` splits:
   the view becomes latest-wins (it already confluences via the versioned slot), effects
   become an ordered, **bounded** lossless queue drained separately. Effect execution moves
   fully to the shell executor (it already is, on the pump path).
3. **Pull instead of push** — `next_view(seen)` **already exists** (blocking condvar pull).
   The inversion is mostly: a single long-lived Kotlin thread/coroutine calls
   `nextBatch()` (blocking wait for settled-version change OR pending effects; returns the
   latest view + drains the effect queue). Zero JNA callbacks → zero attach/rename churn
   (the `Thread-N` disease dies structurally). Natural backpressure falls out.
4. **Main thread only renders/inputs** — platform callbacks (NSD, USB, broadcasts,
   audio-device watch) get their own executor/dispatcher and hand lightweight `Event`s to
   `Core.process`. The C fix is the stopgap; the structural version moves NSD callbacks
   off main entirely (NsdManager accepts arbitrary executors on the API-34 path).
5. **Zero-idle-CPU invariant** — every thread blocks on a primitive when idle; ephemeral
   readings (`rtt_ms`, stats, drops, frame counters) must leave the diffed `Model`
   (serve them via a side channel — `Shared.level` already shows the pattern) so a
   per-packet reading can never look like a UI state change. Add the soak test from §3.5.

Sequencing that worked here, and is recommended for the refactor: **fix invariants first
(done), land the FFI inversion second against a green baseline**, then the settled/ephemeral
model split rides the `nextBatch()` design (the view must keep carrying readings for the
diagnostics screen, but only settled changes may bump versions).

---

## 5. Environment / verification recipe

- Device: Samsung A05-series ("A059P"), Android 17 (SDK 37), 1080×2392 @ 420 dpi,
  wireless adb (port changes; use the `android` helper: status/launch/shot/log/tap).
  Accessibility/uiautomator broken system-wide → coordinate-based tapping only.
  **The phone is in active use — check the foreground app before tapping.**
- Build quirk: the shell PATH resolves a standalone Rust (`C:\Program Files\Rust stable
  MSVC 1.99`) without Android targets; prepend `~\.cargo\bin` (rustup, 1.99.0 pinned by
  `rust-toolchain.toml`, `aarch64-linux-android` installed) before `gradlew`:
  `$env:PATH = "$env:USERPROFILE\.cargo\bin;" + $env:PATH`
- Bug D workaround: delete `android/app/build/generated/rust` (+ `generated/uniffi`)
  before `assembleFossDebug` so Rust edits actually ship. Verify by checking the probe's
  behavior on device, not the task's UP-TO-DATE claim.
- Install: `adb install -r android\app\build\outputs\apk\foss\debug\app-foss-debug.apk`.
- Probes: `adb logcat -d -s omamic:D OmamicDebug:V`; jank via `Choreographer`/`Davey` lines;
  churn via `ps -T -p <pid>` (max `Thread-N` over time); service via
  `dumpsys activity services -p audio.omamic`.
- Tap coordinates on Home (desktop card visible, **they shift with the card's state —
  Offline adds a "Try again" button and pushes the cards down**):
  - Offline layout: mic row y ≈ 874–1095 (tap (400, 990)); expanded header row y ≈ 634–816
    (tap (400, 720)); switch ≈ (910, 717) on / (910, 983) off; ⋮ ≈ (946, 405).
  - Re-measure from a fresh screenshot each session.
- 52/52 Rust tests: `cargo test -p omamic-phone`; clippy: `cargo clippy -p omamic-phone
  --all-targets`.
