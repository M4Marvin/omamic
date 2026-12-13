# Wave 2.5 Plan: Real Jitter-Floor Fix, Full Telemetry & Degraded-Link (`tc netem`) Proof

## Objective
Wave 2 passed on a lossless LAN, which left three critical gaps unverified:
1. **WP2.2 Fast-Grow Audit:** Verify whether fast-grow actually grows the *playout scheduling buffer* or only inflates `self.delay` (telemetry). Fix it from first principles if it is telemetry-only.
2. **Opus FEC Decode Audit:** Wave 2 enabled Opus in-band FEC on the encoder, but `Decoder::decode` historically passed `false` for the FEC argument—verify whether FEC is actually decoded on loss.
3. **Observability & Degraded-Link Proof:** Surface `late`, `concealed`, `resets`, and `buffer_ms` in logs, fix the `"Try again"` button regression, and run a controlled `tc netem` jitter + packet-loss hardware benchmark on the phone.

**Non-Negotiable Rules:**
- Preserve the RT audio contract in `crates/phone/src/audio.rs`: zero allocations, zero drops of heap types, zero mutexes, zero logging in `omamic_capture` / `omamic_render` / `omamic_fault`.
- **Network safety:** Every `tc qdisc` command MUST be paired with a cleanup trap (`sudo tc qdisc del dev <IFACE> root`) so the host NIC is never left degraded.

---

## WP 1: Audit & Fix Real Playout Buffer Growth (`crates/core/src/media/receiver.rs`)

### What to Audit
Inspect `crates/core/src/media/receiver.rs`:
- In the original codebase, `self.delay` is an unclamped EMA used **only** for `buffer_ms()` telemetry, whereas actual playout scheduling is controlled by `first_deadline`, `evaluate()`'s `floor`, and `self.adjust`.
- Check what Wave 2's fast-grow actually mutated. If it only added `+15 ms` to `self.delay` without raising the scheduling `floor` or `adjust`, then fast-grow is a **no-op on actual buffering**.

### First-Principles Fix (if telemetry-only)
Do NOT slam `self.adjust` directly on every conceal (which caused a reset in the 120 s drift test). Instead, separate **dynamic headroom** from **clock-drift adjustment**:
1. Add `dynamic_headroom: f64` (seconds, initialized to `0.0`, capped at `0.100` s = 100 ms) to `Receiver`.
2. Include it in `evaluate()`'s floor calculation:
   ```rust
   let floor = self.render_quantum as f64 / RATE + MARGIN + RESCUE_HEADROOM + self.dynamic_headroom;

```

3. **Fast-grow trigger:** On a late packet (`distance < 0` missed slot) or a concealed frame (starvation or missing slot with newer packet), immediately bump `self.dynamic_headroom = (self.dynamic_headroom + 0.015).min(0.100)` AND shorten the next `evaluate()` check so the ASRC begins stretching (`speed = 0.995`) within **one frame / ≤100 ms** instead of waiting for two full 2 s windows (4 s).
4. **Slow-shrink trigger:** Only inside `evaluate()` after two clean 2 s windows (zero new `late` and zero new `concealed` during the window), decay `self.dynamic_headroom = (self.dynamic_headroom - 0.010).max(0.0)`.
5. **Unit tests:**
* Add a test proving that a 30 ms step-increase in packet jitter causes `dynamic_headroom` and actual playout buffering (measured by `needed_at - slot.arrival`, not just `self.delay`) to grow within <1 s and stop concealing, without triggering a `clear()` reset.
* Verify the existing 120 s clock-drift test still passes with **0 resets**.



---

## WP 2: Verify Opus In-Band FEC Decode Path (`crates/core/src/media/codec.rs`, `receiver.rs`)

### What to Audit

1. Check `crates/core/src/media/codec.rs::Decoder::decode`: `decode_float_to_slice(packet, out, false)` historically hardcoded `fec = false`.
2. Check whether `Receiver::decode_next` ever invokes FEC decode on the *next* arriving packet when a slot is missing and has no redundant tail (e.g., when a tight MTU dropped the redundant tail, or during a 2-packet burst).
3. **Fix:**
* Add a `decode_fec(next_packet, out)` method (or `fec: bool` parameter) on `Decoder` calling `decode_float_to_slice(next_packet, out, true)`.
* In `Receiver::decode_next`, when slot `seq` is missing and slot `seq + 1` is already present in the ring, decode `seq` using `decode_fec(slot[seq + 1], out)` instead of empty-packet PLC.
* Add a unit test in `codec.rs` / `receiver.rs` simulating a lost packet without a redundant tail (e.g., tight `path_limit`) and verifying FEC recovery runs cleanly without error.



---

## WP 3: Surface Full Media & Jitter Telemetry (Desktop + Phone)

### Desktop (`crates/desktop/src/stream.rs`)

* Add a 10-second periodic telemetry summary (logged at `info!` while streaming, plus a final flush on `Stop` / `Release` / `serve` exit) reporting:
* `late`, `concealed`, `resets`, `buffer_ms` (min / avg / max over the interval)
* `fill_mic_timeouts`, `oversized`, `push_errors`, `dropped_no_receiver`


* Zero allocations on audio callbacks; all logging stays on the async `serve()` task.

### Phone (`crates/phone/src/engine.rs`)

* In the supervisor/engine task (NOT on the RT audio thread), log a 10-second periodic `platform::log_warning` / `info` summary while streaming (plus final flush on stop) reporting:
* `ListeningStats`: `late`, `concealed`, `buffer_ms` (min / avg / max)
* `transport_drops`, `rtt_ms` (min / avg / max), `AudioInfo.source`, `AudioInfo.input_xruns`, `AudioInfo.output_xruns`.



---

## WP 4: Fix `"Try again"` No-Op Regression

**Files:** `android/app/src/main/java/audio/omamic/MainActivity.kt`, `android/app/src/main/java/audio/omamic/SessionViewModel.kt`

* Wave 1.5 guarded `authorize(null)` so it does not start `SessionService` when both directions are off, which made the `connect = { vm.authorize(null) }` callback in `MainActivity.kt:71` a no-op when disconnected.
* **Fix:** Wire `connect` / `"Try again"` in `MainActivity.kt` to `vm.connect()` (which runs on `Dispatchers.IO` via `commandMutex` and reconnects the engine without starting the foreground service until audio is actually requested).

---

## WP 5: Live Degraded-Link Hardware Benchmark (`tc netem`)

### Setup

1. Verify `cargo test --workspace` and `ANDROID_HOME=~/Android/Sdk ./gradlew testFossDebugUnitTest testPlayDebugUnitTest` pass with **0 errors, 0 warnings**.
2. Build and install `installFossDebug` on the connected phone, and start the newly built desktop `omamic` daemon with `OMAMIC_LOG=debug` redirected to `/tmp/omamic-desktop-netem.log`.
3. Identify the active LAN/Wi-Fi interface on the PC:
```bash
IFACE=$(ip route get <PHONE_IP> | awk '{for(i=1;i<=NF;i++) if($i=="dev") print $(i+1); exit}')

```


4. Always wrap `tc` runs with cleanup:
```bash
trap "sudo tc qdisc del dev $IFACE root 2>/dev/null || true" EXIT

```



### Run 3 Standardized 60-Second Profiles (Bidirectional: Mic + Listen-Back)

1. **Profile A — Lossless Sanity (30 s):**
* No `tc` shaping. Confirm 0 drops, 0 resets, baseline `buffer_ms` and `rtt_ms`.


2. **Profile B — Jitter + Random Loss (60 s):**
```bash
sudo tc qdisc replace dev "$IFACE" root netem delay 20ms 15ms distribution normal loss 2%

```


* Stream 30 s screen-on + 30 s screen-off (`KEYCODE_SLEEP`).
* Record 15 s of `"omamic Microphone"` to `/tmp/mic-netem-jitter.wav`.


3. **Profile C — Correlated Wi-Fi Burst Loss (60 s):**
```bash
sudo tc qdisc replace dev "$IFACE" root netem delay 10ms 5ms loss 5% 25%

```


* Stream 30 s screen-on + 30 s screen-off.
* Record 15 s of `"omamic Microphone"` to `/tmp/mic-netem-burst.wav`.


4. **Recovery Check (20 s):**
* Run `sudo tc qdisc del dev "$IFACE" root` *while still streaming* and watch the next two 10 s telemetry summaries to confirm `buffer_ms` / `dynamic_headroom` decays smoothly back toward baseline without audio glitches.



---

## Final Report Format

Output:

1. **WP 1 & WP 2 Audit Findings:** Confirm whether Wave 2's fast-grow was telemetry-only and whether Opus FEC decode was missing, plus exact fixes and unit test results.
2. **Degraded-Link Telemetry Table:**

| Metric | Profile A (Lossless, 30 s) | Profile B (20±15 ms, 2% loss, 60 s) | Profile C (10±5 ms, 5% burst, 60 s) | Post-Recovery (20 s) |
| --- | --- | --- | --- | --- |
| Session drops / reconnects |  |  |  |  |
| `fill_mic` timeouts |  |  |  |  |
| `resets` (PC / Phone) |  |  |  |  |
| `late` (PC / Phone) |  |  |  |  |
| `concealed` (PC / Phone) |  |  |  |  |
| `buffer_ms` min / avg / max (PC) |  |  |  |  |
| `buffer_ms` min / avg / max (Phone) |  |  |  |  |
| `rtt_ms` min / avg / max |  |  |  |  |
| `transport_drops` / `oversized` |  |  |  |  |
| `AudioInfo.source` & xruns |  |  |  |  |

3. **Pass Criteria:**
* **0** session drops across all 3 profiles.
* **0** receiver `resets` in Profile B.
* `buffer_ms` visibly grows in Profile B/C and shrinks back in Post-Recovery.
* Confirm `sudo tc qdisc show dev "$IFACE"` is back to default (no leftover `netem`).


