# omamic refactor plan: the Rust ↔ Android boundary

Status 2026-11-30, amended the same day after a line-level audit against the code —
drifts the audit found are corrected in place. Builds on `docs/expert-handoff-toggle-touch.md`
(the toggle-touch incident, root-caused and fixed). That incident produced the diagnosis this plan
operationalizes: **the boundary between Rust, the FFI and Android leaks in three ways —
two effect-delivery contracts, push-based view publication, and main-thread platform
callbacks — and each leak already shipped a user-visible bug.**

The plan removes the leaks so the bug classes become unrepresentable. Every phase ends
with the same gate: `cargo test` green, clippy clean, `assembleFossDebug` installs, and
the on-device script (§7) passes.

---

## 0. Invariants being enforced

| Invariant | Enforced by | Kills |
|---|---|---|
| I1 Every event's effects run, exactly once, in order | one mailbox + one effect queue | dropped `RequestPermissions`/`ServiceStart` (the dead mic flow) |
| I2 State is conflatable; commands are never dropped | latest-wins view vs ordered bounded queue | recomposition floods from bursty state |
| I3 Rust never calls into the JVM | pull-based FFI only | JNA attach/rename churn, callback trampolines, unbounded push |
| I4 The main thread only renders and delivers input | platform work on dedicated executors | NSD parse storms, ANRs, frozen gestures |
| I5 Idle means ~0% CPU and zero view bumps | blocking waits everywhere; settled-only versioning | the `EngineStatus(v3)` loop (fixed in `d1f0ae5`; this row guards the regression), battery drain |

---

## 1. Phase 0 — Guardrails (do first; small, independent)

**1.1 Soak test (the I5 regression test).** — LANDED as `crates/phone/src/ui/soak.rs`
(in-crate so it can assert on the test-only `recorded()` op log): 30 idle-connected
seconds, zero version movement, zero engine ops, zero shell effects. Green under
`cargo test -p omamic-phone`. Originally planned as
A new Rust integration test in `crates/phone/tests/` (the directory doesn't exist yet)
that pairs the core with the in-memory server (the `secure_peers.rs` pattern from
`crates/core/tests/`: `transport::server_endpoint` over a local socket), connects, goes
idle-connected for ~30 s (five tick periods is too few to catch slow loops), then asserts:
- the core's view **version** did not move (version, not view emissions — Phase 3 lets
  readings ride batches without bumping the version),
- `recorded()` gained no engine ops,
- the shell recorded no effects.
Runs in CI (host target). This is the net that makes every later phase safe to land.

**1.2 Observability.**
- `CoreShell.onCoreUpdate`: one `Log.d("omamic", "update v<version> effects=[names]")`. — LANDED (Core.kt).
  The pump path currently runs effects **silently** — that is why the 1 kHz loop showed
  only two effect lines. One line closes the gap.
- Keep the Rust `pump_sample` probe (already committed) until Phase 2 deletes the pump.

**1.3 Device script** (already used during the incident, formalize it) — LANDED as
`scripts/device-gate.ps1`:
`android status` → `android shot` → measured-coordinate taps → `logcat -d -s omamic:D
OmamicDebug:V` → `ps -T` churn counter (`Thread-N` max over 5 s) → `dumpsys activity
services -p audio.omamic`. Acceptance gate for every phase.

Effort: half a day. No behavior change, so it can land immediately.

---

## 2. Phase 1 — One event pipe (I1) — LANDED
`UiCore::process` is fire-and-forget into the one mailbox; the ticker feeds
the same queue; `dispatch` is pump-thread only. `Core.process` runs no
effects itself anymore — every effect arrives through the shell's queue, in
order. Tests converted to the settle/drain pattern plus a two-thread
serialization test. The conversion also flushed out three tests that had
been passing by racing the engine's own answer folds, and the fake
`vec![1, 2, 3]` certificate pin, which fails the engine's local cert check
instantly; tests now pin a real certificate and dial a port that hangs.

**Change.** `UiCore::process` becomes fire-and-forget: it returns `()` and sends the event
into the **same mailbox the control loop and tick already feed** (`event_rx` → the pump).
`dispatch` keeps its shape; the shell-facing `Vec<Effect>` return disappears because every
event's effects now flow through exactly one delivery path.

**Files.** `crates/phone/src/ui/core.rs` (`process`, `dispatch`, the pump loop),
`android/.../Core.kt` (the executor block simplifies: no return value to run),
`crates/phone/src/ui/event.rs` (no change).

**Ordering.** Today there are two orderings (UI-thread sync dispatch pre-fix; shell
executor since). After: one mailbox, FIFO. The permission flow depends on
`RequestPermissions` before `ServiceStart` — same queue preserves it.

**Tests.** Convert the direct-return assertions to the `RecordingShell` + drain pattern
(the harness exists); add one test that events enqueued from two threads serialize.

**Risks.**
- The permission gate's effect now runs on the core's consumer thread; `PermissionGate`
  currently launches with **no explicit main-post** (`PermissionGate.kt:51-58`). Make it
  post to main explicitly in this phase — do not rely on undocumented
  `ActivityResultLauncher` background-thread behavior.
- Reinstall-time event bursts (visible/start-discovery) reorder relative to nothing —
  they were already async through `Core.process`.
- **Pump-thread panic = silent death.** Today a dead pump leaves the sync `process` path
  working; after this phase it doesn't. Wrap the pump loop body in `catch_unwind` (log at
  ERROR, continue with the next event) and decide mutex-poisoning behavior explicitly — a
  poisoned lock must not take the mailbox down quietly.

Effort: 1–2 days including test conversion.

---

## 3. Phase 2 — Pull, not push (I3, the big one) — LANDED
`UiShell` and `next_view` are deleted; `Batch { view, effects }` and
`next_batch(seen_view)` (blocking, single-consumer by thread-id claim,
second caller panics) replace them. The slot queues effects losslessly
beside the view and one condvar wakes the pull. Kotlin's `omamic-pull`
thread (the old `omamic-shell` executor) blocks on it for the core's
lifetime; `CoreShell` is gone. The pump loop and the pull loop catch
per-event panics and recover poisoned locks loudly rather than dying.

**Change.** Delete the Rust→Kotlin callback (`UiShell`) entirely. Instead, one long-lived
Kotlin thread (today's `omamic-shell` executor thread, renamed `omamic-pull`) blocks on:

```rust
/// Returns once a settled view newer than `seen` exists or effects are
/// pending; drains everything pending in one call.
pub fn next_batch(&self, seen_view: u64) -> Batch  // Batch { view: UiView, effects: Vec<Effect> }
```

The `ViewSlot` (condvar) already coalesces view versions; add a pending-effect queue to
the same slot, woken by the same condvar. The pull loop: publish `view` to the StateFlow,
run `effects` in order, loop.

**Why this shape wins.**
- The calling thread is a JVM thread from birth: no `AttachCurrentThread` per callback, no
  `Thread-<n>` rename churn (the measured disease), no `JNA Cleaner` pressure.
- Rust can never publish faster than Kotlin consumes: bursts coalesce inside `ViewSlot`
  (latest-wins) while effects queue losslessly — I2 and I3 together.
- Backpressure: the effect queue is **unbounded with loud telemetry** — events are
  user/platform-rate, so a growing queue is a bug to diagnose, not a runtime condition to
  handle. A pending-count gauge logs a warning at 128 pending and an error at 1024. Never
  drop (that violates I1) and never block the pump on the queue (that stalls the core and
  defeats the condvar's view coalescing). The earlier bound-plus-"core note" policy was
  incoherent: a full queue with no dropping forces a producer block, and a blocked pump
  has nothing left to process a note.

**Files.** `core.rs` (`ViewSlot`, `next_batch`, delete the callback field),
`event.rs`/lib.rs (drop `UiShell` from the exported surface — **uniffi ID change**,
bindings regenerate at build), `Core.kt` (the executor becomes the pull loop;
`CoreShell` dies), no ViewModel changes.

**Tests.** The soak test from Phase 0 plus a `next_batch` unit test (blocks, wakes on
version bump, drains effects, respects `seen`). Run the host JVM bridge tests too
(`NativeBridgeTest` drives the real JNA bridge) — they catch the binding break before any
device install. The churn counter on device must go flat (`Thread-N` stable across
minutes).

**Risks.**
- Bindings regenerate (UniFFI checksum change) — the build already regenerates per build.
- The pull thread must be the ONLY caller (`&self` interior mutability already assumes
  single consumer for the slot drain) — enforce it with an `AtomicBool` claim on
  `next_batch` (second claimant panics loudly), not a doc comment.
- **Supervise the pull loop** like the pump: per-effect `runCatching` already isolates
  effect failures, but a panic outside it (or executor-thread death) means a silently
  frozen app with no crash to notice. Catch, log at ERROR, keep the loop alive.
- Shutdown: `shutdown()` must wake the condvar with `closed` so the pull thread exits
  (the machinery exists in `next_view`).

Effort: 2–3 days. Land behind the Phase 0 soak test.

---

## 4. Phase 3 — Settled vs ephemeral state (I5) — LANDED
The version bumps on `Model::settled()` comparisons only: the readings
(`rtt_ms`, `listening_stats`, `transport_drops`, `callback_frames`) and
the reconnect bookkeeping (`retry_failures`, `address_attempt`,
`last_attempt`, `shown_version`) are normalized away — they still ride
the view (the diagnostics screen reads them there) and still wake the
pull, they just cannot bump the version. The bookkeeping stays in the
Model as fields (normalized by `settled()`) rather than moving to a side
struct: the version cannot see them, which is the part that mattered.

**Change.** The per-packet readings (`rtt_ms`, `listening_stats`, `transport_drops`,
`callback_frames`) leave the diffed `Model`'s version decision (mic level is already
outside it — `Shared.level` + `microphone_level()`, never in `UiView`):

- A `Readings` struct next to `Shared.level` (same pattern: `Mutex<Option<Readings>>`,
  written by the engine status path, never part of any equality).
- `UiView` keeps carrying them for the diagnostics screen. **Wake vs version split:** the
  condvar wakes on *any* model change; only the **version** bumps on *settled* changes
  (compare `settled()`-projected views for the bump — the engine's `settled()` already
  defines the split; the model just has to honor it). Wake-on-readings is what keeps the
  diagnostics screen live: it renders off the pushed view (`SessionUi.kt` reads `rttMs`
  etc. from the view), and the earlier "it already pulls readings explicitly" claim was
  wrong — the 500 ms poll is wired to an empty lambda and `RefreshReadings` has no
  producer. Without wake-on-readings the screen would freeze on a quiet connection.
- The reconnect bookkeeping (`retry_failures`, `address_attempt`, `last_attempt`) leaves
  the model too (private to the tick's logic or in the same side struct) — the screens
  never read it.

**Deliverable.** The Phase 0 soak test now proves ZERO version bumps while idle-connected
(readings-only emissions are legitimate and don't count); the diagnostics screen stays
live on pushes. The dead `EngineOp::RefreshReadings` and the poll wired to `{}`
(`DevicesUi.kt:115`) either get wired to a real event or get deleted — with
wake-on-readings the poll is redundant.

**Risks.** The diagnostics screen reads `status.status?.rttMs` etc. through the view —
keep the fields flowing in the view payload, only out of the version decision. Careful
with `partial_cmp`-style float jitter: nothing ephemeral may sneak back into any
`PartialEq` that feeds a version bump.

Effort: 1–2 days. Rides naturally with Phase 2's `Batch` design.

---

## 5. Phase 4 — Platform callbacks off the main thread (I4) — LANDED
Both discovery instances run on one dedicated `HandlerThread`
(`omamic-nsd`); every `main.post` trampoline and the main-confined maps are
confined to that worker instead, and the `registerServiceInfoCallback`
executor posts there. The `changed`/`failed` callbacks were already
thread-safe (they feed `Core.process` and an atomic). The USB path
already ran on `Dispatchers.Default` — no change needed. `AudioDeviceCallback`
stays on main, forwarding events only.

**Change.** NSD and friends run on a dedicated `HandlerThread` ("omamic-nsd") or executor:

- `NearbyDiscovery`: constructor takes the worker's handler/executor; the
  `Executor { main.post(it) }` trampoline and the main-confined maps go away (state guarded
  by confinement to the worker thread or a lock). The 100 ms coalescing flush (already
  committed) stays — it bounds parse/publish work regardless of callback rate.
- `UsbMdns.resolve` + `followUsb` already run on `Dispatchers.Default`, and the broadcast
  receiver already only enqueues to a conflated channel from main (`EffectSink.kt:69,
  77-92`) — **no change needed here**; this phase's remaining scope is `NearbyDiscovery`
  alone.
- `AudioDeviceCallback` in `SessionService` keeps main (it touches the service), but only
  forwards events to `Core.process` (already true).

**Deliverable.** During a deliberate mDNS storm (a chatty network or the desktop
re-announcing), the main thread shows ~0% and the UI stays interactive. Test: soak the
device on the incident network with the discovery forced on (unplug the desktop), watch
`Choreographer` + `top -H`.

Effort: 1–2 days. Independent of Phases 1–3; can land any time after Phase 0.

---

## 6. Phase 5 — Discovery lifetime, reconnect UX, cleanup — LANDED

1. **Discovery lifetime:** VERIFIED in the code — a live session's status folds push
   `Discover { start: false }`, whose handler stops the screens' discovery (idempotent).
2. **Reconnect display:** DECIDED — no change. The engine holds Reconnecting between
   quiet retries (steady), and the settled split stopped the per-attempt recompositions,
   so the card no longer flaps.
3. **Mute semantics:** UNIFIED — both arms share one `mute()`; the notification's is
   gated on running audio (the notification only shows while it runs).
4. **Probe retirement:** LANDED — `pump_sample` deleted; the `omamic` event/effect/update
   logs stay.
5. **Dead pull plumbing:** resolve `EngineOp::RefreshReadings` and the poll wired to `{}` —
   wire both to a real event or delete them (Phase 3 forces the decision).
6. **The null-callback switch rows:** the direction cards are `toggleable` rows with
   `Switch(onCheckedChange = null)` (`DevicesUi.kt:650-670`); the mute row is a `clickable`
   `SettingRow` with the same null-callback switch (`DevicesUi.kt:562-573`). Both are
   correct — leave as is; do not add a second click handler.

---

## 7. The per-phase acceptance gate (run for every phase)

```
cargo test -p omamic-phone            # all green (54+)
cargo clippy -p omamic-phone --all-targets
$env:PATH = "$env:USERPROFILE\.cargo\bin;" + $env:PATH
.\gradlew.bat :app:testFossDebugUnitTest --console=plain   # host JVM tests through the real JNA bridge
#   (24/26 on Windows: IdentityStoreTest.concurrent and NearbyUpdatesTest fail on the
#    CLEAN tree too - pre-existing Windows-host failures; CI/Linux runs them green.
#    The bar here is: no NEW failures.)
.\gradlew.bat assembleFossDebug --console=plain
adb install -r app\build\outputs\apk\foss\debug\app-foss-debug.apk
# on device: tap mic ON → service foreground (types=0x80); tap OFF → service gone;
# logcat -s omamic:D OmamicDebug:V shows event/effect/update lines, no flood;
# ps -T churn counter flat; Choreographer clean; idle CPU ~0%.
```

Soak-test the device overnight (connected, screen off) and check battery attribution in
the morning — Phase 2 + 3 should make the app invisible to battery stats while idle.

---

## 8. Sequencing and estimates

| Phase | Depends on | Effort | Payoff |
|---|---|---|---|
| 0 Guardrails | — | 0.5 d | makes everything else safe |
| 1 One pipe | 0 | 1–2 d | I1: dropped effects unrepresentable |
| 2 Pull FFI | 0, 1 | 2–3 d | I3 + I2: churn dies, backpressure |
| 3 Settled split | 2 | 1–2 d | I5: readings can't bump the view |
| 4 NSD off main | 0 | 1–2 d | I4: storms can't touch the UI |
| 5 Cleanup | 2, 3 | 0.5 d | tidy |

Total: roughly a week of focused work, each phase independently shippable and revertible.
