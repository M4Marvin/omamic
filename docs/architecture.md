# omamic architecture

This document maps the current implementation. Wire constants, validation limits and protocol behavior are defined in `crates/state/src/wire.rs`, `crates/core/src/protocol.rs` and `crates/core/src/transport.rs`.

## Crate map

| Crate | Path | Responsibility |
| --- | --- | --- |
| `omamic-state` | [`crates/state`](../crates/state/src/lib.rs) | Sans-IO deterministic protocol/state layer: `DesktopCore`, `PhoneCore`, `StreamSession`, `TrustStore`, `PhoneRegistry`, SAS/pairing URI logic and wire encoding. No runtime, no I/O, no clock or thread access. Compiled with `#![forbid(unsafe_code)]`. |
| `omamic-core` | [`crates/core`](../crates/core/src/lib.rs) | Transport and media: Quinn QUIC endpoints, TLS 1.3 configuration, certificate pinning, framed control stream, datagram sender, Opus encoder/decoder, playout receiver, resampler, limiter, PCM ring buffers and wake primitives. |
| `omamic-phone` | [`crates/phone`](../crates/phone/src/lib.rs) | Android/desktop-library engine used by the phone app: UniFFI bindings, `PhoneEngine`, Oboe audio bridge, Android Keystore-backed registry storage, connection/session actor. Provides `staticlib` and `rlib` outputs; the C++ Oboe adapter is built by [`crates/phone/src/android/CMakeLists.txt`](../crates/phone/src/android/CMakeLists.txt). |
| `omamic` | [`crates/desktop`](../crates/desktop/src/main.rs) | Desktop coordinator, CLI, platform audio backends, media pump, voice worker, discovery, persistence, approval UI, notifications and Windows tray/pairing windows. Produces the `omamic` and `omamicw` binaries. |

The dependency direction is `omamic` -> `omamic-core` + `omamic-state`, `omamic-phone` -> `omamic-core` + `omamic-state`, and `omamic-core` -> `omamic-state`. `omamic-state` has only `serde`, `serde_json`, `sha2` runtime dependencies (plus `proptest` for tests). `crates/uniffi-bindgen` is a build-time helper for generating Kotlin bindings.

### Sans-IO boundary

`omamic-state` is the decision layer. It exposes finite state machines plus explicit effects/events rather than performing I/O:

- `DesktopCore` owns connections, pairing state, leases, stream state, saved settings and trust decisions; it consumes `DesktopEvent` and emits `DesktopEffect` values plus wire records.
- `PhoneCore` owns connection selection, pairing progress, audio intent and reconnect/start timers; it consumes `PhoneEvent` and emits `PhoneEffect` values.
- `StreamSession` tracks per-stream monotonic epochs and the settings revision CAS.
- `TrustStore` and `PhoneRegistry` own bounded, validated stored state.

The crate enforces the boundary with `#![deny(clippy::disallowed_types, clippy::disallowed_methods)]` and [`crates/state/clippy.toml`](../crates/state/clippy.toml), which rejects ambient clocks, threads, mutexes, sockets, files, environment variables, printing and hash maps. `crates/state/tests/model_sim.rs` drives the pure machines with randomized simulations.

## Wire protocol

### Transport

- QUIC version 1 over UDP, TLS 1.3 only, ALPN `omamic/3` ([`wire.rs`](../crates/state/src/wire.rs), [`transport.rs`](../crates/core/src/transport.rs)). Default port **47165**; the desktop binds the configured identity address, default `[::]:47165` with dual-stack IPv4 fallback when IPv6 is unavailable.
- `rustls` with the ring provider and TLS 1.3 protocol versions. The server requests a client certificate and verifies it as a self-signed root with no chain; the client verifies either the pinned desktop certificate (for an already paired desktop) or a provisional self-signed certificate with the expected server name during first pairing. Peer certificate handling enforces a single-certificate chain and a 4096-byte certificate limit.
- Quinn limits: one bidirectional stream, zero unidirectional streams, a 32-datagram receive buffer, 2-datagram send buffer, constrained stream/window sizes, 10-second idle timeout and 3-second keepalive. The control stream is framed with a 4-byte big-endian length; payloads are limited to 65,536 bytes. The first control record must arrive within 5 seconds, each record has a 5-second completion deadline and a per-second record-rate limit of 32.
- `MediaSender` reuses a small pool of datagram buffers and reports oversized sends; the negotiated datagram size is bounded by `MAX_DATAGRAM = 1100` bytes.

### Control plane

Control records are JSON envelopes with `version: 3` and either a client record `{id, message}` or a server record `Reply {id, message}` / `Push {message}`. Encoding and decoding are strict: unknown fields, unknown message variants, zero request IDs, wrong versions and trailing data are rejected ([`wire.rs`](../crates/state/src/wire.rs)).

Client requests include `GetState`, `GetOwnership`, `Capabilities`, `Acquire`, `Release`, `Start`, `Stop`, `ApplyRoute`, `ApplyVoice`, `Unpair`, and the pairing messages `PairRequest`, `PairReveal`, `PairConfirm`. Server replies include `Status`, `Ownership`, `Capabilities`, pairing replies and error codes; pushes carry route/ownership/status/pairing updates. Error codes are `busy`, `unauthorized`, `unsupported`, `invalid`, `revision_conflict` and `route_conflict`.

Media is separate from the control plane: each audio direction is a sequence of unreliable QUIC datagrams with a 20-byte header (`version=3`, flags including `FLAG_REDUNDANT`, stream/wire id, nonzero epoch, sequence, 64-bit timestamp) followed by an Opus payload. A redundant packet appends the previous encoded frame and its 2-byte length.

### Media path

- Codec: Opus at 48 kHz, 10 ms frames (480 samples), application low-delay, complexity 7, VBR with constraint, DTX disabled. Stream limits are defined in [`crates/core/src/protocol.rs`](../crates/core/src/protocol.rs): microphone is mono and capped at 80 kbps, playback is stereo and capped at 192 kbps; minimum bitrate is half the maximum. Encoders reduce bitrate after one second of send failure and recover after ten seconds of successful sends.
- Receiver: a 32-slot reorder/playout buffer, 12 ms initial delay, 2-second timing window, 120 ms maximum delay, 250 ms stall threshold, 30 ms fade-after-silence, Opus PLC (`decode` with an empty packet), a sinc resampler and an output limiter with knee 0.95 and ceiling 1.0. Non-finite samples are sanitized before resampling. Receiver resets are reported to the media pump, which clears downstream state and resets the voice worker.
- Desktop audio pump: `MediaPump` owns the playback receiver, microphone encoder, capture route, voice worker and PCM ring buffers. Commands arrive through a serialized command channel; generation numbers discard stale start/stop/reconfigure operations. The audio backend owns the active capture stream and reports route/capture state to the pump.

## Pairing and trust

Pairing is a two-phase commit-reveal protocol over the authenticated QUIC connection:

1. The phone generates a 32-byte nonce and sends `PairRequest {id, name, commitment, token}` where `commitment = SHA-256("omamic pairing commitment" || nonce)`. A QR/URI token, when present, authorizes automatic confirmation on the desktop.
2. The desktop replies with its own 32-byte nonce (`PairNonce`) and later checks the revealed phone nonce in `PairReveal` against the commitment in constant time.
3. Both sides derive the six-digit verification code from the phone certificate, desktop certificate, phone nonce and desktop nonce using domain-separated SHA-256 followed by 65,536 additional SHA-256 rounds, reduced modulo 1,000,000 and formatted `XXX XXX` ([`sas.rs`](../crates/state/src/sas.rs)).
4. Without a token the desktop asks its user to approve the connection (60-second window; notification with terminal fallback on Linux, toast on Windows) and the phone sends `PairConfirm {accepted}`. Trusted mode or a valid QR token can confirm without a prompt. Outcomes are `committed`, `declined`, `busy`, `full`, `expired` or `cancelled`.

The pairing URI format is `https://omamic.m4marvin.com/pair#v=3&ip=<ipv4>&port=<port>&fp=<sha256-cert-hex>&name=<percent-encoded-name>[&t=<32-hex-token>]`. Parsing rejects non-canonical encoding, non-IPv4 endpoints, ports below 1024, multicast/broadcast/unspecified addresses and unsupported versions ([`pairing_uri.rs`](../crates/state/src/pairing_uri.rs)).

`TrustStore` accepts at most 16 distinct phone certificates/fingerprints and rejects duplicates on load. When full, approval must name an existing certificate to replace; `least_recent` identifies the oldest entry by `(last_seen, fingerprint)`. `last_seen` is updated at most once per 24 hours. `PhoneRegistry` stores the phone's own certificate/private key and at most 16 saved desktops with a single selected fingerprint, rejecting unreachable endpoints and duplicate fingerprints.

QUIC application close codes are `0` (`ended`), `1` (`failed`), `0x20` (`moved`), `0x21` (`forgotten`) and `0x22` (`storage`); `0x178` is the TLS no-common-protocol alert observed by the phone engine.

## Desktop single-owner model

The desktop service is structured as a single-owner coordinator with explicit message passing:

- `coordinator` owns the `DesktopCore` state machine, active connections, trust store, settings/route/voice operations and persistence requests. All inputs (connections, client records, device commands, route changes, voice runtime events, power events, persistence results) are delivered through one FIFO input channel; the coordinator processes one input at a time and issues effects to runtime adapters. It is the only writer of trust and settings state, so check-updates and other settings fields are preserved across operations.
- `PersistenceHandle` serializes writes through its own FIFO actor; trust and settings files are replaced atomically with temp-file write, `fsync`, rename and parent-directory sync on Unix. A save that fails before rename reports `Busy`; a replaced file whose directory sync fails reports `Busy` followed by `StorageDurabilityUncertain`.
- `MediaPump` is the only owner of the active `Receiver`, `Encoder`, capture route and `Worker`. The coordinator asks the runtime to prepare a warm voice worker, swap it on suppression changes, configure it live for level/voice-chain/EQ changes, or retire it. The pump reports runtime changes (`Off`, `Active`, `Bypassed`, `Recovering`) through coordinator inputs.
- Audio backends own the actual capture stream and expose a serialized command interface plus active-capture state. The PulseAudio backend is selected when the PulseAudio client API can connect and reports a server name that does not contain `pipewire`; otherwise the PipeWire backend is selected. Both Linux backends expose the virtual microphone as `omamic Microphone` (PulseAudio uses a null sink plus remap source; PipeWire advertises an `omamic.microphone` virtual source). Windows requires VB-CABLE (`VBAudioVACMME`) for the virtual microphone and excludes VB-CABLE endpoints from desktop mirroring to avoid feedback loops.
- `media_pump` follows default output changes, swaps encoders on stream generation changes, handles capture faults and resets downstream state when the receiver resets. The PipeWire and PulseAudio capture implementations either follow the default sink/monitor or capture an explicitly named sink; when a default-output lookup fails transiently, the backend keeps the last known route.
- The Linux `logind` watcher translates `PrepareForSleep` into suspend/resume events; the coordinator reacts by releasing/rebuilding audio as appropriate. On Windows the WASAPI backend tracks default-device changes and route ownership with generation counters (`SingleOwnerRouteState`).
- `agent.lock` prevents two desktop service processes from sharing one state directory; the CLI control socket is restricted to the current UID on Linux and a per-user named pipe with an explicit owner check on Windows.

### Voice worker behavior

The voice pipeline is split by suppression algorithm. `None` and `RNNoise` run inline in the media pump path; `DeepFilterNet` runs in a dedicated background thread with ring buffers and wake descriptors because its model inference cannot meet the real-time callback budget ([`worker.rs`](../crates/desktop/src/audio/voice/worker.rs), [`suppression.rs`](../crates/desktop/src/audio/voice/suppression.rs)).

- Live reconfiguration (suppression level, high-pass, gate/expander, auto-leveling, EQ) updates the existing worker. EQ changes crossfade over a settling window; toggles ramp in/out rather than switching abruptly.
- A suppression algorithm change requires a new worker. The coordinator snapshots recent history and gain/limiter state through the pump, builds a replacement worker with `Worker::warm`, then the pump installs it with a short transition crossfade and retires the old worker.
- If the initial background worker cannot be constructed for a non-`None` suppression, the start path falls back to a bypassed worker and reports `Bypassed` rather than pretending the algorithm is active. A replacement worker prepared for a live suppression change that fails is reported as an error without silently substituting another algorithm. Available algorithms are filtered by model presence before being advertised to clients.
- Model lookup checks `OMAMIC_DATA_DIR`, then `../share/omamic` relative to the executable, the executable directory, and the user data directory (`$XDG_DATA_HOME/omamic` or `~/.local/share/omamic`). The release packaging installs `DeepFilterNet3_onnx.tar.gz`; `packaging/models.json` records its source URL and SHA-256, and `omamic doctor` verifies installed models against that manifest.

## Persistence

### Desktop

State root: `$XDG_STATE_HOME/omamic` or `~/.local/state/omamic` on Linux; `%LOCALAPPDATA%\omamic` on Windows. Files are created with private permissions (directory 0700, files 0600 on Unix):

| File | Content | Handling |
| --- | --- | --- |
| `identity.json` | `{certificate: <DER bytes>, private_key: <DER bytes>, bind: <socket address>}` (`deny_unknown_fields`). | Created on first run with a self-signed `omamic.local` certificate and default bind `[::]:47165`. Windows protects the JSON with user-scoped DPAPI (`CryptProtectData`); Linux stores it as a private file. Max encoded JSON 32 KiB, max stored 64 KiB. Corruption or a non-private file makes startup fail rather than silently replacing the identity. Writes are atomic and parent-synced; a post-replace sync failure is reported as durability-uncertain. |
| `trust.json` | `{phones: [{certificate, name, last_seen}]}`; at most 16 peers, no duplicate certs or fingerprints. | Missing file is an empty trust store. Invalid JSON or invalid contents fails closed: the service refuses to start/listen until repaired. Max file size 64 KiB. |
| `settings.json` | `PersistedSettings`: `revision`, `route` (`Mirror` with optional endpoint name), `label`, `voice` (`suppression`, `level`, `voice_chain`, `eq_db`), `saved_trusted`, `check_updates` (default `true`). | Missing file yields defaults. Unreadable/corrupt JSON is renamed to `settings.json.corrupt.<nanoseconds>` and defaults are used; max file size 16 KiB. |
| `agent.lock` | Single-instance lock file. | Held for the service lifetime. |
| `last_update_check` | Unix timestamp of the last Windows update check. | Windows only; 24-hour rate limit. |
| `omamic.log`, `omamic.old.log`, `omamic.fallback.log` | `omamicw.exe` stderr log, rotated above 1 MiB. | Windows only. |

Linux also creates the CLI socket `$XDG_RUNTIME_DIR/omamic/omamic.sock` (falling back to the state directory) and restricts accepted peers to the same UID. Windows uses `\\.\pipe\omamic-<user-SID>` and checks the pipe owner. Runtime code also creates Windows notification registry keys (`HKCU\Software\Classes\AppUserModelId\omamic` and a CLSID entry for the toast activator) when toasts are used; the installer registers autostart under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` and a firewall rule for the executable.

### Android

- `identity.gcm` in the app's no-backup files directory stores the encrypted phone registry (phone certificate, private key, saved desktops, selected desktop). It is AES-GCM encrypted with a non-exportable Android Keystore key named `omamic.identity`; writes go through `AtomicFile` with `fsync`. Missing or corrupt files are treated as a fresh identity; transient read/Keystore failures preserve the file and leave the identity unavailable to the UI. Max stored plaintext is 512 KiB.
- Preferences DataStore (`preferences`) stores the selected capture source, playback gain and trusted-pairing flag. Android backup and device transfer are disabled in the manifest and `data_extraction_rules.xml`.
- The Android phone engine saves registry blobs on identity changes, saved-desktop changes and pairing changes through the `RegistryStorage` callback provided by the app.

## Observability and diagnostics

Desktop logging writes to stderr; under systemd with a matching `JOURNAL_STREAM` it uses journald priority prefixes, otherwise non-terminal stderr is timestamped UTC. `OMAMIC_LOG=debug` enables debug lines. `omamic doctor` performs platform checks: on Linux the systemd user service, PulseAudio/PipeWire server and virtual microphone, model checksums, firewall rules for UDP 47165, and mDNS availability; on Windows the running agent, sign-in autostart, VB-CABLE presence, microphone privacy consent, model checksums, firewall rule and network profile.
