# Omamic — Core Engine Audit (Tear lens)

**Status:** Audit report, code-as-truth. Written 2026-12-14 against the working tree
described in §1.3. The older docs in this repo (`docs/`, `CORE-ENGINE-*.md`,
`README.md`) were deliberately **not** used as evidence, per the audit request,
because they are outdated. Every factual claim below cites `path:line` in the
*code*. Where a line was re-read by the lead auditor in this session it is marked
**[V]**; where it comes from a subagent that read the full file but was not
re-verified line-by-line by the lead it is marked **[S]**.

**Audience:** a senior engineer (or a future model) who must modify, debug, or
re-architect Omamic without re-reading the whole tree. §2 is the map. §3 is the
protocol/flow reference. §4 is the ranked issue list. §5 is the complete,
de-duplicated finding register with evidence. §6 is the test-coverage map. §7 is
fix sequencing. §8 lists what was *not* checked.

---

## 1. Provenance, method, and how to use this document

### 1.1 Method

1. Tear was cloned fresh (`https://github.com/anomalyco/tear`) and its philosophy
   read in full: `PRINCIPLES.md` (17 principles), `DETERMINISM.md` (Rings 0–3,
   5 gates, 5 PR-evaluation tests), `README.md`, `AGENTS.md`, `skills/tear/SKILL.md`.
2. Omamic's core engine was mapped from code only (workspace manifests, entry
   points, then subsystem by subsystem).
3. Eight read-only subagents audited disjoint scopes in parallel:
   (a) Tear-principles translation; (b) `crates/core` transport/protocol/session;
   (c) `crates/core` media (receiver/codec/limiter/pcm/wake);
   (d) `crates/state` vs the real implementations; (e) desktop engine;
   (f) phone engine + Kotlin bridge; (g) test quality; (h) a grep-wide
   nondeterminism sweep.
4. The lead spot-verified every headline claim in source before including it
   (the [V] markers). Findings only one agent reported and the lead did not
   re-read are [S] — their file:line was produced by an agent that read the file,
   but treat them as "confirm before you build on this" rather than gospel.

### 1.2 The Tear principles used as the audit yardstick

Tear is a toolkit for finding concurrency/state/protocol bugs by driving *real*
apps deterministically. The parts of its philosophy applicable to auditing
*another* codebase's engine (from `PRINCIPLES.md` + `DETERMINISM.md`):

| # | Principle | Omamic symptom when violated |
|---|---|---|
| T1 | Real code over simulation; no second implementation kept in step (shadow model); mock only external boundaries | A parallel re-implementation of session/pairing logic whose tests pass while production drifts |
| T2 | State is optional in a test and never replaces the app under test; verify at the public surface | Model-vs-model tests; fixture servers that re-implement production rules |
| T3 | Every source of nondeterminism is an explicit input: clocks, timers, randomness, task/message order, external replies. No disconnected second clocks, no ad-hoc PRNGs, no silent leaks | `Instant::now()` buried in a policy function; two clocks governing one 60 s window; retry jitter sampled ambiently |
| T4 | Explicit state machines: one enum whose variants hold only that phase's state — not loose booleans/`Option` fields permitting impossible states | Impossible-state structs (`started && !connected && device.is_some()`) |
| T5 | Every check must be seen to fail (planted-bug validation) | A verifier whose deletion keeps the suite green; tests that early-return when the component is missing |
| T6 | Failures are reproducible exactly (seed/token/minimal case); repeatability is measured | Sleeps pacing assertions; failures needing wall-clock luck to reproduce |
| T7 | Concurrency must be *explored*: schedule choice points, concurrent rounds, hold/cut/delay/reorder fault injection — not just threaded code with happy-path tests | Only in-order, lossless, localhost tests for a protocol that must survive reorder/cut/duplication |
| T8 | One rule lives once; exact identity/typed boundaries | Same timeout/token/epoch rule defined differently in Rust, Kotlin, and a second crate |

Scope note: UI cosmetic code (Compose screens, tray rendering) was excluded by
request. Engine-adjacent Kotlin (`SessionController`, `SessionService`,
`IdentityStore`) was included where it owns session/trust/persistence decisions.

### 1.3 Repository state this audit was taken against (read this first)

This tree is a **fork of an active session** with large uncommitted work. At audit
time `git status` showed (abridged):

- HEAD: `1a05fd6 Wave 4.7: zero-idle multicast lock …`
- Modified core files incl. `crates/core/src/media/receiver.rs`,
  `transport.rs`, `media/codec.rs`, new `media/limiter.rs`,
  `crates/desktop/src/stream.rs`, `pairing.rs`, `audio/backoff.rs`,
  `crates/phone/src/engine.rs`, `android/.../SessionController.kt`,
  workspace/`Cargo.toml`/`Cargo.lock`.
- **`crates/state/` untracked** (new crate, see finding M-10), plus untracked
  `CORE-ENGINE-REPORT.md`, `CORE-ENGINE-DOSSIER.md`, `docs/vision.md`.
- `docs/core-architecture/*.md` and `docs/plans/WAVE-2.5-…md` **deleted** in the
  working tree (by the other session).

Consequences: (1) line numbers are against this working tree — re-grep before
editing; (2) several findings are *in the in-progress rewrite itself*
(receiver, transport seam, `crates/state`) — this is a review of work in flight,
not only of released code; (3) nothing in this audit modified any file except
this report.

### 1.4 Executive summary

The shipped v2 engine is well-built where it has been model/property tested:
TLS/QUIC setup fails closed, the control read path is cancellation-safe, the
Opus codec/limiter/backoff curves are proptest-pinned, and `crates/state`'s
*internal* determinism discipline (sans-IO, explicit `MonoMs`, `BTreeMap`) is
exemplary. Remaining risk concentrates in four places:

1. **Live concurrency bugs in shipped code** — DFN voice replies that may never
   wake their waiter (M-01), pairing Confirm beating Cancel (M-02), jitter-buffer
   edge cases that drop valid audio (M-03/M-04), non-cancellation-safe control
   writes (M-05).
2. **Boundary races that decide trust or routing by timing** — approval expiry
   coin flips (M-09), route-apply ordering (M-06), unbiased session selects (S-11).
3. **A second implementation (`crates/state`) that is unwired, already drifted
   on security-relevant rules, and unsafe to cut over as-is (M-10).**
4. **Checks that cannot fail** — the cert pin, the ignored real-daemon tests,
   vacuously-passing DSP tests (S-15/S-16): the suite is greener than the system
   it claims to cover.

Assumed load for severity judgements: **one phone ↔ one desktop on a trusted-ish
LAN, but pairing happens on an untrusted LAN and audio has hard real-time
deadlines.** Single-user scale excuses some unbounded structures; it does not
excuse races in pairing, route application, or the audio deadline path.

---

## 2. What Omamic is (from code)

### 2.1 Product shape

Omamic turns an Android phone into a microphone for a desktop:

- **Phone → desktop (Mic stream):** phone mic capture → Opus 48 kHz mono →
  QUIC datagrams → desktop renders it into a virtual microphone device
  (PipeWire/PulseAudio on Linux, WASAPI on Windows).
- **Desktop → phone (Playback stream):** desktop captures a chosen output
  device → Opus 48 kHz stereo → phone plays it (hear your PC through the phone,
  or a duplex headset path).
- Control, pairing, ownership ("which phone owns the audio right now"), route
  and voice-settings application all travel on **one QUIC bidirectional stream**
  as JSON records; media travels as **QUIC datagrams** with a 20-byte header.

Both directions share one session abstraction (`Config { stream, epoch }`):
starting a stream requires a strictly increasing per-stream `epoch`, so stale
Start packets from a previous session cannot resurrect audio.

### 2.2 Workspace and crates

Root `Cargo.toml`: workspace `members = ["crates/*"]`,
`default-members = ["crates/core", "crates/desktop", "crates/state"]`, edition
2024, `rust-version 1.99`, version `0.7.0`. Pinned deps include `quinn 0.11.12`,
`rustls 0.23.46` (ring), `tokio 1.54.1`, `opusic-c 1.6.1` (feature `dred`),
`rubato 5.1.0`, `rtrb 0.4.1`, `proptest 1.12.0` **[V]**.

| Crate | Package | Role | Depends on `omamic-state`? |
|---|---|---|---|
| `crates/core` | `omamic-core` | Wire protocol v2, QUIC/TLS transport, `Session`/trust/SAS, media codec+receiver+limiter, PCM ring, wake primitive, pairing URI | **No** |
| `crates/desktop` | `omamic` (binary) | Daemon: QUIC server, pairing Hub, streaming/route/voice application, PipeWire/Pulse/WASAPI backends, mDNS, CLI (`devices`, `forget`, `doctor`), settings/identity persistence | **No** |
| `crates/phone` | `omamic-phone` (staticlib+rlib, UniFFI) | Android engine: capture/playback via Oboe bridge, QUIC client, pairing client, identity registry, reconnect supervisor | **No** |
| `crates/state` | `omamic-state` | **New, untracked.** Pure sans-IO "wire v3" domain cores (`DesktopCore`, `PhoneCore`, wire types, trust, registry, SAS) with explicit time/entropy inputs; `clippy.toml` bans ambient clocks/locks/threads/fs | — (nothing depends on it) |
| `crates/uniffi-bindgen` | — | Bindgen helper binary (3 lines) | No |
| `android/` | `audio.omamic` | Kotlin app: Compose UI, `SessionController` (engine orchestration), `SessionService` (foreground service), `IdentityStore` (encrypted registry) | Calls Rust via UniFFI; `PairingUri.kt` delegates parsing to the Rust parser in `crates/core` (single source) **[S]** |

The last column is the most important structural fact in this report:
**`crates/state` is in `default-members` (so `cargo test` builds and blesses it)
while no production binary links it** [V: grep of all `Cargo.toml` files finds
only `crates/state/Cargo.toml` itself and `state/tests/model_sim.rs`].

### 2.3 Module map (engine-relevant)

**`crates/core/src/`** — `lib.rs` (36 lines) re-exports `media`, `pairing_uri`,
`pcm`, `protocol`, `session`, `transport`, `wake`, plus an `optional()` helper
for select branches **[V]**.

- `protocol.rs` (834 lines) — constants, `Record`/`Message` wire schema, bounds
  deserializers, media `Header`, `Endpoint`/`DesktopRoutes`/`VoiceSettings`.
- `protocol/types.rs` (26) — `DeviceId`/`Fingerprint` newtypes + hex.
- `transport.rs` (716) — QUIC endpoint/limits, three cert verifiers, `Control`
  (length-prefixed record read/write, poison semantics), `MediaSender`.
- `session.rs` (246) — `fingerprint`, `commitment`, `verification_code` (SAS),
  `Trust` (≤16 phones, eviction), `Session` (per-stream running config + epochs + revision).
- `media/receiver.rs` (2033) — jitter buffer / playout state machine + ASRC.
- `media/codec.rs` (503) — Opus `Encoder` (redundant-tail packing) / `Decoder`, bitrate `adapt()`.
- `media/limiter.rs` (96, new in working tree) — stateless output limiter/sanitizer.
- `pcm.rs` (118) — fixed 4096-byte SPSC ring between hardware callback and async loop.
- `wake.rs` (115) — eventfd (Linux/Android) / `Notify` (other) wake primitive + `WakeListener`.
- `pairing_uri.rs` (326) — QR/deep-link URI parse/format/validate.

**`crates/desktop/src/`** — `main.rs` (64; CLI dispatch `Run|Devices|Forget|ForgetAll|Doctor|Version|Help` at `main.rs:21` **[V]**),
`server.rs` (1053: `Ports` :55, `listen` :183, `serve_incoming` :311, `serve_connection` :336),
`stream.rs` (1871: `Streaming` :128, `RouteWork` :74 — the session/route/voice application loop),
`pairing.rs` (648: `Hub` :47 — connections, lease/generation, approval permit, rate limit, serialized persist),
`settings.rs` / `identity.rs` (JSON persistence, see §3.6), `ui_state.rs` (QR token + prompt state),
`approval.rs` (527; terminal / Linux notification / Windows toast human approval),
`discovery.rs` (mDNS publisher), `devices.rs` (512; CLI registry ops),
`audio/` (`mod.rs` backend selection, `backoff.rs`, `mic.rs`, `tone.rs`,
`pipewire/{mod,capture}.rs`, `pulse/{mod,capture}.rs`, `wasapi/{mod,capture}.rs`,
`voice.rs` + `voice/{worker,suppression,audit}.rs` — RNNoise/DeepFilterNet/DpdfNet).

**`crates/phone/src/`** — `lib.rs` (153; UniFFI surface: `protocol_version` :53,
`default_port` :59, remote enums/records) **[V]**, `engine.rs` (2869: `Engine` :283,
`Media` :588, `Connected` :844, `rpc_within` :941, `reconnect_delay` :186),
`audio.rs` (644; Oboe bridge consumer), `pairing.rs` (752; pairing client),
`identity.rs` (323; registry format + caps), `helpers.rs`, `failure.rs`, `host.rs`,
`android/{mod.rs, oboe_adapter.cpp/.h}`.

**`crates/state/src/`** — `lib.rs` (32; sans-IO enforcement), `desktop.rs` (2399;
`DesktopCore`), `phone.rs` (2230; `PhoneCore`), `wire.rs` (979; v3 wire types),
`types.rs` (812), `trust.rs` (405), `registry.rs` (511), `sas.rs` (126),
`session.rs` (196), `pairing_uri.rs` (383). Test: `tests/model_sim.rs` (2835)
wires state-DesktopCore ↔ state-PhoneCore through invented effect queues.

**Android/Kotlin (engine files)** — `SessionController.kt` (orchestrates `Engine`
via UniFFI; owns `trustedFromCameraQr` at :73 **[V]** and the `pair()` entry at
:367–369), `SessionService.kt` (foreground service; audio device callbacks :51),
`IdentityStore.kt` (AtomicFile + AES-GCM registry; `MAX_STORED = 32768` :138 **[V]**),
`PairingUri.kt`, `NearbyDiscovery.kt`, `Usb*.kt` (USB-tether discovery routes).

### 2.4 Runtime topology

```
Android phone                                        Desktop (Linux/Windows)
┌────────────────────────────┐                       ┌──────────────────────────────┐
│ Kotlin UI / SessionService │                       │ omamic daemon (main.rs)      │
│  SessionController ────────┼── UniFFI ──▶ Engine   │  server::listen / serve_*    │
│  IdentityStore (AES-GCM)   │   (crates/phone)      │  pairing::Hub (trust+lease)  │
│  Oboe capture/playback     │        │              │  stream::Streaming           │
└────────────────────────────┘        │ QUIC (TLS1.3) └──────────────────────────────┘
        crates/phone engine ═════════╪═══════════════ Audio backends:
        MediaSender / Control        │  control stream (JSON records)   PipeWire/Pulse/WASAPI
        Pairing client               │  datagrams (Opus media)          voice worker (RNNoise/DFN)
                                     ▼
                          mDNS discovery both ways; QR pairing URI carries
                          ip/port/fingerprint/token out-of-band
```

`crates/state` sits **outside** this diagram: nothing in either process calls it.

### 2.5 Build and test entry points (from manifests/code)

- Workspace default build/test: `cargo test` builds `core + desktop + state`
  (phone excluded from `default-members`, built for Android via the Gradle/UniFFI path).
- Test counts at audit time (grep `#[test]`/`#[tokio::test]`): core 79, desktop
  104, phone 44, state 65 **[V]**. Integration files: `crates/core/tests/secure_peers.rs` (605),
  `crates/desktop/tests/{routes.rs (1139), devices.rs (75)}`,
  `crates/state/tests/model_sim.rs` (2835).
- 10 desktop routes tests are `#[ignore]`d requiring pipewire/pulseaudio binaries
  (see S-15) **[V]**; 2 voice audit tests are `#[ignore]`d offline audits.
- Workspace clippy gates: `undocumented_unsafe_blocks`, `multiple_unsafe_ops_per_block`;
  `crates/state/clippy.toml` additionally bans ambient clock/lock/thread/fs types.
---

## 3. Protocol and flow reference (shipped v2 unless marked v3/state)

### 3.1 Wire v2 constants and record format

From `crates/core/src/protocol.rs:7-15` **[V]**:

```
VERSION = 2            ALPN = b"omamic/2"        PORT = 47165
HEADER = 20            MAX_DATAGRAM = 1100       MAX_CONTROL = 65536
FRAME = 480            APPROVAL_WINDOW = 60 s
```

- Control records: `{"version":2,"request_id":7,"message":{"type":"Start","payload":{…}}}`
  (`Record` :153, serde tag `type`/content `payload`), length-prefixed on the
  QUIC stream by `transport::Control`. Unknown fields are **skipped** on decode
  (forward-compatible); every bounded field is checked *while parsing*
  (`bounds::` deserializers: display names ≤64 chars, endpoint text ≤256,
  ≤32 endpoints, ≤8 suppression algorithms, gain/level ranges) **[V]**.
  `Record::encode` itself only size-checks — see finding N-04.
- Close codes are wire protocol (`protocol::close`, :23-40): `ENDED=0`,
  `FAILED=1` (phone treats as non-retryable/manual), `MOVED=0x20` (another
  phone took audio), `FORGOTTEN=0x21`, `STORAGE=0x22` (registry cannot save;
  daemon must restart), `NO_COMMON_PROTOCOL=0x178` (TLS `no_application_protocol`).
- Media header (20 B, `Header::write/parse` :93-145): `[0]=VERSION`,
  `[1]=flags` (bit0 `FLAG_REDUNDANT`), `[2..4]=stream wire id`,
  `[4..8]=epoch`, `[8..12]=sequence u32 BE`, `[12..20]=timestamp u64 BE`.
  Unknown flags are rejected. Media is always 48 kHz, 480-sample (10 ms) Opus
  packets; Mic mono (max 80 kbit/s), Playback stereo (max 192 kbit/s), floor = max/2.

### 3.2 Message set (`Message`, protocol.rs:160-232) **[V]**

`Capabilities{desktop}`, `GetState`, `ApplySettings{expected_revision, route}`,
`ApplyVoice{expected_revision, voice}`, `Start(Config)`, `Stop{stream}`,
`Status{revision, running:[Option<Config>;2]}`, `Error{code}`, `Unpair`,
`PairRequest{id, name, commitment, token?}`, `PairNonce`, `PairReveal`,
`PairResult{id, outcome}`, `PairConfirm{id, accepted}`, `GetOwnership`,
`Acquire{expected_generation}`, `Release`, `Ownership{generation, owner, owned}`.

`Route` currently has one variant `Mirror{name: Option<String>}` (:238-252);
`Endpoint::new` (:266-280) substitutes the name for an empty label and truncates
labels to 256 chars. `VoiceSettings` (:323-335) = `Suppression`
{None, Rnnoise, DeepFilterNet, DpdfNet} (:375) + `SuppressionLevel`
(Light/Balanced/Max/CustomDb(u8) clamped 3..=100 on decode) + `VoiceChainConfig`
(high-pass, gate/expander, auto-leveling; all default-on) + `eq_db [i8;3]`.
Integer gains exist specifically so NaN/∞ cannot cross the wire.

### 3.3 Transport (`crates/core/src/transport.rs`) **[V]**

- QUIC v1 only (`supported_versions(vec![1])` :28), one UDP socket per endpoint;
  IPv6 wildcard is dual-stack (`set_only_v6(false)`) with IPv4 fallback.
  Media sockets get DSCP-EF marking on Linux/Android (best effort).
- Limits (:116-132): 1 bidi stream, 0 uni streams; datagram recv buffer
  `32*MAX_DATAGRAM`, send `2*MAX_DATAGRAM`; stream window `MAX_CONTROL+4`;
  idle timeout 10 s, keep-alive 3 s. TLS 1.3 only, ALPN exact `omamic/2`,
  early data (0-RTT) disabled both sides — no replay surface.
- Three cert verifiers, all fail-closed (single cert ≤4096 B, empty chain,
  handshake signatures still verified via ring):
  `PinnedDesktopVerifier` (:306-321, exact pinned bytes — phone after pairing),
  `PhoneVerifier` (desktop side, any phone cert — trust is enforced *above*
  TLS by the Hub), `ProvisionalDesktopVerifier` (:243-284, pre-pairing; requires
  SAN `omamic.local`). All three retry verification at the cert's
  notBefore/notAfter boundary when the failure is a *clock* error
  (`ExpiredContext` clamp :141-152,182-187,257-260) because pinned self-signed
  certs carry no trust in their dates — only possession of the key matters.
- `Control::read` is cancellation-safe by design: partial bytes, the
  started-instant, and the rate count survive `select!` drops (:498-570);
  poison on timeout / bad length / decode error / rate-limit (32 records/s
  fixed window anchored at first byte). `Control::write_frame` is **not**
  symmetric — finding M-05.
- `MediaSender` (:628-662) caps packets at `min(path MTU, MAX_DATAGRAM)`,
  counts oversize/no-slot as drops, and submits with no await between the
  free-slot check and submission (its only await precedes submission, so the
  phone's pending-frame retry cannot double-send) **[S]**.

### 3.4 Session, trust, and SAS (`crates/core/src/session.rs`) **[V]**

- `fingerprint(cert) = SHA256(cert)` hex (:6); `commitment(nonce)` (:10-16) and
  `verification_code(phone_nonce, desktop_nonce, phone_id, desktop_id)` (:18-37):
  length-prefixed parts, domain separation, SHA-256 stretched 65 536 rounds,
  rendered as two 3-digit groups. Pure functions of explicit inputs.
- `Trust { phones: Vec<SavedPeer> }`, `MAX_PHONES = 16` (:39). `approve` (:70)
  rejects empty/oversized certs and names >64 chars, evicts `least_recent`
  (:62-66, `min_by_key(last_seen)`) when full; `touched` (:107) throttles
  last-seen writes to once per 24 h (`TOUCH_INTERVAL` :41).
- `Session` (:121-246): `pub running: [Option<Config>;2]`, `pub revision`,
  private `epochs: [Option<NonZeroU32>;2]`. `validate_start` (:135-142) uses
  wrapping serial comparison (`wrapping_sub as i32 <= 0` → stale/equal rejected);
  `stop` retains the epoch so a restart must advance it. In-code tests pin
  duplicate/stale rejection (:226-245 region). The pub fields are finding N-05.

### 3.5 Pairing flow (v2, as shipped)

1. Desktop shows a QR pairing URI (`pairing_uri::format`, prefix
   `https://omamic.m4marvin.com/pair#` :4,21-35): `v, ip, port, fp` (64-hex
   fingerprint), `name`, and a single-use 32-hex `token` in the **fragment**
   (never sent to a server). `validate` (:42-67) pins version 2, non-special
   IPv4, port ≥1024, name 1..64 chars, no controls.
2. Phone parses (Rust `parse` :71-150 — the same parser Android calls), connects
   with `ProvisionalDesktopVerifier`, checks the presented cert's fingerprint
   against the QR's `fp` **before** sending `PairRequest`
   (`crates/phone/src/pairing.rs:147,321-330`) **[V]**.
3. Commit-then-reveal: phone sends `PairRequest{commitment}` (**before** seeing
   the desktop nonce, so neither side can steer the code); desktop replies
   `PairNonce`; phone reveals `PairNonce`-counterpart… concretely
   `PairReveal{nonce}`; both compute the SAS code; the human compares codes
   (phone shows, desktop prompt shows) and the phone sends `PairConfirm`.
   The desktop persists trust **only after** `PairConfirm{accepted:true}`.
4. Approval gating: desktop needs a human Allow (terminal notifier /
   `approval.rs` paths, 60 s window) *unless* the request carries the QR token
   and the token is still bound/unspent (`ui_state` QR session, latched at
   handshake and re-spent at commit, `server.rs:599-611`) **[S]**, or the
   `--trusted` run flag is on. Android's own gate is stricter and separate:
   `trustedFromCameraQr = fromCamera && token!=null && fingerprint.len==64`
   (`SessionController.kt:73` **[V]**), token forwarded only then (:362) **[S]**.
5. After acceptance the phone pins the exact desktop cert bytes
   (`PinnedDesktopVerifier` thereafter) in its registry.

Ownership after pairing: `GetOwnership`/`Acquire{expected_generation}`/`Release`
lease the single audio owner; every lease change bumps `generation`
(`pairing.rs:33-36 hand_to`) so a stale acquirer cannot steal by CAS replay **[S]**.

### 3.6 Persistence (v2, as shipped)

- Desktop: `identity.json` (own cert/key + `Trust`) and `settings.json`
  (`Settings{route: Option<Route>, voice, trusted, revision…}`) in the identity
  directory from `crates/desktop/src/identity.rs` / `settings.rs:81`. Load is
  forgiving: unreadable/oversized `settings.json` is quarantined and defaults
  are used (`settings.rs:98-123`) **[V]**; missing fields default
  (`trusted=false`). Saves are atomic with a durability-poison if the registry
  can no longer be persisted (daemon must restart, close code `STORAGE`) **[S]**.
- Phone: registry of computers (endpoint, name, cert bytes, selected) in
  `crates/phone/src/identity.rs`, capped at `MAX_STORED = 32000` bytes of JSON
  (:83) **[V]**; Kotlin `IdentityStore.kt` mirrors it AES-GCM-encrypted with cap
  32768 (:138) **[V]**. Known-good formats of these files are the migration
  source a v3 cutover must read — see M-10(d).

### 3.7 Media pipeline

**Encode (both ends, `media/codec.rs`):** `Encoder::try_new[_at]` (48 kHz Opus,
`:53-64`) → `encode` (:137) packs the packet and, budget permitting, appends a
2-byte length + redundant copy of the previous frame as a tail (so one lost
datagram is rescued by the next). Sequence/timestamp advance only after a
successful encode+header write. `adapt(sent, now)` (:91) steps bitrate down on
sustained loss (>1 s) and recovers (>10 s); the clock is injectable
(`try_new_at`) and boundary-tested **[S]** — but production callers sample
`Instant::now()` (S-20/N-06).

**Decode/playout (desktop playback path, `media/receiver.rs`):**
`Receiver::push(packet, arrival: f64)` (:450) → 32-slot ring keyed by
sequence mod 32 (:194 `insert`) → `Receiver::render(now: f64, out)` (:890)
drives the playout enum:
`PlayoutState::{Priming|Streaming|Fading|Stalled}` (:90) with per-phase state
in variants (the one genuinely Tear-T4-shaped machine in the shipped code).
Constants (:16-44): `SLOTS=32` (320 ms max occupancy), `INITIAL_DELAY=12 ms`,
steady headroom grows 15 ms per concealed/late frame (cap 120 ms delay,
100 ms headroom), `STALL=250 ms`, starvation fade ~40 ms cosine
(`FADE_FRAMES`), ASRC via rubato with ratio clamped [0.991, 1.01] and drift
anchor range-guarded ±0.2 %, decode errors fall back to sanitized PLC
(never NaN) **[S]**. `FrameDecoder` trait (:46) lets tests inject an exact
sequence-tag decoder instead of perceptually-smeared Opus.

**PCM/audiodevices:** `pcm.rs` fixed ring; hardware callbacks are lock-free and
allocation-free (`rtrb`); `wake.rs` eventfd coalesces callback wakes.
Desktop capture backends: PipeWire (`audio/pipewire/`), Pulse (`audio/pulse/`),
WASAPI (`audio/wasapi/`), each behind the same capture trait; phone uses the
Oboe C++ bridge (`crates/phone/src/android/oboe_adapter.cpp`).

**Voice chain (desktop mic-injection path):** captured mic → voice worker
(`audio/voice/worker.rs`, 1502 lines): inline RNNoise path and background
DeepFilterNet path (batch job → inference thread → reply ring, 20 ms deadline,
60 ms first-frame grace, failure → `disabled` with 2–32 s backoff) → EQ/gain/
limiter (`limiter.rs`, `suppression.rs`). Finding M-01 lives in the background path.

### 3.8 The `crates/state` v3 design (what it is, before judging it)

`crates/state/src/lib.rs:1-6` **[V]**: "Pure sans-IO domain foundation for
omamic wire v3. This crate has no clocks, locks, threads, sockets, or entropy:
every function takes time, identity, and randomness as explicit arguments, and
`clippy.toml` makes the ambient alternatives compile-time errors. Legacy crates
keep running wire v2 until the cutover layers replace them with this crate."

Internally this is real and well-disciplined **[S]**:

- `DesktopCore`/`PhoneCore` consume typed events (`DesktopEvent`/`PhoneEvent`)
  and emit typed effects (`DesktopEffect`/`PhoneEffect`: Send, Persist, Spawn…)
  with `OpId`/`ReqId` correlation; time is `MonoMs`/`UnixSecs` parameters;
  storage is `BTreeMap`/`BTreeSet` (deterministic iteration); ids/epochs are
  `NonZero` newtypes; `OwnershipState` is an enum replacing v2's
  `(generation, owner, owned)` triple.
- Wire v3 (`wire.rs:11-18`): `VERSION=3`, ALPN `omamic/3`, same port/frame sizes,
  `deny_unknown_fields` everywhere (the opposite of v2's skip-unknown).
- `model_sim.rs` drives the two cores against each other through effect queues
  with a seeded splitmix RNG, virtual time, per-step oracle assertions, and
  checked-in proptest regressions — deterministic *within the model*.

The problem is not the crate's internal quality; it is that **it is a second
implementation of the same rules with no production wiring and no shared
golden vectors**, so every rule it shares with v2 (SAS, epochs, lease
generations, deadlines, persisted formats, URI parsing) now exists twice and
can drift silently. §5/M-10 catalogues the drift already present.

### 3.9 Clocks, randomness, and scheduling — inventory

Explicit (good): `Receiver` push/render `f64` clocks; `Encoder::try_new_at`/`adapt(now)`;
`Trust::approve/touched(now: u64)`; Hub injected `Clock` for touch/eviction
(`pairing.rs:66-70` **[V]**); `crates/state` everything; backoff *curves* take an
injected jitter sample (`delay_for`) **[S]**; tokio-time transport deadlines
(pausable in tests).

Ambient (findings): Hub rate limiter `Instant` (M-09), `UiState` QR expiry
`Instant::now()` + ambient `getrandom` minting, pairing nonces/ids sampled
mid-flow on both ends, backoff/jitter *sampling* (desktop `audio/backoff.rs:28-43`,
phone `engine.rs:2083` reconnect) with duplicated SystemTime fallbacks, voice
worker deadlines from fresh `Instant::now()` inside `process`
(`worker.rs:866` area — `at` is sampled but warmed/started/retry checks resample),
`last_demand_at` sampled at pop-time instead of the Demand's own timestamp
(`stream.rs:1047`), capture timestamps in `audio.rs:366` vs origin-elapsed
packet times. Full inventory in §5 (N-group) and §6.

---

## 4. Ranked summary (the 20 that matter, consolidated)

Eight agents produced ~99 raw findings; §5 is the de-duplicated register.
IDs: **M** must-fix, **S** should-fix, **N** nice-to-have. Verification:
[V] lead re-read the cited lines; [S] subagent read the full file.

| ID | Finding (one line) | Where |
|---|---|---|
| M-01 | DFN background replies never signal their waiter; wakeup depends on a shared eventfd race → suppression silently bypasses | `desktop/.../voice/worker.rs:709` [V] |
| M-02 | Pairing Confirm beats Cancel (biased select + committed flag set too late) | `phone/src/pairing.rs:377,401` [V] |
| M-03 | Receiver priming accepts distance-32 packet; slot collision silently drops it | `core/.../receiver.rs:542` [V] |
| M-04 | Stall/burst rules discard up to 320 ms of valid buffered audio | `receiver.rs:942,598` [V] |
| M-05 | `write_frame` not cancellation-safe; first-record deadline renews per retry | `core/.../transport.rs:438,469` [V] |
| M-06 | Route Apply opens backend before persisting; three-way divergence on failure | `desktop/src/stream.rs:882` [V] |
| M-07 | `forget_all` wipes a concurrently approved phone off the registry | `desktop/src/pairing.rs:202` [S] |
| M-08 | mDNS start failure is fatal to the QUIC listener (`?`) | `desktop/src/server.rs:217` [V] |
| M-09 | Approval expiry races the answer (3 unbiased selects); Hub rate limit on a second clock | `desktop/src/approval.rs:103` [V], `pairing.rs:101` [V] |
| M-10 | `crates/state` is an unwired shadow implementation, drifted on security rules, unsafe to cut over | `state/src/lib.rs:5` [V] + §5.10 |
| S-11 | Unbiased selects in phone session loop and desktop accept loop | `phone/src/engine.rs:879` [V], `server.rs:227` [S] |
| S-12 | Phone engine: playback started before ApplySettings judged; unmute/mute error mapping drops connection/state | `phone/src/engine.rs:1013,1280` [S] |
| S-13 | 16-computer registry likely exceeds its own 32 kB cap at real cert sizes | `phone/src/identity.rs:83` [V const] |
| S-14 | Kotlin bridge: unsynchronized registry RMW, generation-less pairing coroutines, STOP/START race | `SessionController.kt:402,433,704`, `SessionService.kt:168` [S] |
| S-15 | Checks that cannot fail: pin verifier, ignored routes tests, vacuous DSP tests | `transport.rs:310`, `routes.rs:537`, `suppression.rs:644` [S/V] |
| S-16 | Shadow test server; wall-clock-sleep tests; proptest that never compares the message | `secure_peers.rs:546,326`, `protocol.rs:799` [S] |
| S-17 | Unbounded DFN join at teardown under lease lock; WASAPI callback queue unbounded | `worker.rs:974`, `wasapi/mod.rs:330` [S] |
| N-18 | Receiver dead branches/duplicate fields; `last_seen_now` survives reset | `receiver.rs:125,757,899` [S/V] |
| N-19 | Ambient jitter/nonce/clock seams stop one function short (backoff, QR token, encoder adapt, demand timestamps) | §5.19 [S] |
| N-20 | Encode-side validation asymmetry; token rule ×2; URI `?`-form + unbounded parse; pub Session fields; `wake.rs` untested | §5.20 [V/S] |

---

## 5. Finding register (complete, with evidence)

Format per finding: **What / Trigger / Problem / Fix / If skipped**, plus the
Tear principle violated. Smallest-fix-first, per the audit's ponytail stance:
prefer deletion, reuse, one-line guards over new layers.

### 5.1 M-01 — DeepFilterNet worker never signals its reply [V] (T3/T7)

- **What:** In `warm_background`, the inference thread, caller, and stream all
  share **one** `Wake` (eventfd): `thread_wake = wake.clone()` and the caller's
  `WakeListener::try_new(wake)` are two `AsyncFd` registrations on the same fd
  (`worker.rs:666-687,877-883`). The caller signals once per job
  (`background.wake.signal()`, :903), then loops: pop reply → else
  `timeout(remaining, wake_listener.wait())` (:912-933).
- **Trigger:** DFN installed, suppression=DeepFilterNet saved, mic started.
  Worker finishes inference and does `output_tx.push(reply)` (:709-713) with
  **no signal after the push** (verified in source). Whether the waiter wakes
  depends on whether the job's signal is still unread in the eventfd (both
  listeners `drain()` the same fd; `wake.rs:47-66` even returns `true` on
  EAGAIN) or was already consumed by the worker's own `listener.wait()` (:717).
- **Problem:** On the losing interleavings the waiter sits until the 20 ms
  deadline, `process_background` errors, the pipeline sets `disabled` and
  bypasses with 2–32 s backoff — **the only background denoiser silently never
  runs**, and which behaviour you get is a scheduling coin flip (exactly the
  unreplayable failure Tear T6/T7 warn about). Existing DFN tests call
  `Pipeline` directly and early-return when the model is absent (S-15), never
  exercising `Worker::process_background`.
- **Fix:** Clone a `Wake` for the reply path and `signal()` after each
  successful `output_tx.push`; defensively pop once more before converting a
  timeout to `Err`. Add a Worker-level test (fake fast model or seam) asserting
  `disabled == false` after a processed frame — and plant the bug (delete the
  signal) to watch it fail.
- **If skipped:** shipped noise suppression is decorative on a schedule-dependent
  basis; support cannot reproduce it deterministically.

### 5.2 M-02 — Pairing confirm-vs-cancel race; committed set too late [V] (T3/T7)

- **What:** `crates/phone/src/pairing.rs:375-401`: after `PairResult::Accepted`,
  a `tokio::select!` with `biased;` polls `confirm.notified()` before
  `cancel.notified()`. Both are `Notify`s, which store permits — arrival order
  is discarded. After the select, the code writes `PairConfirm{accepted:true}`
  and only then `state.committed.store(true)` (:401).
- **Trigger:** (a) Tap Confirm, then Cancel before the worker is rescheduled:
  both permits stored, biased select picks Confirm, desktop persists trust
  despite the later Cancel. (b) Tap Cancel after the accept-write resolves but
  before `committed.store`: cancel sees `false`, returns `Cancelled`;
  desktop trusts, phone pins nothing.
- **Problem:** The user's *last* intent does not win; phone and desktop end in
  divergent trust states with no error on either side. The in-code comment
  (:372-374) assumes the desktop "has NOT persisted trust yet" at select time —
  true, but it misses that the cancel can be *recorded* and still lose.
- **Fix:** Give cancel priority: swap biased arms *and* record a
  `cancelled: AtomicBool` in `Shared::cancel()` re-checked after the select;
  set `committed=true` **before** the write (sending is the irreversible point).
  Longer term this wants a `Committing` phase (T4) instead of an orthogonal bool.
- **If skipped:** a user who changes their mind fast can pair a computer they
  just refused.

### 5.3 M-03 — Receiver priming off-by-one at exactly SLOTS distance [V] (T4/T5)

- **What:** `receiver.rs:541-545`: in `Base::Priming`, `delta < -(SLOTS as i32)`
  drops "ancient" packets. `delta == -32` therefore passes, `earliest_seq`
  moves back to the ancient packet, but `seq % 32` collides with the occupying
  slot and `insert()` (:194-202, first-writer-wins on `len==0`) silently drops
  the new packet's data — while `insert_accepted` still refreshes
  arrival/latest bookkeeping for a packet never stored.
- **Trigger:** `push(seq32, t=0)` (anchors priming), then `push(seq0, t≈5ms)`
  still inside the priming window.
- **Problem:** Playout conceals seq0–31 (320 ms of PLC drone) before playing
  the displaced seq32. Every other window check uses `< SLOTS`
  (Streaming :598, tail :423 `behind < SLOTS`) — priming is the inconsistent one.
  The forward-only proptest (:1735) reorders ≤5 frames, so nothing reaches distance 32.
- **Fix:** `delta <= -(SLOTS as i32)`. Add the distance-32 priming test.
- **If skipped:** any reordering burst that mixes a just-started stream with a
  straggler from 320 ms ago starts with a third of a second of fake silence-tone.

### 5.4 M-04 — Stall and burst rules discard valid buffered audio [V] (T4)

- **What:** Two rules: (a) `stalled_now` (:940-947) fires on
  `now - last_arrival > STALL (250 ms)` in Streaming/Fading, ignoring whether
  playout has actually run dry (occupancy can be `SLOTS*FRAME = 320 ms`);
  (b) in Streaming, `distance >= SLOTS` (:598-601) calls `reset_stream(true)`
  **before** the timestamp-continuity check (:602-605).
- **Trigger:** 32 contiguous packets arrive in a burst at `t=0` (sender kept
  encoding through a network stall), renderer consumes at 2.5 ms chunks.
  At `now=0.255` ~8 valid frames remain queued, but (a) transitions to
  `Stalled`+silence and the tail is cleared on resume (:522-525): ~70 ms hole
  plus a downstream generation flush. With ≥33 contiguous packets and a paused
  renderer, (b) discards seq0–31 and resets the decoder/ASRC despite perfectly
  continuous timestamps.
- **Problem:** The code cannot distinguish "sender restarted with a jump" from
  "sender merely ahead of a stalled renderer." Its own comment (:937-939)
  assumes a finished fade implies dry playout — false exactly in the burst case.
- **Fix:** Gate (a) on `queued_frames() == 0` (helper exists, :287). For (b),
  check continuity first: continuous + far-ahead → drop newest (counted);
  reserve reset for true discontinuities.
- **If skipped:** every >250 ms network hiccup produces an avoidable hole+click
  on resume — the most audible bug class in the product.

### 5.5 M-05 — Control stream write/deadline contract is asymmetric [V] (T3/T4)

- **What:** Read side (`transport.rs:498-570`) preserves partial input across
  `select!` cancellation and poisons on timeout/error. Write side
  (`write_frame` :425-450) poisons only when the future *completes* with
  Err/elapsed; a dropped future (outer `select!`/timeout winning) has no
  drop-guard. Separately, `read_frame` recomputes
  `first_byte = now + 5 s` on every call while in `ReadPhase::FirstRecord`
  (:469); `started` stays `None` until a byte arrives (:551).
- **Trigger:** Caller wraps `control.write()` in a select-retry loop (the read
  side's documented pattern); peer stalls mid-64 KiB frame; future dropped;
  next write appends a fresh length prefix mid-payload. Or: silent peer + a
  caller recreating `read()` per iteration — the 5 s deadline renews forever;
  QUIC keep-alive (3 s) and idle timeout (10 s, :125-130) never fire.
- **Problem:** Sender believes the stream is healthy; peer poisons on garbage
  framing and disconnects. Current callers mitigate the read side with outer
  deadlines (desktop serve timeout, phone `rpc_within`) but the `Control`
  invariant as documented (:379-381) is false under its intended usage.
- **Fix:** Guard future that poisons on Drop unless completed (mirror the read
  poison); store the first-record deadline in `ReadPhase` on first entry.
  Add paused-time tests: cancel a blocked max-size write mid-frame → next
  write must fail locally; cancel/retry silent reads past 5 s of fake time →
  timeout poison. Also one-line: reject empty payloads in `write_frame`
  (read side treats size 0 as fatal, :503) — currently `Ok(())` manufactures
  a frame the peer must treat as corruption (latent; `Record::encode` never
  emits empty).
- **If skipped:** framing desyncs that present as random disconnects under
  exactly the load conditions (stalled peer) where debugging is hardest.

### 5.6 M-06 — Route Apply: backend switches before settings persist [V] (T1/T6)

- **What:** `stream.rs:877-890` (Apply arm): builds `saved` settings, calls
  `open_capture(ports, route)` — every backend *replaces* its live capture at
  open time (PipeWire replace, Pulse replace+close-old, WASAPI assignment) —
  then awaits `settings::save` inside the task. The voice path does the
  opposite, correct order: prepare → persist → commit (:426-475).
- **Trigger:** Phone sends `ApplySettings` to route B while stopped; save fails
  (disk full), or the open exceeds its 3 s timeout (phone disconnects, task
  still completes the switch), or the phone disconnects during save (disk=B,
  `Ports.route=A` until restart).
- **Problem:** Backend, `Ports`, and disk can name three different routes;
  `Status` reports the old route while audio actually flows on the new one.
  There is **no test** of the ApplySettings handler (only the handler at :644),
  and the fake audio thread is stateless, so ordering cannot fail a test.
  Adjacent rot: the post-install branch at :553-557 is unreachable dead code
  contradicting the comment at :540-544.
- **Fix:** Persist before opening (snapshot previous `Settings`, re-save it on
  open-`None`), or make backends two-phase (open-without-replace → commit-swap).
  Delete the dead branch. Test with a *stateful* fake backend + failing save:
  assert Ports/backend/disk all stay at A.
- **If skipped:** "wrong output device after a settings change" reports that
  heal on restart and cannot be reproduced from the reply alone.

### 5.7 M-07 — `forget_all` races a concurrent approval [S] (T7)

- **What:** `desktop/src/pairing.rs:195-227`: `forget_all` snapshots
  `phones`/`revoked` *outside* the persist semaphore, then the serialized
  closure **ignores current trust** and returns `Trust::default()`. Sibling
  closures (`approve` :170-173, `touch` :185, `forget` :221) recompute from
  current trust inside the lock — `forget_all` is the inconsistent one.
- **Trigger:** `omamic devices forget-all` runs while a phone completes
  pairing: approval commits first (registry A,B,C; C told Accepted at
  `server.rs:606-614`), then the queued closure wipes everything. C is not in
  the returned names, not in `revoked`, and its connection is not closed; it
  learns only at next connect.
- **Problem:** Outcome depends on semaphore queue order relative to an
  unserialized snapshot — a textbook check-then-act race across an await.
- **Fix:** Capture only the snapshot cert list; inside the closure, retain
  current phones whose cert is *not* in the snapshot. Clone the list for the
  closure, keep the original for revoke.
- **If skipped:** a user wiping devices can silently un-pair a phone that was
  just approved in front of them.

### 5.8 M-08 — mDNS failure is fatal to a working listener [V] (T5 inverted)

- **What:** `server.rs:216-217`: the QUIC endpoint is already bound (~:189-197)
  and `refresh_pairing_uri` has already published the direct-IP QR (:213) when
  `Publisher::start(...).await?` propagates an mDNS error out of `listen`.
- **Trigger:** UDP 5353 blocked, no multicast route, `ServiceDaemon` error
  (`discovery.rs:25-29`).
- **Problem:** `listen` ends → failure callback → whole backend serve recreates
  under backoff forever: **no listener serves phones, although phones could
  pair by QR/IP the entire time.** The resume path (:266-275) already treats
  later discovery failure as a warning with `discovery: None` — proving the
  optional state exists and only the initial `?` is wrong.
- **Fix:** Match on `Publisher::start`; on `Err`, warn-log "mDNS unavailable"
  and continue with `None` (the existing resume retry then applies).
- **If skipped:** one firewall rule turns a working LAN app into a dead daemon
  with a misleading error.

### 5.9 M-09 — Approval boundary coin flips; Hub's second clock [V] (T3/T6)

Two related findings, one theme: *policy decisions taken from the wrong clock,
with no deterministic tie-break.*

**(a) Unbiased expiry races** — `approval.rs:103` (terminal), `:171` (Linux
notification), `:418` (Windows toast): all race
`answer` vs `sleep(APPROVAL_WINDOW)` vs `abandoned` in plain `tokio::select!`.
At the 60 s boundary both branches are ready; tokio picks randomly. Same
inputs → Allowed-with-persisted-certificate or Unanswered, unreplayably.
This grants trust, so it is a correctness/security outcome, not test noise.
Windows adds a third clock: toast expiry uses `SystemTime` wall clock while
the sleep and the blocking loop's `Instant` deadline use monotonic clocks
(`approval.rs:291,502-514`; a 5 min NTP step desyncs the visible toast from
the decision, and the abandoned-toast case holds the single pairing permit
for the full remaining window because `recv_timeout` is always given the
whole remainder instead of a ≤100 ms slice — the polling loop can never poll).
**Fix:** `biased;` with timeout+abandonment before the answer branch in all
three (fail closed at the boundary); sample one deadline in `ask` and thread
it through `ask_blocking`; cap slices at 100 ms.

**(b) Rate limiter on an ambient clock** — `pairing.rs:54,101-102`:
`begin_pairing` stores `(Instant, count)` and resets on `elapsed() >= 30 s`,
while the same `Hub` carries an injected `Clock` used by `approve`/`touch`
(:66-70,167,208). Advancing the fake clock 31 s in a test does not reset the
window; an NTP jump doesn't either (monotonic). Zero tests call
`begin_pairing`, so the 5-per-30 s policy — the only anti-spam control on
unauthenticated `PairRequest`s besides the single approval permit — cannot
fail a test and cannot be replayed.
**Fix:** Store the window in injected-clock seconds; jump-clock test (5 pass,
6th errs, +31 s passes).

### 5.10 M-10 — `crates/state`: shadow implementation drift (the big one)

**Verdict up front:** as Tear structures go, `crates/state`'s *internal*
design is the best in the repo (explicit inputs, phase enums, `BTreeMap`,
compile-time ambient bans). The defect is architectural: it is a **second
implementation of protocol/session/trust/pairing/persistence rules that no
production code links**, maintained by hand in parallel with core/desktop/
phone/Kotlin. Tear T1 forbids exactly this, because drift is silent until
cutover — and the drift is already here. Each item below is
`state/`-side vs reality:

**(a) The shadow itself [V].** `lib.rs:5-6` admits legacy crates run v2
"until the cutover layers replace them"; no cutover layer exists. Evidence:
workspace `default-members` includes state (root `Cargo.toml:3`); zero
production `Cargo.toml` depends on `omamic-state`; `model_sim.rs:1-20` wires
state-core↔state-core through *invented* queues (nonce generation, persist
results, hardware ownership are harness inventions), so it cannot catch
drift from real QUIC/TLS, `Hub`, `stream.rs`, `engine.rs`, or on-disk formats.
Change SAS rounds in `crates/core/src/session.rs:29` only → all 33 model_sim
tests stay green; production breaks at cutover.
*Fix (choose one):* wire it in — `omamic-core` depends on `omamic-state`,
core duplicates (SAS/trust/fingerprint/constants) deleted and re-exported;
or delete `crates/state`. Until decided, remove it from `default-members`
so CI stops blessing it as production, and freeze rule changes to one copy.

**(b) Phone pairing cannot express the real trust rule [V]** (T1/T3/T4).
`UserPair{endpoint,id,name,token,phone_nonce,from_camera_qr: bool}`
(`phone.rs:288-294`) has **no expected-fingerprint field**; `pairing_connected`
pins whatever cert arrives (`verified_cert`, :1607) and sends `PairRequest`
immediately. Real phone checks `actual != expected` *before* `PairRequest`
(`phone/src/pairing.rs:147,330` **[V]**). The bool collapses three distinct
real rules: camera-QR trust requires `fromCamera && token!=null && fp.len==64`
(`SessionController.kt:73-74` **[V]**, token forwarded only then :362 **[S]**),
plus a user trusted-mode preference (which in shipped Kotlin is itself dead —
S-14). State consequences: MITM cert at the QR endpoint gets pinned after the
user scans a *different* fingerprint; deep-link with token but
`from_camera_qr=false` still forwards the token → desktop auto-approves with
nobody comparing codes; `from_camera_qr=true, token=None` auto-confirms.
*Fix:* `UserPair{expected: Fingerprint, trust: PairTrust}` with
`PairTrust::{RequireUserConfirm, CameraQr{token}, UserTrustedMode}`; check
`verified_cert.fingerprint() == expected` before `PairRequest`; forward the
token only in the `CameraQr` variant.

**(c) Epoch wrap deadlock inside state itself [V]** (T8). State phone wraps
`mic_epoch` MAX→1 (`phone.rs:1316-1319`, playback :1334); state desktop
`validate_start` is plain `epoch <= previous` → `Invalid` forever
(`session.rs:37-44`; its comment :34-36 even documents "epoch space is
exhausted"). Phone clears `mic_sent_epoch`, retries 2,3,… all Invalid: mic can
never start again in that session. Reality is the *opposite pairing* on each
side: real phone is checked-add → "epoch exhausted" error
(`phone/src/engine.rs:1290-1294` **[S]**), real desktop accepts wrap via
`wrapping_sub as i32` (`core/session.rs:135-142` **[V]**). State combined the
two halves that deadlock each other.
*Fix:* one rule in one place — checked-increment + surface failure at MAX
(real phone), or wrapping validation (real desktop). Boundary test at `Epoch::MAX`.

**(d) Persisted formats are incompatible — migration does not exist [V/S]** (T8).
- `PersistedSettings` requires non-null `route` + `saved_trusted`
  (`types.rs:510-515` **[V]**); real `settings.json` has `route: Option`
  (null = mirror/default) and `trusted` defaulting false
  (`desktop/settings.rs:81ff`) — real files are *rejected wholesale*.
- `PersistedSettings::default().saved_trusted = true` (`types.rs:525` **[V]**)
  vs real default `trusted=false`: a fresh v3 desktop pairs without asking.
- State `Suppression` excludes `DpdfNet` (`types.rs:547` **[V]**) that real v2
  stores may contain; the promised cutover fallback ("maps to runtime
  fallback", comment :540ff) is not implemented in any loader.
- Real trust load tolerates ≤64-char truncation, control-char names, >16
  entries (`desktop/identity.rs:161ff`, core `Trust` derives unbounded `Vec`);
  state `TrustStore::from_persisted` (`trust.rs:55`) rejects the whole store.
- Phone registry: real "remember any endpoint" (`phone/identity.rs:155`)
  including port 0 / 0.0.0.0 / broadcast vs state `reachable_endpoint`
  rejection (`registry.rs:16`).
*Fix:* write the v2→v3 migration in state (route None→`Mirror{name:None}`,
missing trusted→`saved_trusted=false`, DpdfNet→None, truncate/sanitize names,
drop-unreachable policy explicit), fix the default to `false`, golden-test
against real fixtures from `settings.rs`/`identity.rs`. **Do not cut over
persisted state before this exists** — the failure mode is "whole registry
rejected at boot."

**(e) DesktopCore ignores hardware reality** (T1/T8) [S]:
- Start Mic/Playback never consult availability: `mic_available` is set
  (`desktop.rs:1165` CaptureFaulted) and echoed in snapshots (:767) but
  `start_stream` (:1762) checks only Busy/validate, then replies Running.
  Real desktop replies `RouteConflict` and spawns nothing
  (`stream.rs:671-673` **[V]**). Playback has no capture-ready state at all;
  real defers to reopen and may `RouteConflict` (`stream.rs:705-714`).
- `apply_voice` (:2135) never reads `suppression_algorithms` (stored :47,377,
  echoed :775 — verified by grep **[V]**): advertises `[None]`, accepts
  DeepFilterNet, commits. Real: `Unsupported` immediately (`stream.rs:821`).
- `apply_route` commits on *persist* success with no open step — there is
  no `OpenRoute` effect, so "device gone" is unrepresentable (mirror of M-06).
- Check-order/codes diverge: state voice Busy>Revision vs real
  Revision>Busy>Unsupported (`stream.rs:815-823`); persist-failure Busy vs
  real Invalid. Phone recovery keys off these codes.
- Stop-during-start: state supersedes the pending start (Busy to the *Start*,
  epoch reusable, :1863); real refuses the *Stop* with Busy and completes the
  start (`stream.rs:776-778`).
- Lease generation not bumped on release/disconnect/revoke (:1065,1134):
  stale `expected_generation=5` after release-at-5 **grants** in state; real
  `hand_to` increments on every change (`pairing.rs:33-36,352-359`) and the
  same acquire returns free/no-grant. Deferred 5 s handover that Busy-fails
  the waiter on lost ack (:950, `HANDOVER_TIMEOUT_MS` :34) vs real immediate
  grant; same-cert reconnect reported `OwnedByOther{self}` (:735) vs real
  stale-self → free (`pairing.rs:289-305`).
- QR token consumed only on persist-success (:1715) vs real spends it at
  commit *decision*, before `hub.approve` (`server.rs:602,702-711`): disk-full
  leaves the token reusable for 5 minutes in state.
*Fix for (e):* mirror the real stream.rs/pairing.rs orderings line-for-line
where v3 intends continuity; where v3 intends a change (deferred handover,
cancel-start), spec it as a v3 delta with a wire-level golden test against
the real daemon — do not let it emerge from a parallel rewrite.

**(f) PhoneCore timing/reconnect inventions** [S] (T3/T8): reconnect fixed
1 s forever, attempt counted but unused (`phone.rs:22-25,924,1401,1542`) vs
real exponential 500 ms→15 s cap + <250 ms jitter gated on recovery
(`engine.rs:186-189`); `FAILED` close reconnects vs real non-retryable
Manual; RPC deadline 15 s vs real 5 s (`engine.rs:938-944`), nonce wait 60 s
vs real 10 s (`pairing.rs:346`), desktop reveal deadline starts at
`PairRequest` instead of at `PairNonce` send (:1379 vs `server.rs:746`);
reconnect keeps stale revision/routes → permanent `RevisionConflict` after a
desktop restart that rewound revision (:1427,1479,1689-1697 vs real fresh
`Connected{revision:0}` per connect).
*Fix:* one shared deadline table (asserted against core constants), real
backoff curve, `reset_desktop_scoped()` on connect, model_sim scenario
"disconnect → desktop revision rewinds → reconnect → ApplyRoute succeeds."

**(g) Duplicated verbatim crypto/constants with no shared vector** [V/S] (T8):
SAS commitment/code/fingerprint/hex are byte-identical copies
(`state/sas.rs:9-56` vs `core/session.rs:10-37`), plus a third
`constant_time_eq` in `desktop/ui_state.rs:18-20`. Wire constants copied
(`state/wire.rs:11-18` vs `core/protocol.rs:7-15`); the
`constants_match_the_v3_contract` test (`wire.rs:537`) asserts literals
against themselves — green under any core change. Unknown-field policy
inverted v2-skip vs v3-deny (`wire.rs:180-380` vs `protocol.rs` skip) with no
mixed-version (`NO_COMMON_PROTOCOL`) expressible in state. State URI parser
is *stricter* than the production parser Android treats as single source
(alias/order/uppercase/whitespace/`?`-form all rejected, `state/pairing_uri.rs:134ff`
vs `core/pairing_uri.rs:71-150` **[V]**; percent-encode/validate copied at
:195ff vs core :152ff) — cutover silently narrows accepted QRs.
*Fix:* single source per rule (state owns SAS/constants/URI; core re-exports),
one golden vector asserted in the owning crate, cross-crate frame/SAS golden
tests, and a planted-bug pass flipping each duplicated constant in core only.

**(h) State machines inside state reintroduce loose booleans** [S] (T4):
`qr_bound` duplicates `QrSession.bound_to` and desyncs on `QrTokenCleared`
(`desktop.rs:166,214,519`); `human_approved: bool` duplicates approval source
(:200); `worker_ready && settings_persisted_ok: Option` two-field commit
(:120,395); `DesktopCore.revision` duplicates `StreamSession.revision` synced
by hand at ~4 sites (:384). Phone: `AudioIntent::Active{mic_wanted, muted,
playback_wanted}` admits Active-with-neither-direction (lease acquired, audio
blocked forever) (`phone.rs:94-108,177`); `reconnect_attempt` duplicates
`ConnLifecycle::Reconnecting{attempt}` (:456 vs :81-84); `audio_fault` Option
duplicates the error enum (:457) and is cleared on a different path than the
enum. The crate that exists to fix v2's bool-soup copied its shapes.
*Fix:* derive, don't duplicate (delete `qr_bound`, `reconnect_attempt`,
`audio_fault`, `DesktopCore.revision`); `PairTrust`/direction enums per M-10(b).

**(i) Invented admission limits** [S]: per-source 3/60 s + 256 buckets +
64-connection cap (`desktop.rs:26-34,459,1307ff`) vs real single-permit +
global 5/30 s + 16 connections (`pairing.rs:96-124`). Either spec as a v3
security change with tests, or mirror real admission.

### 5.11 S-11 — Unbiased selects in the session loops [V/S] (T3/T7)

- `phone/src/engine.rs:879` `Connected::event`: one `tokio::select!` races
  media, the 3 s capture-discontinuity deadline, and control reads with **no
  `biased;`** (verified) — when a datagram and the deadline are ready in the
  same poll, tokio chooses randomly: same audio timeline either survives or
  tears down with `AudioDiscontinuity`; a `RouteConflict` push racing a
  playback datagram may play into a stopped direction. Neighbouring selects
  in the same file and the desktop loop are deliberately biased.
- `desktop/src/server.rs:227` accept loop: shutdown/storage-failure vs
  accept vs worker-join raced unbiased — a connection arriving at shutdown
  may be spawned into full serve during teardown.
- **Fix:** `biased;` — phone: media, control, deadline last (deadline wins
  only when nothing is ready, and media refreshes `last_capture_at` first);
  server: stop/storage-failure first. **If skipped:** boundary behaviour is
  schedule-defined and cannot be replayed from a recording.

### 5.12 S-12 — Phone engine judges replies after side effects [S] (T1)

- `engine.rs:1013` route change: the `ApplySettings` RPC response is bound,
  then local playback is started, receiver installed, `playback=true` set —
  *then* an `Error RevisionConflict` is mapped to a notice. Status reports
  running-on-old-route + refused simultaneously.
- `engine.rs:1280` unmute/mute: desktop `Error{RouteConflict|Busy}` to Start
  is collapsed to `UnexpectedReply`, so the Supervisor tears the whole QUIC
  connection to Manual recovery instead of recording a per-direction refusal
  (`ComputerRefused`, the pattern `run_streams` already uses); mute ignores
  the Stop reply while clearing local encoder state, leaving the desktop
  running a mic the phone believes is muted.
- **Fix:** match the RPC reply immediately after the call, before touching
  listen/settings/start; mirror the mute reply handling. **If skipped:**
  refusals that should be a toast become reconnect storms / false-mute.

### 5.13 S-13 — Registry cap vs real certificate sizes [V const/S arithmetic] (T5)

`MAX_STORED = 32000` bytes of JSON (`phone/identity.rs:8,83` **[V]**), Kotlin
twin 32768 (`IdentityStore.kt:138` **[V]**). A real ~450-byte DER cert encodes
as a JSON number array ≈1700 chars; the selected desktop's cert is stored
twice (list + selected). 16 computers ⇒ ≈29–30 kB before endpoints/names —
the cap bites at the 15th/16th pairing, *after* `PairConfirm`, and Kotlin's
Accepted handler ignores `onError`, leaving UI stuck. The bound test uses
**1-byte certificates**, so it proves nothing about the real encoding.
**Fix:** raise both caps together (e.g. 256 KiB, still bounded) or hex/base64
the certs in a registry v2; bound-test with 450-byte certs; handle the error
path in Kotlin. **If skipped:** the advertised 16-computer registry fails at
exactly full.

### 5.14 S-14 — Kotlin bridge concurrency [S] (T3/T7)

- `SessionController.kt:402` concurrent `pair()` launches (double-tap): two
  coroutines write `pairing` from IO threads, read on Main, with no job
  tracking and no `pairing === session` check in loop handlers; `cancelPair`
  never stops the unstopped loop. The loser can pin, reconnect, clobber UI.
- `SessionController.kt:433` `storedIdentity` snapshot→compute→write races
  across Main/IO at four sites (pairing-accept, select, forget,
  `rememberEndpoint`): a stale snapshot overwrites a fresher pin in memory
  *and* file. `IdentityStore`'s monitor covers single ops; its atomic helpers
  are unused.
- `SessionController.kt:704` `refreshReadings` captures engine A, switches to
  B (version resets), then applies A's late status (version 42) over B.
  `statusLoop` lacks the same guard on its Ok path. The version guard only
  works within one engine.
- `SessionService.kt:168` STOP→START within ~2 s: the fallback force-stop's
  generation is checked only *after* it returns, and async stop RPCs aren't
  generation-checked at all — a stale stop can kill the new session while UI
  shows streaming.
- `SessionController.kt:367` dead trust state: `trustedMode` preference is
  written in three places, read nowhere; `pair()` hardcodes
  `trusted=false, token=null`. A placebo security setting.
- **Fix:** one controller-owned lock/generation, `pairingJob` cancelled on
  re-pair/cancel, engine-identity check after every await, registry updates
  routed through monitor-held helpers; wire or delete `trustedMode`.
  **If skipped:** pairing/registry corruption that depends on thread timing
  in the one component with no tests at all.

### 5.15 S-15 — Checks that cannot fail [S/V] (T5)

Tear's planted-bug rule, four instances:

1. `transport.rs:310-321` `PinnedDesktopVerifier` — the *only* enforcement of
   cert pinning — has no negative test. Delete `cert != pinned` and the suite
   stays green (every test passes the matching cert). The sibling verifiers
   have wrong-SAN/oversized negatives; this one doesn't. **[V: no other
   reference to `PinnedDesktopVerifier` in tests]**
2. `crates/desktop/tests/routes.rs` — all 10 end-to-end tests driving the real
   `CARGO_BIN_EXE_omamic` are `#[ignore]`d (:537,613,646,718,813,911,978,1040,1082,1105
   **[V]**), and `tool_available()` (:138) early-returns *pass* when
   pipewire/pulseaudio is missing. Nothing in-repo gates them
   (`CI=1`/`OMAMIC_REQUIRE_AUDIO_TESTS` only unwraps). Default `cargo test`
   cannot fail on the real daemon.
3. `suppression.rs:644-648,689-693,757-761` (+ `audit.rs:181-205`): DFN/DpdfNet
   tests do `Processor::try_new(...).ok() else return` — corrupt tar, broken
   `DfParams`, renamed model path all pass having processed zero frames;
   production meanwhile warns and downgrades to `None` (`stream.rs:675-678`).
   The RNNoise test unwraps; these don't. (Compounds M-01.)
4. `transport.rs:702` clamp test asserts expired+wrong-SAN is rejected —
   passes identically if the clock-clamp retry (:257-260) is deleted, so the
   provisional path's clock-skew tolerance is unpinned (phone side has the
   positive `phone_clock_drift` integration test; desktop side doesn't).

**Fixes:** negative pin test (mismatched cert + non-empty chain → Err);
positive clamp tests (expired/future cert + correct SAN → Ok) that fail when
the retry is removed; a required `--ignored` gate with audio binaries;
model tests skip only when the model *file is absent*
(`model_file()` presence at `suppression.rs:32-46`), unwrap otherwise.

### 5.16 S-16 — Test doubles that re-implement the system [S] (T1/T2/T6)

- `crates/core/tests/secure_peers.rs:546` `serve()` + `:396` `listen()` fixture
  re-implements `serve_connection`/`Streaming::serve` (Unauthorized/Busy/trust/
  Status/Start/Stop). `secure_duplex_pairing_pinning_and_busy` still passes if
  the *shipped* server's epoch/trust logic breaks. The real-path harness
  already exists in `server.rs`/`stream.rs` tests — use it.
  (Counterweight: secure_peers otherwise drives *real* QUIC/rustls/Opus —
  genuinely good, see §6.)
- `secure_peers.rs:326,341,357` rate-window/read-timeout tests pace themselves
  with real `sleep(500ms)`/`sleep(800ms)` against a 1 s window anchored at
  first-byte read, while siblings at :217/:251/:280/:302 correctly use
  `start_paused`. Reader stall >500 ms flips the verdict on loaded CI.
- `protocol.rs:799` `protocol_messages_proptest` generates 5 of ~15 `Message`
  kinds and asserts only `request_id`+`version`, never `decoded.message`.
  Swap Mic/Playback or reorder `eq_db` in decode: still green.
- Fix: spawn real `serve_connection` over fake Ports; pause both tests and
  sync on a reader ack instead of sleeping; assert full message equality and
  generate all variants.
- Also: **no planted-bug evidence anywhere** — grep for
  `plant-bug|plant_bug|mutation` across `crates/` returns 0 hits. For the
  pin verifier, poison/rate rules, receiver forward-only rule, and model_sim
  oracle, keep a one-line recipe in the test comment ("flip X, expect Y red").

### 5.17 S-17 — Teardown liveness and one unbounded queue [S] (T3)

- `worker.rs:968-974` `Drop` joins the DFN thread unbounded; the thread only
  checks `stop` between jobs (:714), never during `answer()`. `stream.rs:201-202`
  *awaits* `spawn_blocking(drop)` during run teardown while `server.rs:482-496`
  holds the Ports lock + audio lease until run returns. A wedged Tract
  inference (already bypassed at 20 ms by design) becomes an unbounded
  shutdown/lease stall.
  **Fix:** use the existing retire-and-detach pattern at :107 for teardown too;
  signal stop before draining queued jobs.
- `wasapi/mod.rs:330` `DeviceWork` is an unbounded `std::mpsc` fed directly by
  OS callbacks (property-change :380-391, default-device). A thrashing driver
  grows it without bound and buries the semaphore-guarded `Route` command
  (:333-337) behind the backlog past its 3 s reply timeout. PipeWire/Pulse
  paths are fed only by the network path — WASAPI alone has an external
  unbounded producer. **Fix:** bounded `sync_channel(8)` + `try_send` in
  callbacks, or a coalescing dirty-flag separate from the command queue.

### 5.18 N-18 — Receiver dead code and duplicated clock facts [S/V]

- `receiver.rs:757-790`: a second Fading-present decode branch that can never
  run — :714-719 converts Fading→Streaming first, so :722 always wins.
  Deleting the copy changes nothing (no test can fail), and if the conversion
  were removed, the copy would silently skip the window/delay EMA (:743-748).
  **Lean: delete both the branch and write-only `Fading.plc_frames` (:103,867,874,968).**
- `last_arrival` and `last_seen_arrival` (:125,162-163,404-405) are the same
  value written twice; read for different checks (:459 clamp vs :942/:961
  stall). One future edit to either splits stall detection from the clamp.
  Delete `last_arrival`.
- `last_seen_now` (:899) is not reset by `reset_stream`/`clear()` (:374-392):
  `render(100.0)`, clear, push with fresh epoch at 0.0, `render(0.05)` clamps
  to 100.0 → instant Priming pass then forced Stalled, repeating until the new
  epoch catches up — permanent silence after an explicit "full reset." The
  existing clear test asserts only `buffer_ms`.
  **Fix:** `self.last_seen_now = f64::NEG_INFINITY` in `reset_stream`; add the
  render-after-clear test above.
- `codec.rs:173-175` `size > MAX_TAIL` else-branch is unreachable (harmless).

### 5.19 N-19 — Ambient seams that stop one function short [S] (T3)

The pure cores are injectable; the *sampling* around them is not, so retry
timing, QR expiry, bitrate adaptation, and stall gates cannot be replayed:

| Site | Ambient input | Fix |
|---|---|---|
| `desktop/audio/backoff.rs:20-43` `next()` | `getrandom` fill; on failure, SystemTime-mixed fallback behind a static warn-once; tests can only assert ranges for `next()` (the pure `delay_for` is proptested) | `next_with(jitter_sample)`; `next()` delegates |
| `phone/engine.rs:2083` reconnect jitter | same pattern, duplicated with a *different* fallback mix/width | one shared core helper, sample passed in |
| `desktop/ui_state.rs:187` QR token | expiry `Instant::now()`, mint `getrandom`; test backdates `expires_at` field | injected clock + token seam in constructor (Hub `with_clock` pattern already exists) |
| `desktop/server.rs:749`, `phone/pairing.rs` | pairing nonces/ids from `getrandom` mid-flow; SAS failures unreplayable, transcripts unshrinkable | thread nonce/id sources from entry points |
| `desktop/stream.rs:1154`, phone callers | `Encoder::adapt` gets fresh `Instant::now()` after encode+send, though frame/demand timestamps are in scope | pass the in-scope timestamp |
| `desktop/stream.rs:1047` | `last_demand_at` resampled at pop-time; the 150 ms idle-drop gate flips on loop latency though `Demand` carries its timestamp | store the demand's timestamp |
| `phone/audio.rs:366`, `engine.rs:731` | capture blocks stamped `Instant::now()` in RT callback while packets use origin-elapsed; 40 ms gates + 3 s deadline follow poll timing | stamp from bridge origin elapsed (one clock) |
| `desktop/.../voice/worker.rs:866ff` | 20/60 ms deadlines from fresh `Instant::now()` inside `process` though caller has demand time; tests poke `retry_at` + sleep-poll | thread demand timestamp into `process` |
| `desktop/server.rs:227` area test `routes.rs:668` | accept-admission window on ambient std `Instant`; test sleeps exactly 1 s to dodge it (its own comment admits) | drive from tokio time; advance explicitly |
| `SessionController.kt:127` | scope hardcodes `Main.immediate`; `withTimeoutOrNull(1500)` race in force-stop; tests poll wall clock 15 s | inject scope/dispatcher; `StandardTestDispatcher` in tests |

### 5.20 N-20 — Boundary rules defined loosely or twice [V/S] (T8/T4)

- **Encode validates less than decode** (`protocol.rs:426-435`): `Record::encode`
  size-checks only. Pub fields (`Record` :153, `Endpoint` :253,
  `VoiceSettings` :323) let local code build `CustomDb(200)`, `eq_db:[13,0,0]`,
  empty endpoint names, version 99 — encode returns Ok, the *peer* rejects and
  the transport poisons the stream. **Fix:** `Self::decode(&json)?` inside
  `encode()` (one call site covers every bound), or private fields + constructors.
- **Pairing token, two definitions** (`protocol.rs:196-198` vs
  `pairing_uri.rs:61-65`): wire accepts any 1..64-char token (any case);
  URI requires exactly 32 lowercase hex. An uppercase/short token decodes,
  never matches the issued token byte-for-byte, and QR auto-approval silently
  degrades to the prompt. **Fix:** one `bounds::pairing_token` (exactly 32 hex)
  used by both, case-normalized at the parse boundary.
- **URI parser leniency** (`core/pairing_uri.rs:71-96,136,167-188`) **[V]**:
  accepts a `?`-query form (`split_once('?')` :75-76) — on the https prefix
  that puts `t=` in the request line/logs of a web server, defeating the
  fragment confidentiality `format()` relies on; silently ignores unknown
  params, empty pairs, trailing slashes; and has **no input-length bound**:
  field lengths are checked only after lowercase-copying and percent-decoding
  whole values (a 10 MB pasted name allocates 10 MB before `validate`
  rejects it). Legit URIs are <400 chars. **Fix:** delete the `?` fallback for
  the https base (allow only for `omamic://pair` if needed); reject
  `raw.len() > 1024` at entry.
- **`Session` pub parallel arrays** (`core/session.rs:122-124`) **[V]**:
  `pub running` + pub `revision` beside private `epochs`; any caller can set
  `running[0]=Some(epoch 999)` then `start(epoch 10)` — validation consults
  only `epochs`, so the advertised epoch rewinds. Current desktop callers
  don't abuse it, but the invariant "epochs[i] == running[i].epoch" is
  unrepresented. **Fix:** private fields + `running()` snapshot + `set_revision`.
- **`wake.rs` has zero tests** **[V]**: the sole Linux wakeup path between
  audio callbacks and the async loop (signal EINTR loop, drain-EAGAIN arm,
  `clear_ready` race at :106-109) — plant a bug in `drain()` and `cargo test`
  stays green. ~20-line tokio test pins coalescing + signal-before/after-wait.
- **`device forget` branches untested** (`desktop/devices.rs:46`): duplicate-name
  ambiguity and no-match paths — the two branches that make targeted forgetting
  safe — have no integration cases; a first-match regression could revoke the
  wrong phone greenly. **[S]**

### 5.21 Remaining register items (lower severity, still real)

Grouped for completeness; each was reported with a concrete trigger by one
agent [S] unless marked. Fix = the one-liner named.

**Desktop:**
- `audio/pulse/mod.rs:542` — pump propagates a transient `default_sink`
  query failure (`?` under a 2 s settle deadline :94-110) into full backend
  teardown + phone disconnect; PipeWire's equivalent degrades to `None` and
  continues. Warn + keep last-known, re-query next event.
- `server.rs:535-606` — eviction target computed *before* the ≤60 s prompt
  and never revalidated at commit: if the least-recent phone stops being
  least-recent during the prompt, Allow evicts the wrong (now-recent) phone;
  Deny returns `Full` from the stale snapshot though a slot freed. Revalidate
  at commit (the QR path in the same function already latches + re-spends).
- `server.rs:284,319-333` — `JoinSet` panics are silently discarded
  (`join_next` result dropped, no log) and `serve_incoming` cleanup is
  sequential, not RAII: a panic leaks the Hub connection (cap 16) and the
  lease owner until restart. Scope-guard cleanup; log `JoinError`.
- `identity.rs:137` — migration test uses fixed `/tmp/omamic-migrate-bind`;
  a killed/concurrent run poisons every later run (`create_dir` unwrap).
  Use the nonce temp-dir pattern its siblings already use.
- `audio/voice/suppression.rs` model-optional tests — see S-15(3).

**Phone:**
- `phone/pairing.rs:151` — the Rust `Pairing` API itself accepts
  `trusted=true` with `token=None` and empty expected fingerprint: skips pin
  check *and* Confirming, auto-accepts. Weaker than the Kotlin gate that
  wraps it; any non-Kotlin caller (or future refactor) bypasses SAS. Reject
  trusted-without-token/fingerprint in `Pairing::new`; fix the enshrining test.
- `phone/engine.rs:485` — `in_flight: AtomicBool` used as a refcount:
  overlapping UniFFI requests clear each other's flag; `stop` then skips
  preemption. `AtomicU32` + Drop-guard inc/dec.
- `phone/engine.rs:1167` — fallback (single-direction) audio re-open runs
  inline `spawn_blocking`-less on the current-thread runtime: Oboe open
  blocks the sole control thread, stalling cancel/status. Mirror the primary
  path's `spawn_blocking`.
- `phone/audio.rs:366` — two clocks (see N-19 table).

**Core:**
- `transport.rs:259` provisional clamp retry lacks a positive test — S-15(4).
- `protocol.rs:787` wire/media parsers have proptest *no-panic* only
  (`let _ =`); no cargo-fuzz target/corpus for `Record::decode`,
  `Header::parse`+`Receiver::push/render`. A future panic in this LAN-facing
  parser (any cert holder can feed it) would have no shrunk replay artefact.
  Add bounded fuzz targets seeded with the existing hostile inputs.
- `core/src/lib.rs:23` `paused_time_advances_without_wall_clock` tests
  *Tokio*, not omamic: break `optional()` (the only production fn in the file)
  and it still passes. Test `optional()` itself.

**Tests (beyond S-15/S-16):**
- `state/tests/model_sim.proptest-regressions:7` — saved case decodes against
  an older `FuzzAction::Select{phone, which}` shape; current shape is
  `{phone}` (`model_sim.rs:2010`): the preserved failure silently decodes to
  a different sequence or drops. Regenerate/prune on strategy change.
- `model_sim.rs:2055` — fuzz `Discover` generates `which ∈ 0u8..1`
  (always 0): the known-endpoint branch (`which % 2`, :2120) is unreachable
  in randomized runs. `0u8..2`.
- `receiver.rs:1735` forward-only proptest asserts no-reorder but not
  progress: drop-everything regression passes vacuously (`windows(2)` on
  empty). Add a liveness floor (decoded ≥ half of successful arrivals).
- `desktop/src/approval.rs:182` — human-answer mapping (`signal_id` check,
  markup `escape()`, terminal y/yes parsing) untested; dropping the
  signal-id check would let a stale toast action approve the *next* pairing.

---

## 6. Test-coverage map (what the suite actually proves)

Counts [V]: core 79 tests, desktop 104, phone 44, state 65 (grep of
`#[test]`/`#[tokio::test]`); plus proptests. Quality is bimodal:

**Genuinely strong (keep, imitate):**
- `crates/core/tests/secure_peers.rs` — real QUIC/rustls/Opus peers, pinned
  certs, clock-drift, busy/unauthorized paths; several tests correctly use
  paused tokio time (:217,:251,:280,:302 and the cancellation test :302-323).
  Its weakness is only the fixture server (S-16).
- `crates/state/tests/model_sim.rs` — virtual time, seeded RNG, `BTreeMap`
  determinism, per-step oracle, bounded quiescence, saved regressions.
  Deterministic and replayable *within the model* (M-10 is about the model
  not being the shipped surface, not about its internal quality).
- Receiver/codec/limiter/backoff suites: hostile-payload NaN/spike tests,
  wraparound tests, exact-boundary `adapt()` tests, limiter proptest over
  `any::<f32>()` incl. ±∞/NaN. Cancellation-safe read path has paused tests
  for trickle/rate/bad-length. State wire round-trips assert full equality
  and strict rejection. Enumerated SAS/pairing adversarial cases exist.
- Desktop/phone tests that drive real `serve`/engine code over boundary fakes
  (fake Ports, fake audio) — the right Tear layering (mock the OS/network
  edge, run the real logic).

**Cannot fail / does not cover (findings S-15, S-16, §5.21):**
real-daemon routes tests all `#[ignore]`d + skip-pass; DFN/DpdfNet tests
vacuous on load error; pin verifier negative untested; provisional clamp
positive untested; protocol proptest envelope-only; `wake.rs` zero tests;
`begin_pairing` rate limit zero tests; `devices forget` ambiguity branches
untested; approval answer-mapping untested; full-message decode mapping for
~10 of 15 variants guarded only by enumerated goldens; no fuzz harness;
no planted-bug record anywhere; stale model_sim regression file;
`lib.rs` tautology test. Android/Kotlin has no automated tests in-tree for
the bridge races in S-14.

**Flakiness risks:** real-sleep tests in `secure_peers.rs:341,357` and
`desktop/tests/routes.rs:197,206,238,325,668,1072` (the last sleeps 1 s to
dodge an ambient admission window — N-19); phone audio tests using real
sleeps for RT-callback timing. None of these carries a seed/token, so a
failure cannot be replayed exactly (T6).

---

## 7. Fix sequencing (smallest-complete order)

**Batch 1 — one-liners and guards (do first, each with its test):**
receiver `<=` (M-03), `write_frame` empty-reject (M-05 tail), post-push DFN
signal (M-01), pairing cancel-priority + committed-before-write (M-02),
`last_seen_now` reset + duplicate-clock/branch deletion (N-18),
URI length cap + `?`-form removal (N-20), `encode()` decode-validate (N-20),
mDNS warn-and-continue (M-08), biased selects (M-09a, S-11),
forget_all closure fix (M-07), Pulse pump warn-and-continue (§5.21).

**Batch 2 — ordering/concurrency fixes:**
stall gating + burst continuity (M-04), write drop-guard + anchored
first-byte deadline (M-05), ApplyRoute persist-first (M-06),
Hub rate limiter onto injected clock (M-09b), phone reply-before-side-effect
+ mute/unmute mapping (S-12), registry cap raise + real-size test (S-13),
Rust `Pairing::new` trusted-invariant (§5.21), Kotlin bridge locking/
generation discipline (S-14), DFN teardown detach + WASAPI bounded queue (S-17).

**Batch 3 — test-truth fixes (make the suite able to fail):**
pin negative + clamp positive tests, un-ignore/gate routes tests with audio
binaries in CI, model-presence-vs-broken distinction, real-server fixture in
secure_peers, paused-time conversions, full-equality protocol proptest,
`wake.rs` test, forward-only liveness floor, planted-bug recipes in comments
for pin/poison/rate/receiver/model_sim oracle (S-15, S-16).

**Batch 4 — the `crates/state` decision (M-10), before any more rules land:**
pick *wire-in* or *delete*. If wire-in: core depends on state; delete core
SAS/trust/epoch/wire-constant duplicates; one golden SAS+frame vector;
v2→v3 persistence migration with golden fixtures; PairTrust/fingerprint
event fix (M-10b); deadline table shared with core; then move `model_sim`
scenarios onto the real adapters (transport bytes + real `Hub`/`stream`/
`engine` shells) so the model stops being a second surface. If delete:
remove from `default-members`, keep `model_sim` scenarios by porting s1–s4/
p_f*/t_f* onto the shipped code first. Either way, stop adding rules to both
copies today.

Dependency note: Batch 4's wire-in subsumes several S/N items (deadline
table, token validator, epoch rule); do Batch 1–3 first regardless — they
apply to the shipped v2 surface that exists today.

---

## 8. What was not checked / residual risk

- **Not read in depth:** DSP/EQ/resampler internals (`suppression.rs` DSP
  math, rubato ASRC internals, `opusic-c` wrapper beyond its contract),
  PipeWire/Pulse/WASAPI callback internals beyond queueing/ownership,
  Windows COM/registry beyond approval cancellation, `doctor`/update-check/
  tray/notification cosmetics, Compose UI, packaging/signing
  (`omamic-release.keystore` sits in-tree — flagging for the owners, not audited).
- **Not executed:** no test suites were run and no live DFN/pairing repro was
  performed (read-only audit). M-01 is verified at the call-graph level
  (no signal after reply push; both listeners share one eventfd) — its exact
  failure rate is schedule-dependent and wants the 5-minute live check in §5.1.
- **Line-number rot:** findings cite the working tree of §1.3, which includes
  another session's uncommitted rewrite. Re-grep every citation before editing.
- **Verification asymmetry:** [V] items were re-read by the lead; [S] items
  rest on a subagent's full-file read. All [S] items include a concrete
  trigger so they can be confirmed or refuted in minutes.
- **Out of scope by request:** UI/UX quality, and all omamic `.md` docs
  (treated as stale; deleted-in-tree `docs/core-architecture/*` was not read).

## 9. Areas verified sound (so nobody re-audits them)

- **TLS/QUIC posture** [V]: TLS 1.3 only, exact ALPN, QUIC v1, 0-RTT off,
  1 bidi/0 uni streams, bounded windows/idle/keepalive; verifiers fail closed
  (empty chain, size caps, ring signature checks still run); clock-clamp
  retry re-runs full WebPki verification at the boundary instant.
- **Control read path** [V]: cancellation-safe partial reads, anchored rate
  window, poison on timeout/bad-length/decode-error/rate, paused-time tests.
- **SAS/commitment** [V]: pure, length-prefixed, domain-separated, 65 536-round
  stretch; identical copies in core/state today (drift risk is M-10g, not a
  current mismatch).
- **Codec/limiter/pcm** [S]: bounds correct; encode limit chain
  `min(path, MAX_DATAGRAM)`; decoder double-checks duration; limiter math
  bounded incl. f32::MAX/NaN with a real proptest; PCM ring fixed-size, no
  growth, odd-byte handling tested.
- **Receiver otherwise** [S]: proper per-phase enum, fixed arrays (no Vec
  growth), no locks/allocs in push/render, explicit `f64` clocks with
  monotonic clamps, ASRC ratio/anchor clamps tested at +2500 ppm, wrapping
  sequence/timestamp arithmetic tested.
- **`crates/state` internals** [S]: sans-IO enforced by clippy config,
  explicit time/entropy everywhere, `BTreeMap/BTreeSet`, seeded model_sim
  with checked-in regressions, mostly-correct phase enums, `NonZero` ids.
- **Backoff curves, reconnect_delay, MediaSender submission atomicity,
  Hub persist serialization (except M-07), QR latch/re-spend at commit
  (except M-10e token-spend timing), atomic identity save, fail-closed
  settings load, secret-free mDNS records** [S].
- **Phone audio RT contract** [S]: callbacks lock-free, capture
  all-or-nothing, Oboe stop-before-close, byte-exact cert pinning on the
  shipped path (the check M-10b lacks), failure-code mappings (except S-12).

## Appendix A — Evidence index (file → findings)

`crates/core/src/transport.rs` → M-05, S-15(1,4), N-20 · `protocol.rs` →
S-16, N-20 · `session.rs` → M-10(c,g), N-20 · `pairing_uri.rs` → N-20, M-10(g) ·
`media/receiver.rs` → M-03, M-04, N-18 · `media/codec.rs` → N-18 ·
`media/limiter.rs` → sound (§9) · `wake.rs` → N-20, M-01 context ·
`crates/desktop/src/stream.rs` → M-01, M-06, M-10(e) · `server.rs` → M-08,
S-11, §5.21 eviction/JoinSet · `pairing.rs` (Hub) → M-07, M-09(b), M-10(e,i) ·
`approval.rs` → M-09(a) · `audio/voice/worker.rs` → M-01, S-17, N-19 ·
`audio/voice/suppression.rs` → S-15(3) · `audio/wasapi/mod.rs` → S-17 ·
`audio/pulse/mod.rs` → §5.21 · `audio/backoff.rs` → N-19 · `settings.rs`,
`identity.rs` → M-10(d), §5.21 tempdir · `ui_state.rs` → N-19, M-10(g) ·
`crates/phone/src/engine.rs` → S-11, S-12, §5.21 · `phone/pairing.rs` → M-02,
§5.21 trusted-invariant · `phone/identity.rs` → S-13 · `phone/audio.rs` → N-19 ·
`android/.../SessionController.kt` → S-14, M-10(b) · `SessionService.kt` →
S-14 · `IdentityStore.kt` → S-13 · `crates/state/src/*` → M-10(a–i), S-16
regressions · `crates/*/tests/*` → S-15, S-16, §6.

## Appendix B — Glossary

**SAS** short authentication string (the 6-digit code both sides compute from
the exchanged nonces). **Epoch** per-stream monotonic start counter
(`NonZeroU32`). **Revision** settings/voice optimistic-concurrency counter.
**Generation** audio-lease CAS counter in the Hub. **PLC** packet-loss
concealment (synthesized audio for a missing frame). **ASRC** asynchronous
sample-rate conversion (drift correction). **DFN** DeepFilterNet.
**Sans-IO** logic core with all I/O/clock/entropy pushed to the shell.

---

*End of report. Generated 2026-12-14 from working tree HEAD `1a05fd6` +
uncommitted changes (§1.3). Re-verify citations before editing; fix batches in §7.*