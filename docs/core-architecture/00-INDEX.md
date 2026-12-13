# 00 — Index: omamic Core Architecture

Exhaustive, code-only audit of the omamic core (workspace, daemon, transport,
wire protocol, audio/DSP, desktop OS backends, Android core/bridge). Every
claim in `01`–`06` cites `path:line::symbol` against the audited tree; every
CRITICAL/HIGH was re-verified by the orchestrator. `07` is the deduplicated
master register. Source code was not modified.

## Documents

| File | Covers | Lines |
|---|---|---|
| `01-WORKSPACE-AND-DAEMON.md` | Crate graph, features/`#[cfg]`, daemon startup/shutdown/signals, CLI (`omamic`, `doctor`, `devices`, `forget`), persistent paths/settings/logs, Windows tray + pairing window | 1,772 |
| `02-DISCOVERY-PAIRING-TRANSPORT.md` | mDNS/NSD discovery, USB path, QUIC/TLS config, certificate pinning, 6-digit SAS pairing, trust store, revocation | 528 |
| `03-WIRE-PROTOCOL-AND-STATE.md` | Control framing/`Record`/`Message`, 20-byte media header layout, stream-vs-datagram map, versioning, both state machines, keepalives, error matrix | 1,113 |
| `04-AUDIO-PIPELINE-AND-DSP.md` | Both audio directions end-to-end, Opus config verbatim, jitter buffer/ASRC, DeepFilterNet3/RNNoise/EQ/compressor chain order, output/error audit | 1,894 |
| `05-DESKTOP-AUDIO-BACKENDS.md` | PipeWire + PulseAudio backends, WASAPI, `omamic-vad` kernel driver + IOCTL/ring protocol, `drvinst`, Linux↔Windows parity matrix | 567 |
| `06-ANDROID-CORE-AND-BRIDGE.md` | Oboe capture/playback, ForegroundService/WakeLock/WifiLock, UniFFI boundary inventory, engine threading/lifecycle (no UI) | 757 |
| `07-ISSUES-AND-INVARIANTS.md` | Deduplicated verified register (111 issues), critical invariants, tech-debt inventory, doc-vs-code contradictions | this set |

## System at a glance

```
Android phone                                    Linux / Windows PC
┌──────────────────────────────┐                 ┌─────────────────────────────────┐
│ Kotlin UI (out of scope)     │                 │ omamic daemon (Rust, tokio)     │
│ SessionViewModel ──UniFFI──▶ │                 │  ├─ mDNS publish (_omamic._udp) │
│ omamic-phone Engine (Rust)   │   QUIC/TLS      │  ├─ QUIC server, pairing/approve │
│  ├─ Oboe capture 48k mono    │◀───────────────▶│  ├─ Opus decode, jitter/ASRC     │
│  ├─ Opus encode 10ms frames  │  streams+      │  ├─ DSP: DFN3 / RNNoise / EQ     │
│  └─ Supervisor/reconnect     │  datagrams     │  ├─ PipeWire/Pulse virtual mic   │
│ Oboe playback 48k stereo     │◀───────────────▶│  └─ listen-back capture          │
│ (PC audio → phone speaker)   │                 │ Windows: WASAPI + omamic-vad    │
└──────────────────────────────┘                 │  kernel driver (WaveRT + ring)   │
  mDNS/NSD browse (Kotlin)                       └─────────────────────────────────┘
```

Audio is 48 kHz throughout, 480-sample (10 ms) Opus frames (mic ceiling
80 kbit/s, playback 192 kbit/s), loss protection via an application-level
redundant tail — not Opus FEC (never enabled in code). Transport is QUIC
over Wi-Fi (UDP 47165, mDNS 5353); the USB path exists in source but is not
wired into the shipped Android app (07 H-10).

## Executive summary — top issues (see 07 for full register)

**4 CRITICAL · 20 HIGH · 43 MEDIUM · 44 LOW (verified, deduplicated from 116 raw).**

1. **Pairing SAS is bypassed on Android (C-1, security).** Kotlin derives
   `trusted` from fingerprint shape, so phone-side code confirmation never
   gates pinning for discovered/QR computers. Combined with H-06/H-07/H-08
   (desktop pins before phone confirms; grindable 6-digit code; QR window
   auto-approves anyone), the pairing ceremony's MITM defence is largely
   illusory today. Fix C-1 first — it is the smallest change with the
   largest security delta.
2. **Windows driver has a kernel use-after-free race (C-2/H-16).** `SetState`
   STOP cancels the timer without flushing the DPC and clears the flag the
   destructor checks; the destructor also frees MDL pages without unmapping.
   Static analysis only (no WDK build on the audit box) — reproduce on
   Windows before/while fixing.
3. **Android service shell is disconnected from the engine (C-3, H-17–H-19).**
   The ViewModel's `service` field is never set (companion static is set
   instead), so wake/Wi-Fi locks and notifications never run; the Wi-Fi
   release guard is inverted, so fixing C-3 alone would leak Wi-Fi locks.
   Screen-off reliability and battery both ride on this cluster.
4. **Main-thread blocking engine calls (C-4, H-20).** Several ViewModel
   commands call the blocking 30 s-timeout `Engine.request` on the Main
   dispatcher and swallow failures; `statusLoop` dies permanently on first
   exception. ANR risk on every slow connect.
5. **Silent media blackholes (H-12).** Both endpoints discard receiver
   push/render errors; a desynced direction reports "running" while
   delivering silence. Cheap to fix (log + counter + health signal), high
   diagnostic value.

## Start here (reading order by task)

- **Debugging pairing/connectivity incidents:** 02 §4 → 07 C-1/H-06/H-07/H-08 → 03 §9 (state machines).
- **Modifying the wire format:** 03 §5 + §2 → 04 §4.3 (tail) → 07 invariants 1–3. Change both peers' pinned versions together.
- **Audio glitches/latency:** 04 §2 (dataflow) → §6 (jitter buffer) → §7 (DSP deadlines) → 07 H-12/H-14.
- **Windows driver work:** 05 §5 → 07 C-2/H-16 (read the DPC/MDL findings before touching `minwavert.cpp`).
- **Linux backend work:** 05 §2–§3 parity notes → 04 §5 (ring contract).
- **Android lifecycle/battery:** 06 §8 → 07 C-3/H-17/H-18/H-19, then C-4/H-20 for UI-thread freezes.
- **Daemon shutdown/CLI surprises:** 01 §6–§8 → 07 H-01/H-03/H-04.

## Method and limits

Code-only; README/docs/comments were treated as claims to verify, and every
contradiction found is listed in 07. Windows driver and FFI code was audited
statically (no MSVC/WDK on the audit host; no device/emulator runs), so
kernel-test and Doze-magnitude claims are marked `[UNVERIFIED / AMBIGUOUS]`
in the source documents. Line citations are exact for the tree as audited —
re-verify before relying on them after code motion.
