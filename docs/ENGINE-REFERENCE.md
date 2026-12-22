# Omamic Engine Reference

This reference specifies the behavior implemented by the current Rust workspace. Citations use repository-relative paths and line numbers from production code; test-only modules are excluded.

## 1. System Overview and Crate Dependency Graph

### 1.1 Workspace and toolchain

- Workspace version: `0.9.0` (`Cargo.toml:7`).
- Rust edition: `2024`; minimum/toolchain Rust version: `1.99` (`Cargo.toml:8-9`, `rust-toolchain.toml:2`).
- License metadata: `GPL-3.0-or-later` (`Cargo.toml:10`).
- Workspace resolver: 3; default members are `crates/core`, `crates/desktop`, `crates/state` (`Cargo.toml:2-4`).
- No workspace crate declares optional Cargo features; `--all-features` is therefore identical to default features for the members.
- Workspace lints deny `clippy::undocumented_unsafe_blocks` and `clippy::multiple_unsafe_ops_per_block` (`Cargo.toml:12-14`).
- Pinned dependencies relevant to the engine: `quinn 0.11.12` with `runtime-tokio` + `rustls-ring`, `rustls 0.23.46` with `ring`, `tokio 1.54.1`, `opusic-c 1.6.1` with `dred`, `rubato 5.1.0`, `socket2 0.6.5`, `rtrb 0.4.1`, `uniffi 0.32.2`, `proptest 1.12.0` (`Cargo.toml:16-32`).

### 1.2 Crate boundaries and dependency direction

| Crate | Location | Owns | Depends on |
| --- | --- | --- | --- |
| `omamic-state` | `crates/state` | Deterministic, sans-IO protocol and state machines: wire schema, pairing/SAS, `DesktopCore`, `PhoneCore`, `StreamSession`, `TrustStore`, `PhoneRegistry`, pairing URI parsing. | `serde`, `serde_json`, `sha2`; `proptest` for tests (`crates/state/Cargo.toml:9-17`). |
| `omamic-core` | `crates/core` | QUIC endpoints and TLS verifiers, framed control stream, datagram sender, Opus encode/decode, playout receiver/adaptive resampling/limiter, PCM ring buffers, wake primitives. | `omamic-state`, `quinn`, `rustls`, `tokio`, `opusic-c`, `rubato`, `rtrb`, `socket2`, `bytes`, `audioadapter-buffers`; `libc` on Linux/Android (`crates/core/Cargo.toml:9-24`). |
| `omamic-phone` | `crates/phone` | Native phone engine and UniFFI bridge: `PhoneEngine` runtime, Oboe audio actor, C++ adapter, snapshot/failure mapping, Android Keystore-backed registry write callback. | `omamic-core`, `omamic-state`, `uniffi`, `quinn`, `tokio`, `serde_json`, `rcgen`, `getrandom`, `rtrb`; `libc` on Android (`crates/phone/Cargo.toml:12-25`). |
| `omamic` | `crates/desktop` | Desktop binaries and runtime adapters: CLI, coordinator, media pump, PipeWire/PulseAudio/WASAPI backends, voice worker, persistence, discovery, approval, doctor, update check. | `omamic-core`, `omamic-state`, `quinn`, `tokio`, `serde`, `serde_json`, `rcgen`, `getrandom`, `rtrb`, `sha2`, `nnnoiseless`, `ndarray`, `deep_filter`/`tract-onnx`, `rustfft`, `mdns-sd`; Linux/WASAPI platform crates (`crates/desktop/Cargo.toml:9-32`). |

Dependency graph (arrows point from consumer to dependency):

```text
omamic (desktop) ---> omamic-core ---> omamic-state
       |                                    ^
       +------------------------------------+
omamic-phone -------> omamic-core ----------+
       +------------> omamic-state
```

`crates/uniffi-bindgen` is a separate workspace member used only to generate Kotlin bindings (`crates/uniffi-bindgen/Cargo.toml`).

### 1.3 Binary targets

- `omamic` is the desktop service/CLI binary from the package in `crates/desktop` (`crates/desktop/Cargo.toml:1-8`; entry point `crates/desktop/src/main.rs:23-60`).
- `omamicw` is the Windows GUI/no-console launcher built from `crates/desktop/src/bin/omamicw.rs`; it spawns `omamic.exe` with `CREATE_NO_WINDOW` and routes stderr to a log file (`crates/desktop/src/bin/omamicw.rs:1-47`).

### 1.4 Sans-IO and safety invariants

- `omamic-state` declares `#![forbid(unsafe_code)]` and denies `clippy::disallowed_types` and `clippy::disallowed_methods` (`crates/state/src/lib.rs:1-2`).
- `crates/state/clippy.toml` disallows `Instant`, `SystemTime`, `Mutex`, `RwLock`, `OnceLock`, thread joins, TCP/UDP sockets, `HashMap`/`HashSet`, files, subprocesses, standard I/O, and their associated ambient methods (`crates/state/clippy.toml:1-30`). Time is injected as `MonoMs`/`UnixSecs`; all I/O is returned as effects.
- Other crates use `unsafe` only with `SAFETY:` comments; the workspace lints enforce one documented unsafe operation per block (`Cargo.toml:12-14`).

## 2. Wire Protocol and Framing

### 2.1 Constants

| Constant | Value | Location |
| --- | --- | --- |
| Protocol version | `3` | `crates/state/src/wire.rs:7`, `crates/core/src/protocol.rs:7` |
| ALPN | `omamic/3` | `crates/state/src/wire.rs:8` |
| Default UDP port | `47165` | `crates/state/src/wire.rs:9` |
| Max control frame | `65536` bytes | `crates/state/src/wire.rs:10` |
| Media header size | `20` bytes | `crates/state/src/wire.rs:11` |
| Max media datagram | `1100` bytes | `crates/state/src/wire.rs:12` |
| Audio frame | `480` samples (10 ms at 48 kHz) | `crates/state/src/wire.rs:13`, `crates/core/src/pcm.rs:3` |
| Audio sample rate | `48000` Hz | `crates/core/src/pcm.rs:3` |
| Approval window | `60000` ms | `crates/state/src/wire.rs:14` |
| Max trusted phones | `16` | `crates/state/src/trust.rs:4`; re-exported as `MAX_PHONES` in `crates/core/src/session.rs:7` |
| Max saved desktops | `16` | `crates/state/src/registry.rs:5` |
| Max connections | `16` | `crates/state/src/desktop.rs:18` |
| Display name max | `64` characters | `crates/state/src/types.rs:7` |
| Endpoint text max | `256` characters | `crates/state/src/types.rs:8` |
| Endpoints per list | `32` | `crates/state/src/types.rs:9` |
| Platform text max | `32` characters | `crates/state/src/types.rs:10` |
| Suppression algorithms per list | `8` | `crates/state/src/types.rs:11` |
| Certificate DER max | `4096` bytes | `crates/state/src/types.rs:12` |
| Pair token max | `64` characters | `crates/state/src/types.rs:13` |
| mDNS service type | `_omamic._udp.local.` | `crates/desktop/src/discovery.rs:12` |
| mDNS host | `omamic-<first 16 hex chars of device id>.local` | `crates/core/src/protocol.rs:17-19` |
| mDNS TXT keys | `v=<protocol version>`, `id=<64-hex fingerprint>` | `crates/desktop/src/discovery.rs:10-18` |

All text-valued fields reject empty strings, strings longer than their limit, and control characters (`crates/state/src/types.rs:178-180`). `DeviceId` is 16 bytes displayed as 32 lowercase hex chars (`crates/state/src/types.rs:87-94`). `Fingerprint` is the SHA-256 of the DER certificate, 32 bytes displayed as 64 lowercase hex chars (`crates/state/src/types.rs:96-126`). `ReqId` and `Epoch` are nonzero `u32` values (`crates/state/src/types.rs:46-81`). `Revision`, `Generation`, `OpId`, `ConnId`, `MonoMs`, and `UnixSecs` are transparent `u64` wrappers (`crates/state/src/types.rs:15-44`).

### 2.2 Control envelope and framing

- A control record is a 4-byte big-endian JSON length followed by JSON; `MAX_CONTROL` bounds both the JSON payload and the frame (`crates/state/src/wire.rs:441-461`).
- Client envelope: `{"version":3,"record":{"id":<nonzero u32>,"message":{...}}}` (`crates/state/src/wire.rs:428-433`).
- Server envelope: `{"version":3,"record":{"Reply":{"id":...,"message":...}}}` or `{"version":3,"record":{"Push":{"message":...}}}` (`crates/state/src/wire.rs:434-439`).
- Both envelopes use `#[serde(deny_unknown_fields)]`; message and payload shadows reject unknown fields (`crates/state/src/wire.rs:183-427`).
- Decode rejects version other than 3, zero request IDs, frame-length mismatch, trailing bytes, unknown variants, and oversized frames (`crates/state/src/wire.rs:464-491`, validated in tests `crates/state/src/wire.rs:493-626`).
- Message variants use externally tagged JSON: `{"type":"<Variant>","payload":{...}}` (`crates/state/src/wire.rs:98-181`).
- `Stream` serializes as `mic` or `playback` (`crates/state/src/types.rs:395-400`). `Suppression` serializes as `none`, `rnnoise`, `deep_filter_net` (`crates/state/src/types.rs:502-509`); the parked `DpdfNet` variant exists only in `omamic-core` protocol (`crates/core/src/protocol.rs:222-230`) and is not in the active state/wire enum.

### 2.3 Complete client-to-desktop message table

`ClientMessage` is defined at `crates/state/src/wire.rs:98-137`; strict payload shadows are at `crates/state/src/wire.rs:206-350`.

| Variant | Payload fields | Semantics / constraints |
| --- | --- | --- |
| `GetState` | empty object | Returns current `Status { revision, running }`; requires trusted certificate. |
| `GetOwnership` | empty object | Returns current `Ownership { generation, state }`. |
| `Capabilities` | empty object | Returns `Capabilities { desktop: Some(DesktopRoutes) }`. |
| `Acquire` | `expected_generation: Option<Generation>` | Request the single audio lease. Free lease grants and emits `AcquireAudioHardware`; if another owner exists, takeover requires same phone certificate or matching expected generation. Refused while handing over/resetting. |
| `Release` | empty object | Owner tears down streams/settings ops, bumps generation, enters `HandingOver`, replies `Free` ownership. |
| `Start` | `stream: Stream`, `epoch: Epoch` | Owner starts mic or playback; epoch must be strictly greater than previous epoch for that stream; mic requires desktop microphones available and no pending voice prep; playback cannot start while mic worker prep/route rollback is in progress (it may be parked as `Reopening`). |
| `Stop` | `stream: Stream` | Owner stops one stream; aborts starting state, stops stream, returns `Status`. |
| `ApplyRoute` | `expected_revision: Revision`, `route: Route` | Revision CAS; only owner; persists settings, then opens route. Failure persists rollback and returns `RouteConflict`. |
| `ApplyVoice` | `expected_revision: Revision`, `voice: VoiceSettings` | Revision CAS; only owner; suppression algorithm must be in advertised `suppression_algorithms`; no mic worker startup or pending settings op; same algorithm updates persistently in place, changed algorithm prepares/swaps worker. |
| `Unpair` | empty object | Desktop revokes the calling phone certificate, closes all its connections with `Forgotten`, persists trust. |
| `PairRequest` | `id: DeviceId`, `name: DisplayName`, `commitment: [u8;32]`, `token: Option<PairToken>` | Starts pairing handshake; not allowed on a connection used for a session or already holding/acquiring the lease; rate-limited. |
| `PairReveal` | `nonce: [u8;32]` | Reveals phone nonce; commitment must match `SHA-256("omamic pairing commitment" || nonce)`. |
| `PairConfirm` | `id: DeviceId`, `accepted: bool` | Confirms or declines after `PairAwaitingConfirm`; requires matching id/connection. |

### 2.4 Complete desktop-to-client reply table

`ServerReply` is defined at `crates/state/src/wire.rs:141-163`; payload shadows at `crates/state/src/wire.rs:352-383`.

| Variant | Payload | Semantics |
| --- | --- | --- |
| `PairNonce` | `nonce: [u8;32]` | Server nonce for SAS; generated nonzero random. |
| `PairAwaitingConfirm` | `id: DeviceId` | Phone may now confirm; sent after replay/proof or after human approval. |
| `PairFinal` | `id: DeviceId`, `outcome: PairFinalOutcome` | Final pairing result; also used for expire/decline/busy/full. |
| `Capabilities` | `desktop: Option<DesktopRoutes>` | Current desktop capability snapshot (always `Some` from `DesktopCore`). |
| `Status` | `revision: Revision`, `running: RunningStreams {mic: Option<Epoch>, playback: Option<Epoch>}` | Current settings revision and active stream epochs. |
| `Ownership` | `Ownership {generation: Generation, state: OwnershipState}` | Lease ownership view for requesting connection. |
| `Error` | `code: Code` | Protocol error code. |

`PairFinalOutcome` variants (`crates/state/src/wire.rs:87-96`): `committed`, `declined`, `busy`, `full`, `expired`, `cancelled`.

### 2.5 Complete desktop-to-client push table

`ServerPush` is defined at `crates/state/src/wire.rs:165-181`; payload shadows at `crates/state/src/wire.rs:385-409`.

| Variant | Payload | Trigger |
| --- | --- | --- |
| `DesktopRoutes` | `DesktopRoutes` | On authenticated connection, route/output change, voice apply, mic availability change, power resume, or route commit/rollback. |
| `Ownership` | `Ownership` | Defined in the wire schema and handled by the phone; current `DesktopCore` emits ownership via replies to `GetOwnership`/`Acquire`/`Release`, not as a push. |
| `Status` | `revision`, `running` | Stream or settings state changes. |
| `Error` | `code` | Defined in the wire schema and handled by the phone; current `DesktopCore` emits errors in replies, not as a push. |
| `PairFinal` | `id`, `outcome` | Pairing terminal outcome when no reply request is pending. |

`DesktopRoutes` fields (`crates/state/src/types.rs:649-662`): `voice_runtime: Option<VoiceRuntime>`, `mic_available: Option<bool>`, `platform: PlatformText`, `name: EndpointText`, `endpoints: EndpointList`, `effective: Option<Route>`, `resolved: Option<EndpointText>`, `revision: Revision`, `voice: VoiceSettings`, `suppression_algorithms: SuppressionList`. `Route` currently has only `Mirror {name: Option<EndpointText>}` (`crates/state/src/types.rs:568-594`).

### 2.6 Revisions, generations, and epochs

- `Revision` is a settings/route/voice CAS version. `StreamSession::commit_revision(expected)` returns `RevisionConflict` if `expected` differs and otherwise increments by 1 (saturating at `u64::MAX`); `adopt_revision` accepts a new revision (`crates/state/src/session.rs:50-60`). `DesktopCore::revision()` reads the owned session revision or saved settings revision (`crates/state/src/desktop.rs:923-928`).
- `Epoch` is a nonzero `u32`, strictly increasing per stream. `StreamSession::validate_start` rejects `epoch <= previous`; `stop` clears running but keeps the epoch mark (`crates/state/src/session.rs:30-48`).
- `Generation` increases on lease grant, takeover, release, and disconnect; ownership snapshots carry it so phones can ignore stale ownership (`crates/state/src/desktop.rs:930-932`, `crates/state/src/phone.rs:2482-2504`).
- `OpId` identifies asynchronous desktop effects/workers; stale completions are ignored or retired by exact op matching (`crates/state/src/desktop.rs:490-617`, `crates/state/src/desktop.rs:113-151`).

### 2.7 Close codes and error codes

`CloseCode` numeric wire values (`crates/state/src/types.rs:418-436`):

| Variant | Value | Meaning |
| --- | --- | --- |
| `Ended` | `0` | Normal/expected connection end; phone treats as reconnectable if intent active/auto-reconnect. |
| `Failed` | `1` | Protocol/handshake/write/storage-indeterminate failure; phone maps to `DesktopUnavailable`. |
| `Moved` | `0x20` | Lease taken over by another connection; phone records `InUse`/stops intent. |
| `Forgotten` | `0x21` | Certificate revoked by desktop (local or remote forget); phone enters `Revoked`. |
| `Storage` | `0x22` | Desktop storage durability failure; phone reports `DesktopStorageFailed`. |

Also defined in core protocol: TLS alert `NO_COMMON_PROTOCOL = 0x178` (`crates/core/src/protocol.rs:21-27`), mapped by the phone engine to `ProtocolMismatch` (`crates/phone/src/engine.rs:1203`).

`Code` is serialized as JSON variant names (no numeric wire values) and has these variants (`crates/state/src/types.rs:408-416`):

| Variant | Meaning |
| --- | --- |
| `Busy` | Operation blocked by in-progress state, handover, deadlines, or rate limit. |
| `Unauthorized` | Certificate not trusted, desktop storage failed, or request not allowed before trust. |
| `Unsupported` | Requested capability not advertised (e.g. suppression algorithm not available). |
| `Invalid` | Malformed/out-of-order request, bad epoch, wrong pairing phase/connection, or session invalid. |
| `RevisionConflict` | `ApplyRoute`/`ApplyVoice` `expected_revision` does not match current revision. |
| `RouteConflict` | Route/audio hardware unavailable or route switch failed and rolled back. |

### 2.8 Media datagram layout

The unreliable datagram format is written and parsed by `crates/core/src/protocol.rs:75-124`:

| Byte offset | Size | Field | Encoding |
| --- | ---: | --- | --- |
| `0` | 1 | protocol version | `3` |
| `1` | 1 | flags | bit 0 = `FLAG_REDUNDANT`; all other bits must be 0 |
| `2..4` | 2 | stream id | big-endian: `1` = mic, `2` = playback |
| `4..8` | 4 | epoch | big-endian nonzero `u32` |
| `8..12` | 4 | sequence | big-endian `u32` |
| `12..20` | 8 | timestamp | big-endian `u64` (samples) |
| `20..` | variable | Opus payload | optional redundancy tail |

`Header::parse` rejects packets that are empty, longer than the caller limit/`MAX_DATAGRAM`, wrong version, unknown flag bits, mismatched stream id or epoch, or too short for the header (`crates/core/src/protocol.rs:98-123`). A redundant payload appends the previous Opus frame followed by its 2-byte big-endian length (`crates/core/src/media/codec.rs:15-32,125-142`).

## 3. Security, Cryptography, and Pairing Model

### 3.1 Certificates, TLS, and pinning

- Each desktop/phone generates a self-signed certificate for `omamic.local` via `rcgen` on first run (`crates/desktop/src/identity.rs:83-94`, `crates/phone/src/engine.rs:615-634`).
- Fingerprints are SHA-256 over the DER certificate bytes, rendered as 64 lowercase hex chars (`crates/state/src/types.rs:96-126`, `crates/state/src/sas.rs:6-8`).
- QUIC uses TLS 1.3 only with the rustls ring provider and ALPN `omamic/3` (`crates/core/src/transport.rs:136-142,229-243,352-375`). Early data is disabled (`crates/core/src/transport.rs:238,369`).
- Server verifies the client certificate as a self-signed root with no intermediate chain and rejects certificates longer than 4096 bytes (`crates/core/src/transport.rs:175-207`).
- Paired phone client pins the exact desktop certificate DER (`PinnedDesktopVerifier`, `crates/core/src/transport.rs:313-361`). First pairing uses a provisional verifier that requires a valid single self-signed certificate and expected server name (`crates/core/src/transport.rs:246-311`).
- Certificate validity-time errors are retried once using the certificate's clamped time (`crates/core/src/transport.rs:162-173,198-205,270-278`).
- Peer certificate extraction requires exactly one certificate in the chain (`crates/core/src/transport.rs:377-386`).

### 3.2 SAS commit-reveal handshake

- SAS domain separators and parameters (`crates/state/src/sas.rs:4-54`):
  - Commitment: `SHA-256("omamic pairing commitment" || nonce)` where nonce is 32 bytes.
  - Fingerprint: `SHA-256(cert_der)`.
  - Verification code input: domain string `"omamic pairing code"`, then length-prefixed (`u32` big-endian) phone cert DER, desktop cert DER, phone nonce, desktop nonce; SHA-256 then 65,536 additional SHA-256 rounds; first 4 digest bytes as big-endian `u32` modulo 1,000,000; formatted as `XXX XXX` (`crates/state/src/sas.rs:32-54`).
- Constant-time equality is used for commitment/token checks (`crates/state/src/sas.rs:18-30`, `crates/state/src/desktop.rs:1944-1947`).
- Desktop pairing states (`crates/state/src/desktop.rs:212-238`): `Idle` → `AwaitingNonceGeneration` → `AwaitingReveal` → either `AwaitingApproval` (human prompt, unless trusted mode or valid QR token) or `AwaitingConfirm` (auto-confirm path) → `AwaitingConfirmHuman` after human approval → trust persist commit.
- Pairing rate limits: 5 attempts/30 s global, 3/60 s per peer source, at most 256 tracked sources (`crates/state/src/desktop.rs:18-23,1920-1937`).
- Reveal window: 10 seconds from request/nonce; after reveal, approval/confirm window: 60 seconds (`crates/state/src/desktop.rs:24,1959,1991,2029`). Trust persistence commit timeout: 5 seconds (`crates/state/src/desktop.rs:26,2186`).
- Human approval notification payload includes connection, SAS code, phone name, and optional least-recent replacement fingerprint when the 16-phone store is full (`crates/state/src/desktop.rs:2039-2058`).
- Trust commit is serialized: `PersistTrust` → on success merge `next_trust` with any newer `last_seen`, bump trust generation, add peer and reply `Committed`; on failure/timeout/expiry replies `Busy` or storage-failed (`crates/state/src/desktop.rs:2152-2289`).

### 3.3 Pairing URI format and validation

- Prefix/scheme: `https://omamic.m4marvin.com/pair#` (`crates/state/src/pairing_uri.rs:4`).
- Parameters, in exact order: `v=<protocol version>&ip=<canonical IPv4>&port=<port>&fp=<64-hex fingerprint>&name=<percent-encoded name>` plus optional `&t=<32-hex token>` (`crates/state/src/pairing_uri.rs:97-110,118-176`).
- Limits/validation: max URI length 1024; version must equal `3`; IPv4 must be canonical, not unspecified/multicast/broadcast; port must be ≥1024; name must be canonical percent-encoding of a valid `DisplayName`; token is exactly 32 lowercase hex chars (`crates/state/src/pairing_uri.rs:5-7,56-78,118-176`).
- Parsing rejects missing/extra/reordered parameters, embedded `=`, non-canonical IP/port/name, and malformed percent escapes (`crates/state/src/pairing_uri.rs:128-176,178-225`).
- Phone manual endpoint parsing also enforces IPv4 only, port ≥1024, and rejects unspecified/multicast/broadcast addresses (`crates/phone/src/lib.rs:71-108`).

### 3.4 Trust/registry caps, revocation, and persisted v3 state

- `TrustStore`: at most 16 phones; duplicate certificates or fingerprints are rejected; `least_recent()` chooses minimum `(last_seen, fingerprint)` when full; `touch` updates `last_seen` at most once per 24 h (`crates/state/src/trust.rs:4-5,45-60,73-132`).
- `PhoneRegistry`: stores phone certificate, private key (nonempty, ≤4096 bytes), at most 16 saved desktops, unique desktop fingerprints, optional selected fingerprint that must be in the saved list; endpoints must be reachable (port nonzero, non-unspecified/non-multicast/non-broadcast) (`crates/state/src/registry.rs:5-17,102-104,140-169,220-238`).
- Revocation: `ForgetPhone`/`ForgetAllPhones` or desktop `ClientMessage::Unpair` increments trust generation, removes cert(s), closes matching connections with `CloseCode::Forgotten`, and persists the new trust store; failed revocation persistence triggers storage failure (`crates/state/src/desktop.rs:1751-1794,2215-2222`).
- Trust JSON shape: serialized as `{"phones":[{certificate, name, last_seen}]}` with bounded-peers deserialization (`crates/state/src/trust.rs:135-181`). Invalid trust data fails closed and prevents the service from listening (`crates/desktop/src/persistence.rs:89-96`, `crates/desktop/src/server.rs:1784`).
- Desktop identity JSON requires `certificate` and `private_key` byte arrays plus `bind` socket address; max 32 KiB plaintext; file must be a private regular file on Unix (no group/other bits); on Windows it is DPAPI-protected before atomic write (`crates/desktop/src/identity.rs:10-20,69-97`, `crates/desktop/src/platform.rs:186-252`).
- Settings JSON requires `revision`, `route`, `label`, `voice`, `saved_trusted`, `check_updates`; unknown fields rejected (`crates/state/src/types.rs:470-491`). Corrupt/unreadable settings are quarantined to `<name>.corrupt.<nanos>` and defaults used (`crates/desktop/src/persistence.rs:63-87,123-134`).
- Atomic desktop writes: random temp file `.new` created privately, write+`sync_all`, rename/replace (Windows `MoveFileExW` replace+write-through), then parent-directory sync on Unix (`crates/desktop/src/platform.rs:121-176`). Sync failure after replace reports `SyncUncertain`/`StorageDurabilityUncertain` (`crates/desktop/src/persistence.rs:19-39,148-176`).

## 4. Core State Machines

### 4.1 `DesktopCore` structure

`DesktopCore` owns all desktop protocol state (`crates/state/src/desktop.rs:450-477`). Key configuration (`DesktopConfig`, `crates/state/src/desktop.rs:31-42`): desktop certificate, trusted-mode flag, mic availability, initial voice runtime, platform name, endpoint name, output endpoints, advertised suppression algorithms, persisted settings. `DesktopCore::new` initializes lease `Free`, generation 0, empty peers/connections/rate buckets, pairing `Idle`, `next_op = 0` (`crates/state/src/desktop.rs:643-673`).

`DesktopCore::handle(now, wall, event)` first runs `sweep(now)` to enforce deadlines, then processes one event and returns `Vec<DesktopEffect>` (`crates/state/src/desktop.rs:675-826`). `next_deadline()` returns the earliest deadline among pairing slot, handover, QR token, pending trust commit, and active session mic/playback/settings timers (`crates/state/src/desktop.rs:864-917`).

### 4.2 Lease states and transitions

`LeaseState` (`crates/state/src/desktop.rs:167-181`):

| State | Fields | Entry/exit |
| --- | --- | --- |
| `Free` | none | Initial; after teardown completes; after audio release during reset. |
| `Owned(ActiveSession)` | active connection, cert/fingerprint/name, session op, `StreamSession`, mic/playback state, mic worker op, pending settings op | Granted by `Acquire` on free lease; entered after handover grant when audio release completes. |
| `HandingOver` | departing conn/op/name, optional pending grant, deadline | Entered on `Release`, `Disconnect` of owner, or takeover; closes departing connection with `Moved` on takeover, releases audio hardware, replies `Ownership::Free`/starts grant; deadline `HANDOVER_TIMEOUT_MS = 3000 ms` forces `ForceResetAudioHardware`. |
| `Resetting` | departing op | Entered when handover times out or audio pump fails; waits for `AudioHardwareReleased` matching op before becoming `Free`. |

`ActiveSession` (`crates/state/src/desktop.rs:153-165`) contains connection identity, `session_op`, `StreamSession`, mic session state, `mic_worker`, playback session state, `settings_op`.

Mic lifecycle `MicSessionState` (`crates/state/src/desktop.rs:75-95`):

| State | Meaning / transition |
| --- | --- |
| `Stopped` | No mic; `Start(Mic)` validates epoch and mic availability, creates worker op, sets `StartingWorker`, emits `SpawnVoiceWorker`. |
| `StartingWorker` | Worker build in flight; deadline `WORKER_START_TIMEOUT_MS = 15000 ms`. `MicWorkerReady` validates epoch and emits `StartMicStream`, transitioning to `StartingStream`; failure/timeout aborts with `Busy`. |
| `StartingStream` | Audio stream starting; deadline `STREAM_START_TIMEOUT_MS = 5000 ms`. `MicStreamStarted(Ok)` calls `StreamSession::start` and enters `Running`; failure aborts with code. |
| `Running {epoch}` | Stream running; `Stop(Mic)` aborts worker and stops stream; `Start` while running replaces worker (retires old worker, spawns new `StartingWorker`). |

Playback lifecycle `PlaybackSessionState` (`crates/state/src/desktop.rs:96-112`):

| State | Meaning / transition |
| --- | --- |
| `Stopped` | No playback; `Start(Playback)` validates epoch and route/voice gates; normally sets `Starting` and emits `StartPlaybackStream`. |
| `Reopening {op, pending_start}` | A route change (`ApplyingRoute`/`OpeningRoute`) is in progress and playback start was requested; request is parked and starts automatically after route commit (`complete_playback_reopen`). |
| `Starting {op,req,epoch,deadline}` | Stream start in flight (5 s deadline); `PlaybackStreamStarted(Ok)` enters `Running`; failure aborts with code. |
| `Running {epoch}` | Stream running. |

`PendingSettingsOp` (`crates/state/src/desktop.rs:113-151`): `PreparingVoice`, `PersistingVoice`, `ApplyingRoute`, `OpeningRoute`, `RollingBackRoute`; all carry operation/request ids and deadlines. Only one settings op per session is allowed.

### 4.3 Desktop events and effects contracts

`DesktopEvent` variants (`crates/state/src/desktop.rs:247-348`):

| Event | Contract |
| --- | --- |
| `ConnectionOpened {conn, cert, source}` | Registers authenticated TLS connection; rejects with `Ended` if connection cap reached; ignored if storage failed. |
| `ConnectionAuthenticated {conn}` | Adds trusted peer if cert in trust store, pushes initial `DesktopRoutes`, schedules `PersistTrust` touch if due. |
| `WireIn {conn, record}` | Routes pairing messages regardless of trust; other messages require trusted cert and non-failed storage, else `Unauthorized` + close `Ended`. |
| `Disconnected {conn}` | Removes peer/connection, aborts pairing if on that connection, starts handover release if owner. |
| `AudioHardwareReleased {session_op}` | Completes handover/reset, grants pending acquire if still valid, emits `AcquireAudioHardware`. |
| `MicWorkerReady/Failed {op}` | Advances or aborts pending mic worker; stale ops retired. |
| `SettingsPersisted {op,result}` | Commits voice settings or advances route persistence; advances rollback/failure. |
| `RouteOpened {op,result}` | Commits route + revision on success, reopens parked playback, pushes routes; failure begins non-destructive rollback to previous persisted route. |
| `TrustPersisted {op,result}` | Commits pairing trust or handles revocation failure via `storage_failed`. |
| `TrustTouchPersisted {op,fingerprint,unix_secs}` | Applies `last_seen` update if trust generation unchanged. |
| `ServerNonceGenerated {op,nonce}` | Stores server nonce, transitions pairing to `AwaitingReveal`, replies `PairNonce`; zero nonce cancels pairing. |
| `OutputsChanged {endpoints,resolved}` | Replaces advertised endpoints/resolved sink and pushes routes to owner. |
| `MicAvailabilityChanged(bool)` | Updates availability; if false aborts running mic with `Busy`, resets runtime, pushes status/routes to peers/owner. |
| `VoiceRuntimeChanged {session_op,worker_op,runtime}` | Accepts only when session op matches owner and runtime gating rules pass (see below); updates runtime and pushes routes to owner. |
| `MicStreamStarted/PlaybackStreamStarted {op,result}` | Commits or aborts stream start with result code. |
| `StreamFaulted {stream}` | Aborts stream with `RouteConflict` (playback) or `Busy` (mic), resets runtime for mic, pushes status/routes. |
| `AudioPumpFailed {session_op}` | Tears down session, closes connection with `Failed`, releases hardware via `Resetting`. |
| `PowerSuspended` | Tears down active streams/settings with `Busy`, resets runtime, pushes routes/status. |
| `PowerResumed` | Pushes routes/status and emits `ResumeNetworkAndAudio`. |
| `HumanApproved/Declined {op}` | Advances human approval pairing to `AwaitingConfirmHuman` or aborts with `Declined`. |
| `ForgetPhone {cert}` / `ForgetAllPhones` | Revokes cert(s), closes matching connections with `Forgotten`, persists trust. |
| `QrTokenSet/Cleared`, `ActivateQr/DeactivateQr` | Manage QR session token/expiry; QR bound to one connection on `PairRequest`. |
| `SetMuted/ToggleMute` | Updates desktop mute flag (reflected in snapshot). |
| `RttUpdated {conn,rtt_ms}` | Updates peer RTT display value. |
| `StorageDurabilityUncertain` | Enters fail-closed storage failure state: clears trust/pairing/QR, closes all connections with `Storage`, tears down session/hardware. |
| `DeadlineReached` | Sweep-only event; deadlines are processed before the match. |

`DesktopEffect` variants (`crates/state/src/desktop.rs:350-425`): `Send`, `CloseConnection`, `RequestHumanApproval`, `CancelHumanApproval`, `PersistTrust`, `PersistSettings`, `OpenRoute`, `SpawnVoiceWorker`, `PrepareVoiceWorker`, `ConfigureVoiceWorker`, `GenerateServerNonce`, `ForceResetAudioHardware`, `RetireVoiceWorker`, `SwapVoiceWorker`, `AcquireAudioHardware`, `ReleaseAudioHardware`, `StartMicStream`, `StopMicStream`, `StartPlaybackStream`, `StopPlaybackStream`, `ResumeNetworkAndAudio`.

### 4.4 Desktop authentication, routes, and voice runtime gating

- On `ConnectionAuthenticated`, `authenticate` verifies the cert is in `TrustStore`, enforces `MAX_CONNECTIONS`, inserts the peer, and immediately pushes a populated `DesktopRoutes` snapshot (`crates/state/src/desktop.rs:1272-1325`). Thus a reconnect receives current endpoints/effective route/resolved sink/voice/revision/algorithm list without waiting for a later `OutputsChanged`.
- `routes_snapshot` always populates `voice_runtime`, `mic_available`, `platform`, `name`, `effective`, and `revision`, and copies current `endpoints`, `resolved`, `voice`, and `suppression_algorithms` (`crates/state/src/desktop.rs:1257-1270`).
- `VoiceRuntimeChanged` acceptance (`crates/state/src/desktop.rs:761-790`): non-`Off` runtime is accepted only when the lease is owned by the matching `session_op`, mic is available, mic state is `StartingStream` or `Running`, a `mic_worker` exists, and `mic_worker == worker_op`. `Off` is accepted when mic is `Stopped`/`StartingWorker`, or the worker matches `mic_worker`.
- `Capabilities` reply includes the same routes snapshot (`crates/state/src/desktop.rs:1386-1396`).
- On authentication, `trust.touch` emits `PersistTrust` at most every 24 h; on success `last_seen` updates only if trust generation is unchanged (`crates/state/src/desktop.rs:1313-1324,2291-2306`).

### 4.5 Settings, voice, and non-destructive route rollback

- `ApplyVoice` (`crates/state/src/desktop.rs:2874-2947`): requires owner, matching revision, no mic start in progress, no pending settings op, and algorithm present in advertised list. If suppression algorithm changes, sets `PendingSettingsOp::PreparingVoice`, emits `PrepareVoiceWorker`. Otherwise creates `PersistingVoice` and emits `PersistSettings` with revision+1.
- Worker-ready for `PreparingVoice` then emits `PersistSettings` with `needs_worker_swap: true` and new revision (`crates/state/src/desktop.rs:2590-2660`).
- On persistence success, `try_commit_settings` adopts new revision in `StreamSession`, updates saved settings voice/revision, replies `Status`, pushes `DesktopRoutes`, then either `SwapVoiceWorker` (retiring old worker) for algorithm change or `ConfigureVoiceWorker` for in-place updates when mic active (`crates/state/src/desktop.rs:2791-2873`).
- `ApplyRoute` persists new route at revision+1; on persistence success it emits `OpenRoute` (`ApplyingRoute` → `OpeningRoute`). On `RouteOpened(Ok)` it commits revision/route, reopens parked playback if requested, replies `Status`, and pushes routes (`crates/state/src/desktop.rs:2949-2987,3045-3166`).
- Non-destructive rollback: if `OpenRoute` fails or its 10 s deadline expires, `begin_route_rollback` keeps live route/voice state untouched, replies to any parked playback start with `RouteConflict`, sets `RollingBackRoute`, and persists the previous settings snapshot. Successful rollback replies `RouteConflict` and pushes routes; rollback persistence failure triggers storage failure (`crates/state/src/desktop.rs:3066-3081,3152-3166,3223-3252`).
- Playback start during route persistence/opening is parked in `Reopening` with `pending_start`; after route commit it starts automatically (`crates/state/src/desktop.rs:2392-2472,3167-3221`).

### 4.6 `PhoneCore` structure and views

`PhoneCore` (`crates/state/src/phone.rs:605-633`) owns registry, discovered endpoints, audio intent, connection lifecycle, audio hardware state, pairing state, in-flight RPCs, desktop routes/ownership/revision, streams, reconnect/backoff state, and failure/error. Constructed with incarnation seed for snapshot version and a reconnect jitter sample (`crates/state/src/phone.rs:636-671`).

`PhoneSnapshot` (`crates/state/src/phone.rs:317-331`) exposes `version`, `selected`, `connection`, `intent`, `mic`, `playback`, `hardware`, `desktop_routes`, `ownership`, `pairing`, `saved`, `error`. View enums (`crates/state/src/phone.rs:279-308`): `DirectionView` (`Stopped`, `Starting`, `Running`, `Error(Failure)`), `ConnectionView` (`NoDesktop`, `Idle`, `Connecting`, `Reconnecting`, `Connected{endpoint,fingerprint}`, `Revoked`), `PairingView` (`Idle`, `Connecting`, `AwaitingNonce`, `AwaitingApproval{code}`, `Confirming{code}`, `AwaitingFinal`).

`PhoneCore::handle(now,event)` bumps snapshot version, runs `sweep`, applies event, then `reconcile` (`crates/state/src/phone.rs:673-889`). `next_deadline()` covers connect/reconnect/hardware/pairing/RPC deadlines and stream backoff timers (`crates/state/src/phone.rs:1084-1120`).

### 4.7 Connection lifecycle, reconnect, and backoff

`ConnLifecycle` (`crates/state/src/phone.rs:143-159`): `NoDesktop`, `Idle`, `Connecting{op,endpoint,deadline,attempt}`, `Reconnecting{attempt,retry_at}`, `Connected(ActiveConn)`, `Revoked`.

- `new` starts in `Idle` if a registry selection exists, else `NoDesktop` (`crates/state/src/phone.rs:636-641`).
- `UserConnect`: no-op without selection; sets `auto_reconnect=true`, clears error, starts connecting immediately from `Idle` or `Reconnecting` (`crates/state/src/phone.rs:1438-1456`).
- `UserStart`: sets `auto_reconnect=true`, stores `AudioIntent::Active`, clears audio failures/backoff/latched errors, begins apply on connected session or starts connecting from idle/reconnecting (`crates/state/src/phone.rs:1292-1333`).
- `UserStop`: stops intent, increments session generation, drops stale in-flight RPCs except stop/release, stops active streams and hardware, returns to idle/no-desktop (`crates/state/src/phone.rs:1377-1407`).
- `UserDisconnect`: sets `auto_reconnect=false`, stops intent/streams/hardware, closes connection, clears desktop-scoped state, returns `Idle`/`NoDesktop` (`crates/state/src/phone.rs:1458-1484`).
- Endpoint candidate order: discovered endpoints for selected fingerprint (reverse insertion) then verified endpoint; failed candidates are skipped until all are exhausted, then cleared (`crates/state/src/phone.rs:1239-1290`). Discovery advertisement for selected desktop while `Reconnecting` triggers immediate redial only after `DISCOVERY_REDIAL_COOLDOWN_MS = 2000` (`crates/state/src/phone.rs:20,793-810`).
- Reconnect delay: `base = min(500 << min(attempt, 5), 15000)`, plus `jitter_sample % 250`; attempt increments when scheduling (`crates/state/src/phone.rs:22-25,2003-2019`). Stream start retry on `Code::Busy`: `min(250 << min(attempt, 3), 2000)` (`crates/state/src/phone.rs:27-29,2570-2578,2607-2615`).
- `CONNECT_DEADLINE_MS = 5000` (`crates/state/src/phone.rs:17`); expired connecting marks endpoint failed, schedules reconnect, sets `ConnectTimeout` (`crates/state/src/phone.rs:1217-1227`).

Terminal vs transient connection failures (`crates/state/src/phone.rs:1950-2001`): terminal when `IdentityChanged`, `Revoked`, `ProtocolMismatch`, or `Cancelled`; terminal failures disable `auto_reconnect` and (except `Cancelled`) stop audio intent. Without selection, lifecycle goes `NoDesktop`; `Revoked` goes `Revoked`; otherwise `Idle`. Other failures schedule reconnect with backoff.

Close-code behavior on active disconnect (`crates/state/src/phone.rs:2093-2168`):

| CloseCode | Phone behavior |
| --- | --- |
| `Forgotten` | `Revoked`, `Failure::Revoked`, auto-reconnect off, intent stopped. |
| `Storage` | Idle/no-desktop, `DesktopStorageFailed`, auto-reconnect off, intent stopped. |
| `Moved` | Idle/no-desktop, `Failure::InUse{owner:None,generation}`, auto-reconnect off, intent stopped. |
| `Failed` | Idle/no-desktop, `DesktopUnavailable`, auto-reconnect off, intent stopped. |
| `Ended` | If `auto_reconnect` or active intent and selection exists, schedule reconnect; otherwise idle. |

Pairing connection failures (`Connecting` op) abort pairing with the failure instead of setting reconnect; pairing disconnect maps to `PairingFailed{Cancelled}` (`crates/state/src/phone.rs:1997-2000,2100-2106`).

### 4.8 Audio intent, hardware, and stream orchestration

- `AudioIntent` (`crates/state/src/phone.rs:44-92`) is `Stopped` or `Active{directions, config, takeover}`; directions are `MicOnly{muted}`, `PlaybackOnly`, `Duplex{muted}`. `mic_wanted` is true for mic/duplex even when muted; `mic_effective` requires unmuted; `playback_effective` true for playback/duplex. `AudioPathPrefs` carries input/source/output ids and `raw_supported` (`crates/state/src/phone.rs:31-42`).
- `HardwareAudioState` (`crates/state/src/phone.rs:161-180`): `Closed`, `Opening{op,want_mic,want_playback,path,deadline}`, `Open{has_mic,has_playback,path}`, `Closing{op,deadline}`. Open timeout 2000 ms (`AUDIO_OPEN_TIMEOUT_MS`, `crates/state/src/phone.rs:16`).
- Apply stages (`IntentStage`, `crates/state/src/phone.rs:513-519`): `Synced` → `Handshaking` (send `GetState` + `GetOwnership`) → `Acquiring` (`Acquire` with optional takeover generation) → `StartingStreams`. `advance_apply` only acquires when intent wants mic or playback; if already owner it goes directly to `StartingStreams` (`crates/state/src/phone.rs:1566-1620`).
- `ensure_streams_started` opens audio when hardware closed and owner, or stops/restarts when desired directions/path differ; on open success `send_starts` allocates next epoch `checked_add(1)` for each effective direction and sends `Start` (`crates/state/src/phone.rs:1696-1787,1819-1874`). Epoch exhaustion closes connection, resets desktop state, sets `EpochExhausted`, schedules reconnect (`crates/state/src/phone.rs:1789-1817`).
- `DirectionView` logic (`crates/state/src/phone.rs:951-1001`): stopped if not wanted/effective; `Error` for audio fault/unavailable; `Running` only when connected, hardware open for direction, and stream epoch running; `Starting` while opening or starting; `ComputerRefused` surfaces error.
- `reconcile` (`crates/state/src/phone.rs:1622-1694`) releases ownership when intent inactive, clears direction audio failures/errors for unwanted directions, and closes/reopens hardware if excess/missing/path changes.
- Push handling (`crates/state/src/phone.rs:2395-2480`): `DesktopRoutes` updates desktop routes; if `mic_available == Some(false)` marks mic `BlockedRoute`, `true` unblocks and clears `RouteConflict`; revision only advances if incoming revision greater. `Status` adoption updates revision and stream running/idle state, preserving `BlockedRoute`/`LatchedError`/backoff on non-advancing revision. `Ownership` adopts newer generation (or same generation for non-strict pushes) and resets stream desktop state if lost.

### 4.9 Phone pairing states and contracts

`PairingClientState` (`crates/state/src/phone.rs:216-271`): `Idle`, `Connecting{op,endpoint,deadline,id,phone_name,desktop_name,trust,phone_nonce}`, `AwaitingNonce{conn,req,id,commitment,phone_nonce,trust,desktop_name,endpoint,desktop_cert,deadline}`, `AwaitingApproval{conn,req,id,code,trusted_qr,desktop_cert,desktop_name,endpoint,deadline}`, `Confirming{...code...}`, `AwaitingFinal{conn,req,id,desktop_cert,desktop_name,endpoint,deadline}`.

- `UserPair` rejects zero nonce with `PairingFailed{Cancelled}`, ignores if pairing not idle, otherwise clears forgotten set, creates op, sets `Connecting` with 5 s deadline, emits `OpenConnection` with `ConnectTls::Provisional` (`crates/state/src/phone.rs:758-789`).
- `pairing_connected` verifies expected fingerprint if present; sends `PairRequest` with commitment, name, optional token; enters `AwaitingNonce` with 10 s deadline (`crates/state/src/phone.rs:2253-2303`).
- On `PairNonce`, phone computes SAS code using phone cert, desktop cert, phone nonce, server nonce; sends `PairReveal{phone_nonce}`; enters `AwaitingApproval` with `trusted_qr` and 60 s deadline (`crates/state/src/phone.rs:2753-2786`).
- On `PairAwaitingConfirm`: if `trusted_qr`, immediately sends `PairConfirm{accepted:true}` and enters `AwaitingFinal`; otherwise enters `Confirming` waiting for UI `UserPairConfirm`. `UserPairConfirm` sends confirm and enters `AwaitingFinal`; declined still sends `accepted:false` (`crates/state/src/phone.rs:2305-2330,2787-2834`).
- `PairFinal{Committed}` on `AwaitingFinal` saves desktop (rejecting forgotten fingerprint or unreachable endpoint), persists registry, sets connected + auto_reconnect, resets session state, sends `Capabilities` (`crates/state/src/phone.rs:2644-2706`). Non-committed outcomes abort pairing with `PairingFailed{outcome}` (`crates/state/src/phone.rs:2835-2860`). Pairing timeout aborts with `PairingTimedOut` (`crates/state/src/phone.rs:1205-1215`).

### 4.10 Phone events and effects contracts

`PhoneEvent` variants (`crates/state/src/phone.rs:333-428`):

| Event | Contract |
| --- | --- |
| `UserStart{takeover,mic,muted,playback,config}` | Start active intent (or stop if both false); resets failures/backoff and drives apply/connect. |
| `UserStop` | Stop intent, streams, hardware; bump session generation. |
| `UserSetMuted{muted}` | Mutates mute in mic/duplex intent; unmuting clears mic backoff/error and reapplies. |
| `UserConnect` | Force dial selected desktop; no-op if none selected. |
| `UserDisconnect` | Stop auto-reconnect, close active connection, reset desktop state. |
| `UserCancelPair` | Abort pairing and close pairing connection. |
| `UserSelectDesktop{fingerprint}` | Select registry desktop, persist, close old connection, restart connect if auto/intent active. |
| `UserForgetDesktop{fingerprint}` | Remove saved desktop and persist; if selected, stop session and disconnect. |
| `UserApplyRoute{route}` | If connected, send `ApplyRoute` using current revision; no optimistic local route mutation. |
| `UserApplyVoice{voice}` | If connected, send `ApplyVoice` using current revision; no optimistic local voice mutation. |
| `UserRefreshRoutes` | If connected, send `Capabilities`. |
| `UserPair{...}` | Begin provisional pairing connection and SAS flow. |
| `UserPairConfirm{accepted}` | Send `PairConfirm` while in `Confirming`. |
| `DiscoveryAdvert{fingerprint,endpoint}` | Record discovered endpoint; may trigger redial when selected and reconnecting after cooldown. |
| `Connected` / `HandoffConnected` | Validate dial op and certificate; promote connection, record verified endpoint, reset desktop state, send initial probes. |
| `Disconnected{conn,code}` | Handle pairing disconnect or active close code. |
| `AudioFault{direction}` | Mark direction fault, set `AudioFault`, close hardware. |
| `AudioDeviceChanged` | Clear audio failures/errors and close hardware to reopen. |
| `RegistryPersistFailed/Persisted{seq}` | Set/clear `LocalStorageFailed` only for current persist sequence. |
| `HandoffFailed/ConnectionFailed{op,failure}` | Handle pairing connect failure or terminal/transient connection failure. |
| `RpcReply{conn,record}` | Route pairing/server record replies/pushes and session replies/pushes. |
| `AudioOpened{op,has_mic,has_playback}` | Finalize opening hardware, mark missing directions failed, or close if intent inactive. |
| `AudioOpenFailed{op,failure}` | Mark wanted directions failed, store failure, hardware closed. |
| `AudioClosed{op}` | Finalize closing hardware. |
| `DeadlineReached` | Sweep-only event. |

`PhoneEffect` variants (`crates/state/src/phone.rs:430-460`): `SendWire{conn,record}`, `OpenConnection{op,endpoint,tls}`, `CloseConnection{conn}`, `CancelDial{op}`, `OpenAudio{op,want_mic,want_playback,config}`, `CloseAudio{op}`, `PersistRegistry{seq,blob}`.

## 5. QUIC Transport and Signaling

### 5.1 Endpoint creation and socket behavior

- Endpoint builder supports QUIC version 1 only (`crates/core/src/transport.rs:63-76`).
- UDP sockets are created via `socket2`: IPv6 sockets set `only_v6(false)`; binding an IPv6 wildcard that fails falls back to an IPv4 wildcard on the same port (`crates/core/src/transport.rs:78-109`).
- On Linux and Android the media socket sets DSCP Expedited Forwarding (46) through `IP_TOS`/IPv6 `IPV6_TCLASS`; failure is ignored (`crates/core/src/transport.rs:111-134`).
- Endpoint constructors: `server_endpoint_v3`, `client_endpoint_v3`, `client_endpoint_v3_pinned`, `client_endpoint_v3_provisional` (`crates/core/src/transport.rs:32-62`).

### 5.2 TLS configuration and certificate verifiers

- Server: TLS 1.3 with rustls ring provider, `PhoneVerifier` client certificate verifier, single server certificate, ALPN `omamic/3`, early data disabled (`crates/core/src/transport.rs:229-243`).
- Client pinned: TLS 1.3, custom `PinnedDesktopVerifier` requiring exact desktop DER match and empty chain, client certificate, ALPN `omamic/3`, early data disabled (`crates/core/src/transport.rs:313-375`).
- Client provisional: TLS 1.3, custom `ProvisionalDesktopVerifier` requiring valid single self-signed cert and expected `ServerName`, client certificate, ALPN `omamic/3` (`crates/core/src/transport.rs:246-311`).
- Certificates/keys are DER byte vectors; certificate length >4096 bytes is rejected by verifiers; peer identity chain must have exactly one certificate (`crates/core/src/transport.rs:181-207,246-278,377-386`).
- TLS 1.2 signature methods delegate to rustls ring algorithms even though only TLS 1.3 is negotiated (`crates/core/src/transport.rs:140-142,208-226,280-299,331-349`).

### 5.3 QUIC transport limits

`limits()` at `crates/core/src/transport.rs:144-160`:

| Parameter | Value |
| --- | --- |
| Max concurrent bidirectional streams | 1 |
| Max concurrent unidirectional streams | 0 |
| Datagram receive buffer | `32 * MAX_DATAGRAM` (35,200 bytes) |
| Datagram send buffer | `2 * MAX_DATAGRAM` (2,200 bytes) |
| Control stream receive window | `MAX_CONTROL + 4` |
| Connection receive window | `2 * MAX_CONTROL` |
| Connection send window | `2 * MAX_CONTROL` |
| Max idle timeout | 10 s |
| Keepalive interval | 3 s |

The transport does not use QUIC streams for media; only one bidirectional stream carries length-prefixed JSON control records (`crates/core/src/transport.rs:144-160,396-535`).

### 5.4 `Control` stream framing

- `Control::write_frame` prefixes payload with a 4-byte big-endian length, rejects payloads over `MAX_CONTROL`, enforces a 5-second write timeout, and poisons the stream on error/timeout (`crates/core/src/transport.rs:396-447`).
- `Control::read_frame` reads a 4-byte length then payload; first byte of the first record has a 5-second deadline; each in-progress record has a 5-second completion deadline; zero/oversized lengths poison the stream (`crates/core/src/transport.rs:388-535`).
- While a record is being read, a byte-chunk counter allows at most 32 accepted reads per sliding 1-second window; exceeding it poisons the stream ("control rate") (`crates/core/src/transport.rs:518-530`).
- On stream end, partial data reports `ControlError::Truncated`; empty end reports `ControlError::Closed`; protocol violations report `ControlError::Protocol` (`crates/core/src/transport.rs:13-28,498-515`).

### 5.5 `MediaSender` datagram pacing and drop accounting

- `MediaSender` maintains 8 reusable `BytesMut` slots sized to `MAX_DATAGRAM` (`crates/core/src/transport.rs:537-568`).
- `send(connection, packet)`: rejects packets larger than `min(connection.max_datagram_size(), MAX_DATAGRAM)` and increments both `dropped` and `oversized` without sending; uses a free slot when available, otherwise falls back to `send_datagram_wait` with a copied buffer (`crates/core/src/transport.rs:570-610`).
- Counters `dropped()` and `oversized()` are saturating; `note_oversized` is used by callers when codec output cannot fit (`crates/core/src/transport.rs:570-582`).
- Datagrams are unreliable QUIC datagrams; ordering/retry/PLC are handled by the media receiver (`crates/core/src/transport.rs:584-610`, `crates/core/src/media/receiver.rs`).

### 5.6 Wakeup primitives

- On Linux/Android `Wake` wraps a nonblocking, close-on-exec `eventfd`; `signal` writes `u64(1)` with EINTR retry; overflow coalesces wakeups; `drain` reads the counter and treats EAGAIN/EWOULDBLOCK as success (`crates/core/src/wake.rs:1-65`).
- On other platforms `Wake` wraps `tokio::sync::Notify`; `signal` calls `notify_one` (`crates/core/src/wake.rs:67-80`).
- `WakeListener` registers the eventfd with Tokio `AsyncFd` on Linux/Android, drains and clears readiness in `wait`; elsewhere awaits `notified` (`crates/core/src/wake.rs:82-112`).

### 5.7 PCM ring buffers

- `pcm::channel()` creates an `rtrb` ring buffer with capacity 4096 `f32` samples (`crates/core/src/pcm.rs:3-12`).
- `PcmProducer::push` copies up to available slots and returns number written; `free_samples` reports space (`crates/core/src/pcm.rs:14-25`).
- `PcmConsumer::render(bytes)` writes little-endian `f32` frames into a byte buffer, zero-filling unfilled/partial trailing bytes; if producer is abandoned it clears and returns 0 with all-zero output (`crates/core/src/pcm.rs:27-49`). `clear` drains queued samples (`crates/core/src/pcm.rs:51-62`).

## 6. Audio Codec, Jitter Buffer, and Limiter

### 6.1 Opus codec configuration

Codec implementation: `crates/core/src/media/codec.rs`; stream constants in `crates/core/src/protocol.rs:29-59,164-171`.

| Property | Microphone stream | Playback stream | Source |
| --- | --- | --- | --- |
| Channels | mono (1) | stereo (2) | `crates/core/src/protocol.rs:40-45` |
| Sample rate | 48000 Hz | 48000 Hz | `crates/core/src/media/codec.rs:49-54` |
| Frame size | 480 samples (10 ms) | 480 samples (10 ms) | `crates/state/src/wire.rs:13`, `crates/core/src/protocol.rs:13` |
| Max bitrate | 80,000 bps | 192,000 bps | `crates/core/src/protocol.rs:47-52` |
| Min bitrate | 40,000 bps | 96,000 bps | `crates/core/src/protocol.rs:53-55` |
| Application | low-delay | low-delay | `crates/core/src/media/codec.rs:49-54` |
| VBR / constrained | enabled / enabled | enabled / enabled | `crates/core/src/media/codec.rs:58-59` |
| DTX | disabled | disabled | `crates/core/src/media/codec.rs:60` |
| Encoder complexity | 7 | 7 | `crates/core/src/media/codec.rs:61` |
| Decoder complexity (deep PLC) | 5 | 5 | `crates/core/src/media/codec.rs:5,167-169` |

- Backend crate: `opusic-c` with `dred` feature (`Cargo.toml:29`). No explicit SILK/CELT mode switch is configured; `Application::LowDelay` is the only Opus application setting (`crates/core/src/media/codec.rs:49-54`). PLC is performed by decoding an empty packet (`crates/core/src/media/codec.rs:43-48`).
- Congestion adaptation (`Encoder::adapt`): if send failed and >1 s elapsed, multiply bitrate by 4/5 down to min; if send succeeded and >10 s elapsed, multiply by 5/4 up to max (`crates/core/src/media/codec.rs:73-101`).
- Minimum encoded frame size check: `HEADER + bitrate / 800` bytes (`crates/core/src/media/codec.rs:103-109`).
- `encode(pcm, packet, path_limit)` requires PCM length `FRAME * channels`; writes header and Opus payload within `min(packet.len(), path_limit, MAX_DATAGRAM)`; appends previous frame redundancy if it fits; updates sequence by wrapping add and timestamp by `FRAME` (`crates/core/src/media/codec.rs:111-153`).
- Decoder enforces output buffer length `FRAME * channels` and packet sample count equal to `FRAME` when nonempty; empty packet produces PLC output (`crates/core/src/media/codec.rs:156-200`).

### 6.2 Jitter buffer and playout receiver

Receiver constants (`crates/core/src/media/receiver.rs:10-31`):

| Constant | Value |
| --- | --- |
| `CHUNK` | `FRAME / 4` = 120 samples |
| `SLOTS` | 32 sequence slots |
| Initial delay | 12 ms |
| Margin | 3 ms |
| Rescue headroom | 1 frame (10 ms) |
| Evaluation window | 2.0 s |
| Speed stretch | 0.005 (0.5%) |
| Skip-surplus threshold | 40 ms |
| Stall threshold | 250 ms |
| Fade-after | 30 ms |
| Max delay | 120 ms |
| Burst grow / headroom grow / shrink | 15 ms / 15 ms / 10 ms per event |
| Headroom max | 100 ms |
| Fade frames | `0.040 * RATE` = 1920 samples |

- `Receiver::try_new` builds an Opus `Decoder`; `with_decoder` allows custom decoder, builds a sinc ASRC (`rubato` async sinc, 128 taps, BlackmanHarris2, oversampling 256, linear interpolation) with chunk size `CHUNK` and stream channel count (`crates/core/src/media/receiver.rs:203-238`).
- `Receiver::push(packet, arrival_in)`: rejects non-finite arrival; parses header and redundant payload; clamps arrival to nondecreasing `last_seen_arrival`; creates an active stream anchor on first packet; handles priming/streaming/fading/stalled states with duplicate, late, out-of-window, and timestamp-discontinuity checks (`crates/core/src/media/receiver.rs:340-557`).
- Sequence/order rules: duplicates ignored; late packets (`distance < 0`) increment `late`; sequence jumps ≥32 slots reset the active stream with reset count; timestamp must equal expected stream timestamp for the sequence; redundant previous frame is inserted at `seq-1` when within window and can move priming's earliest sequence back (`crates/core/src/media/receiver.rs:340-392,394-557`).
- Clock rate estimation: over arrival deltas ≥10 s with positive timestamp delta, measured rate in 0.998–1.002 updates `active.rate` with 0.25 smoothing; anchor refreshes after ≥60 s even if out of range (`crates/core/src/media/receiver.rs:371-391`).
- Playout state machine: `Priming` holds output silent until deadline, then enters `Streaming`; `Fading` emits concealed frames with cosine fade to zero and then `Stalled`; `Stalled` emits silence until a newer packet arrives with valid timestamp and within 32 slots, then resumes `Streaming` and bumps generation (`crates/core/src/media/receiver.rs:68-90,444-473,760-808,810-887`).
- Adaptive target delay: `evaluate` runs every 2 s window; `slack = min(window_min, previous_min)`; floor is render quantum + margin + rescue headroom + dynamic headroom; computes surplus/clamped adjustment (±1 frame); clean windows shrink dynamic headroom after two clean windows (`crates/core/src/media/receiver.rs:559-614`).
- `decode_next`: decodes present slot or uses `decode_plc`; counts concealed frames; sanitizes every sample pre-ASRC; updates pacing `delay = (delay + 0.05*(slack-delay)).clamp(0, MAX_DELAY)`; grows delay/headroom on squeeze/severe conditions (`crates/core/src/media/receiver.rs:616-808`).
- `render(now, out)`: requires `out.len() == CHUNK * channels`; non-finite time returns silence; advances monotonic now; priming/stalled gates emit silence; stall condition >250 ms since last arrival transitions to stalled and bumps generation; >30 ms since last arrival in streaming transitions to fading with 1920-sample fade; computes resample ratio (0.991 when surplus >40 ms, ±0.005 stretch otherwise, clamped 0.991..1.01) and drives ASRC; loops decode until enough input frames; on internal overrun/ASRC errors resets stream and returns silence; applies output limiter to every output sample (`crates/core/src/media/receiver.rs:810-972`).
- Observability: `buffer_ms`, `queued_frames`, `resets`, `late_packets`, `concealed_frames`, `generation`; `set_render_quantum` tracks recent render callbacks and adjusts priming deadline/render quantum (`crates/core/src/media/receiver.rs:230-320`).
- Reset: `reset_stream(count_reset)` clears active stream, resets decoder/ASRC/limiter, increments generation; `clear` also resets quantum/history/rendering size (`crates/core/src/media/receiver.rs:321-338`).

### 6.3 Output limiter and sample safety

`crates/core/src/media/limiter.rs:1-32`:

- `PRE_ASRC_CLAMP = 4.0`: `sanitize_sample` replaces non-finite samples with 0.0 and clamps finite samples to [-4, 4] before ASRC.
- `KNEE = 0.95`, `CEILING = 1.0`: `OutputLimiter::process` passes samples with |x| ≤ 0.95 unchanged; above the knee applies `0.95 + 0.05 * tanh((|x|-0.95)/0.05)`, clamps to 1.0, preserves sign; non-finite input becomes 0. `reset` is a stateless no-op.

## 7. Desktop Single-Owner Concurrency Architecture

### 7.1 Engine thread and coordinator actor

- The desktop service runs its networking/coordinator runtime on a dedicated thread named `omamic-engine` with a current-thread Tokio runtime (`crates/desktop/src/server.rs:1660-1691`). The audio backend (PipeWire/PulseAudio/WASAPI) owns its own event loop/thread and starts this engine thread through `server::start`.
- `coordinator::spawn_with_shutdown` creates an unbounded FIFO input channel for `CoordinatorInput`, takes the UI command receiver, and spawns a single task owning `State` and `DesktopCore` (`crates/desktop/src/coordinator.rs:253-297`).
- The coordinator loop uses `tokio::select!` with `biased` priority: shutdown watch, UI commands, next state deadline, input channel (`crates/desktop/src/coordinator.rs:798-839`). Thus one input is processed at a time; all `DesktopEvent` application and effect dispatch occur synchronously on this task.
- No other task owns `DesktopCore`. Connection readers, persistence writer, worker builders, approval prompts, device watchers and route commands communicate with the coordinator only by sending `CoordinatorInput` or `UiCommand` values.

### 7.2 Synchronous FIFO dispatch of pump commands

- `State::dispatch` iterates effects from `DesktopCore::handle` in order (`crates/desktop/src/coordinator.rs:388-565`). Pump-related effects (`SpawnVoiceWorker`, `PrepareVoiceWorker`, `ConfigureVoiceWorker`, `RetireVoiceWorker`, `SwapVoiceWorker`, `StartMicStream`, `StopMicStream`, `StartPlaybackStream`, `StopPlaybackStream`) call runtime methods that enqueue commands on a single `mpsc::UnboundedSender<MediaPumpCmd>`; `MediaPumpHandle::send`/server helpers do not perform detached state mutation on the pump loop.
- `MediaPumpHandle::spawn` creates one task running `Pump::run` and owns the only `MediaPumpCmd` receiver (`crates/desktop/src/media_pump.rs:130-141,375-442`). The command channel is FIFO; every state transition of the receiver/encoder/voice worker/capture route is executed inside that task.
- Effects that must not block the coordinator (worker build, route opening, approval prompt, hardware release) spawn tasks that send completion `DesktopEvent`s back into the coordinator input channel. Stale completions are matched by `OpId`/`session_op` and discarded or retired.

### 7.3 `MediaPump` ownership

`Pump` fields (`crates/desktop/src/media_pump.rs:235-264`) are the sole owners of:

- `receiver: Option<Receiver>` for the phone microphone stream (decoded to desktop PCM),
- `voice: Option<Worker>` and `voice_op: Option<OpId>`,
- `encoder: Option<Encoder>` for desktop playback capture,
- `capture: Option<CaptureRoute>` and its ring consumer/fault flag/resolved watch,
- `mic: Option<PcmProducer>`, `demand: Option<rtrb::Consumer<Demand>>`, `wake`, `reset`,
- `sender: MediaSender`, packet buffer, `mic_block`, `captured` accumulation buffer and generation counters.

`MediaPumpCmd` variants (`crates/desktop/src/media_pump.rs:77-114`): `StartMic{gen,epoch,worker_op,worker,reply}`, `StopMic{gen}`, `StartPlayback{gen,epoch,reply}`, `StopPlayback{gen}`, `InstallVoiceWorker{op,worker}`, `ConfigureVoiceWorker{op,voice}`, `RetireVoiceWorker{op}`, `SnapshotVoiceWarmState{reply}`, `SetCaptureRoute(Option<CaptureRoute>)`, `Shutdown{ack}`.

- `StartMic` rejects stale generations or closed reply; constructs `Receiver::try_new` on `spawn_blocking`; on success atomically (within the pump task, without yielding to another command) installs the new receiver, installs the worker with `transition_from(&old_voice)`, retires the old worker off-thread, sets `voice_op`, triggers a pulse reset, and calls `sync_voice_runtime` (`crates/desktop/src/media_pump.rs:446-500`). Failure retires the worker and replies `Code::Busy`.
- `StopMic` with a newer generation drops receiver off-thread, clears mic block/demand, resets pulse output, and syncs runtime (`crates/desktop/src/media_pump.rs:501-513`). `StartPlayback` requires a capture route (else `RouteConflict`), builds encoder off-thread, checks reply/capture validity, swaps encoder, resets captured frame count and signals wake (`crates/desktop/src/media_pump.rs:514-564`). `StopPlayback` drops encoder off-thread and clears captured frames (`crates/desktop/src/media_pump.rs:565-574`).
- `InstallVoiceWorker` rejects ops older than current, otherwise swaps worker with `transition_from` and retires old off-thread (`crates/desktop/src/media_pump.rs:575-597`). `ConfigureVoiceWorker` applies only if `voice_op` matches; `RetireVoiceWorker` clears only matching op; `SnapshotVoiceWarmState` returns cloned history/level from current worker (`crates/desktop/src/media_pump.rs:598-620`).
- `Pump::sync_voice_runtime` is the sole emitter of `CoordinatorInput::VoiceRuntimeChanged`: it emits runtime from the worker only when a receiver exists; otherwise `Off`; it deduplicates by `(worker_op, runtime)` and includes `session_op` (`crates/desktop/src/media_pump.rs:351-366`).
- Audio loop (`crates/desktop/src/media_pump.rs:375-442`): biased select over pump commands, incoming media datagrams (only when receiver present), wake listener, and capture resolved-watch changes (only when encoder present). Capture route fault sets capture/encoder none and sends `PumpFault::CaptureFault`; wake failure sends `PumpFault::WakeListener`.
- Datagram push is ignored when no receiver or when no mic demand arrived in the last 150 ms; receiver generation change clears mic block, resets pulse, resets voice worker, and syncs runtime (`crates/desktop/src/media_pump.rs:637-661`).
- Mic rendering (`fill_demand`/`fill_mic`, `crates/desktop/src/media_pump.rs:668-794`): demand older than 40 ms or flagged reset clears receiver/mic block/voice; render quantum is adapted; receiver render failures substitute silence and clear; generation changes reset voice; voice processing is awaited in-frame; muted state zeroes samples and level; output is pushed into `PcmProducer` and wake signalled.
- Playback send (`send_capture`, `crates/desktop/src/media_pump.rs:796-863`): consumes captured frames, detects gap flags and stale >40 ms backlog, accumulates 480 stereo frames, checks encoder fits datagram limit (oversized path adapts bitrate and counts drop), encodes, sends via `MediaSender`, then adapts bitrate based on send success.
- Pump `Drop` drains queued `StartMic`/`InstallVoiceWorker` workers and retires them, sets reset, retires current voice, and returns the rig to `rig_return` when armed (`crates/desktop/src/media_pump.rs:266-290`). `Shutdown` does the same synchronously, acknowledges, and returns the rig (`crates/desktop/src/media_pump.rs:393-410`).

### 7.4 `SessionAudioRig` handoff and lifetime

- `SessionAudioRig` carries mic producer, demand consumer, wake, reset flag and optional `CaptureRoute` (`crates/desktop/src/media_pump.rs:55-61`).
- The audio backend constructs one idle rig and passes it in `AudioHardware`; `LiveCoordinatorRuntime` stores it in `rig: Arc<Mutex<Option<SessionAudioRig>>>` (`crates/desktop/src/server.rs:143-155,1818-1823`). On `AcquireAudioHardware`, `attach_session_hardware` takes the idle rig, creates a return channel, and spawns `MediaPumpHandle` with the connection and session op; if rig missing, it signals fatal engine restart (`crates/desktop/src/server.rs:1473-1505`).
- On `ReleaseAudioHardware`, the runtime bumps mic/playback/route generations, clears session op, spawns `release_inner`, which resets worker registry, deactivates playback capture, takes and shuts down/aborts the pump (2 s normal timeout or forced abort), waits up to 2 s for the rig return, then stores the returned rig back or signals fatal if lost; it may restore the last committed route before emitting `AudioHardwareReleased` (`crates/desktop/src/server.rs:859-967,1507-1553`).

### 7.5 `WorkerRegistry` and zero detached pump mutation

`WorkerRegistry` fields (`crates/desktop/src/server.rs:705-710`): `session_epoch: u64`, `in_flight: BTreeSet<OpId>`, `pending: HashMap<OpId, Worker>`.

- `reset_worker_registry` increments `session_epoch`, clears `in_flight`, and drains/retires all `pending` workers off-thread (`crates/desktop/src/server.rs:753-763`).
- `begin_worker_build` records `in_flight` and captures current `session_epoch` (`crates/desktop/src/server.rs:1017-1021`). `spawn_voice_worker` builds with `Worker::try_new`; non-`None` suppression failure falls back to `Worker::bypassed` (`crates/desktop/src/server.rs:1060-1092`). `prepare_voice_worker` snapshots warm state from the pump (150 ms timeout), builds `Worker::warm` off-thread (`crates/desktop/src/server.rs:1023-1058`).
- `complete_worker_build` only accepts a result when `session_epoch` matches and `in_flight` still contains the op; accepted workers move to `pending`, stale workers are retired silently; live build failure emits `MicWorkerFailed`; stale failure is ignored (`crates/desktop/src/server.rs:765-805`).
- `configure_voice_worker` updates a `pending` worker directly if present, otherwise sends `ConfigureVoiceWorker` to the pump (`crates/desktop/src/server.rs:1362-1377`). `retire_voice_worker` removes in-flight/pending and sends retire to pump (`crates/desktop/src/server.rs:1379-1391`). `swap_voice_worker` removes pending and sends `InstallVoiceWorker`; on send failure retires it (`crates/desktop/src/server.rs:1393-1415`). `Drop for LiveCoordinatorRuntime` drains pending workers and retires them (`crates/desktop/src/server.rs:1095-1106`).

### 7.6 Hard shutdown sequence

1. `server::listen` receives stop, sets `shutting_down`, drops the mDNS publisher, aborts outputs/mic/logind/devices tasks, calls `coordinator_handle.shutdown()`, waits up to 7 s for the coordinator task (aborting it on timeout), closes QUIC endpoint with `Ended`, and waits up to 5 s for idle (`crates/desktop/src/server.rs:2090-2112`).
2. Coordinator `teardown` calls `escalate_in_flight_release_for_shutdown` (sets shutdown watch and active release force flag), closes active and closing QUIC connections with `Ended` and aborts their tasks, releases active session hardware with `force=true`, waits up to 6 s for in-flight release, retires all tracked worker ops, and flushes persistence (`crates/desktop/src/coordinator.rs:761-795`).
3. The `shutting_down` gate drops late `MicAvailabilityChanged`, `NewConnection`, and `OutputsChanged` inputs while shutting down (`crates/desktop/src/coordinator.rs:623-633`).
4. `release_inner` force path aborts the pump immediately and resets worker registry; forced release completes the returned-rig/rig-return state machine and emits `AudioHardwareReleased` (`crates/desktop/src/server.rs:859-967`).


## 8. Desktop Audio Backends

### 8.1 Backend selection and supervisor

- `audio::run` claims the state-directory lock via `server::claim`, then on Linux selects PulseAudio when `pulse::serves_audio()` is true, otherwise PipeWire; on Windows selects WASAPI; each backend runs under `supervisor::run` (`crates/desktop/src/audio/mod.rs:33-54`).
- `pulse::serves_audio` connects to the PulseAudio API and checks the reported server name does not contain `pipewire` case-insensitively (`crates/desktop/src/audio/pulse/mod.rs:208-212`).
- `AudioBackend` contract (`crates/desktop/src/audio/supervisor.rs:18-45`): `name`, `serve_once() -> ServeOutcome {CleanStop, Fatal, Restartable}`, `wait_for_retry(delay) -> bool`. `classify_serve_outcome` prioritizes fatal message, engine finish error, clean stop, then backend error as restartable.
- Supervisor (`crates/desktop/src/audio/supervisor.rs:203-231`): runs `serve_once`; clean stop returns Ok; fatal returns Err; restartable logs, resets backoff if the run lasted at least `RESET_AFTER = 30 s`, takes next backoff, waits retry; retry wait returns true if stop requested.
- Backoff (`crates/desktop/src/audio/backoff.rs:3-31`): `base_ms = 250 << min(attempt, 5)`; jitter = random 64-bit sample modulo `base_ms/4 + 1`; delay = `base_ms - base_ms/4 + jitter`. Attempts 0..5 produce ranges 188-250, 375-500, 750-1000, 1500-2000, 3000-4000, 6000-8000 ms, then stay at 6000-8000 ms.
- `mic::Control` carries `format_ready`, `reset`, callback/frame/silence counters; `mic::render` clears consumer when reset flag set, renders zeros until `format_ready`, bounds requested frames, and counts silence (`crates/desktop/src/audio/mic.rs:6-54`).

### 8.2 PipeWire backend

- Creates a PipeWire main loop, watches signals TERM/INT to stop, and exposes `AudioBackend::serve_once` (`crates/desktop/src/audio/pipewire/mod.rs:77-193`).
- `serve` loads startup settings, resolves route from CLI override or saved settings, connects to PipeWire context/core, builds capture graph, opens initial capture route if available (on failure logs RouteConflict-until-valid-route and continues), starts network engine, then opens virtual microphone (`crates/desktop/src/audio/pipewire/mod.rs:195-340`).
- Virtual microphone: `StreamBox` named `omamic.microphone`, description `omamic Microphone`, `Audio/Source`, mono, F32LE 48 kHz, node latency 512/48000, virtual, pause-on-idle; process callback renders from PCM consumer into buffer and pushes `Demand` + wake (`crates/desktop/src/audio/pipewire/mod.rs:461-591,594-624`). Format rejection or Error/Unconnected stream state sets mic fault and quits loop; not-streaming sets reset (`crates/desktop/src/audio/pipewire/mod.rs:506-555`).
- Capture graph (`crates/desktop/src/audio/pipewire/capture.rs`): tracks `Audio/Sink` nodes (max 256) excluding `omamic.`; binds metadata `metadata.name == default` and key `default.audio.sink` to parse the default sink name; publishes default only if present in current sink map; tracks graph changes via watch channel (`crates/desktop/src/audio/pipewire/capture.rs:60-155,163-238,240-268`).
- Route selection (`crates/desktop/src/audio/pipewire/capture.rs:216-226,397-418`): `Mirror{name:None}` targets follow mode and resolves current default sink; `Mirror{name:Some(name)}` requires an explicit non-omamic sink by `node.name` and sets `target.object`, `stream.capture.sink=true`, `node.autoconnect=true`, `node.dont-reconnect=true`, `node.dont-fallback=true`. Follow route uses `stream.capture.sink=true`, `node.autoconnect=true`, `node.linger=true`.
- Capture stream properties: `node.name=omamic.capture`, audio stereo FL/FR F32LE 48 kHz, latency `512/48000`, pause-on-idle; accepts only F32LE 48 kHz matching channel count; state errors/unconnected fault capture; process drains ring and signals wake (`crates/desktop/src/audio/pipewire/capture.rs:331-498,594-624`).
- Non-destructive route switch (`crates/desktop/src/audio/pipewire/mod.rs:375-442`): `CaptureOperation::Route` opens a new capture; if capture is currently active, activates new stream before swapping; on activation failure drops new capture and replies `None` leaving old capture active/installed; on success commits watch (pruning retired watch senders with no receivers) and replaces old capture. `CaptureOperation::Active` uses `ActiveSequencer` to reject stale/cancelled tickets; `Inventory` returns non-omamic sinks. `Graph::remove` faults a pinned watched sink when it disappears (`crates/desktop/src/audio/pipewire/capture.rs:141-153`).

### 8.3 PulseAudio backend

- `PulseBackend` installs SIGTERM/SIGINT handlers writing an eventfd wake; `serve` connects PulseAudio, registers stop wake, removes stale omamic modules, creates virtual microphone and capture, starts network engine, then pumps PulseAudio mainloop and command queue (`crates/desktop/src/audio/pulse/mod.rs:386-557,559-650`).
- Virtual microphone: loads `module-null-sink` `omamic.microphone_sink` (float32le, 48 kHz, mono) and `module-remap-source` `omamic.microphone` master sink monitor (mono, description `omamic Microphone`); streams PCM into the sink with role `phone`; unloads modules on drop (`crates/desktop/src/audio/pulse/mod.rs:264-385`).
- Capture (`crates/desktop/src/audio/pulse/capture.rs:64-195`): default route uses `@DEFAULT_MONITOR@` and follows default sink; explicit route resolves a non-`omamic.` sink by name and records resolved sink; F32LE 48 kHz stereo; connect record `START_CORKED | ADJUST_LATENCY`, plus `DONT_MOVE` for explicit route. State Failed/Terminated faults capture; read callback pushes samples, handles gaps, signals wake.
- Follow behavior: sink-change subscription (`crates/desktop/src/audio/pulse/mod.rs:670-690`) wakes pump; pump reads `default_sink`; on success calls `capture.follow(sink)`; on transient failure with healthy server keeps last known route; unhealthy server returns error (`crates/desktop/src/audio/pulse/mod.rs:652-668,720-740`). `follow` mutes/clears resolved if default is omamic's own sink and updates resolved watch on change (`crates/desktop/src/audio/pulse/capture.rs:197-211`).
- Non-destructive route switch (`crates/desktop/src/audio/pulse/mod.rs:768-840`): opens new capture; if current capture was active, uncorks/activates new before replacing; activation failure closes new and replies `None` leaving old intact; success prunes retired watches, replaces old, and closes old into watch. Active uses `ActiveSequencer`; inventory lists non-omamic sinks; any unhealthy server fails pump.

### 8.4 WASAPI backend

- `WasapiBackend::serve` initializes MTA, raises pro-audio priority, opens virtual microphone sink (optional) and initial capture route (optional; failure logs RouteConflict until valid route), starts engine, then runs a device worker thread and main event loop (`crates/desktop/src/audio/wasapi/mod.rs:570-708`).
- Output inventory and route selection (`crates/desktop/src/audio/wasapi/capture.rs:19-50`): enumerates Render endpoints excluding VB-CABLE devices, capped at 32 endpoints; `Mirror{name:None}` selects default render device; explicit `Mirror{name:Some(id)}` requires active device id; both require render direction and reject VB-CABLE with "cannot mirror VB-CABLE output (would create an audio feedback loop)".
- VB-CABLE detection (`crates/desktop/src/audio/wasapi/mod.rs:123-145`): looks up MMDevice node, parent device, and device service property; cable if service equals `VBAudioVACMME`.
- Virtual microphone (`MicSink`, `crates/desktop/src/audio/wasapi/mod.rs:258-293`): selects a cable Render device preferring pin description `CABLE Input`, opens float32 48 kHz stereo shared-events render stream with 200 ms buffer; if absent, warning "virtual microphone unavailable" and `mic_available=false` (`crates/desktop/src/audio/wasapi/mod.rs:605-607,980-989`).
- Capture (`crates/desktop/src/audio/wasapi/capture.rs:52-105` + loopback): opens selected render device as capture (shared events, float32 48 kHz stereo, 200 ms) and drains packets; `set_active` starts/stops/reset stream.
- Device worker thread (`crates/desktop/src/audio/wasapi/mod.rs:378-468`): subscribes to default-device/device-state/add/remove/property notifications; maintains output endpoint list watch; answers inventory, opens capture/mic sink, reports `DevicesChanged {default_render_id}` on device changes and power resume.
- Single-owner route state (`crates/desktop/src/audio/supervisor.rs:101-201`): tracks follow mode, capture id, next generation, pending route/follow generations, latest default id; `begin_route` invalidates pending follow; `maybe_begin_follow` only when follow mode, capture active, no pending route/follow, and default differs (or forced). `classify_opened` returns RouteCommand/FollowReopen/Stale.
- Route switch (`crates/desktop/src/audio/wasapi/mod.rs:756-943`): new route creates pending route; device thread opens capture; stale generations dropped; route-open failure/reply-closed or activation failure drops new capture, replies `None`, and old capture remains installed/active; on success if listening activates new capture, sends `CaptureRoute` reply to server (which installs into pump), then commits route state and may begin follow reopen. Follow reopen failure clears capture/resolved and finishes follow with `None`; next device-change/drain path may retry follow. Explicit capture drain errors deactivate/fault capture; follow drain error clears capture and requests follow reopen (`crates/desktop/src/audio/wasapi/mod.rs:956-979`).

### 8.5 RouteConflict conditions

- `MediaPump::StartPlayback` returns `RouteConflict` when no capture route is installed (`crates/desktop/src/media_pump.rs:526-529`).
- Active capture activation failure in PipeWire/PulseAudio/WASAPI causes route open to return `None` -> server sends `RouteOpened(Err(RouteConflict))`; playback start activation failure in WASAPI/server likewise returns `RouteConflict` (`crates/desktop/src/audio/pipewire/mod.rs:417-424`, `crates/desktop/src/audio/pulse/mod.rs:805-824`, `crates/desktop/src/audio/wasapi/mod.rs:861-875`, `crates/desktop/src/server.rs:1292-1334`).
- `Start(Mic)` returns `RouteConflict` when `mic_available` is false (`crates/state/src/desktop.rs:2359-2361`). Desktop route rollback failure/expiry replies `RouteConflict` to the pending caller (`crates/state/src/desktop.rs:3069-3081,3223-3252`). Phone maps a `StartMic` `RouteConflict` to `StreamSignalState::BlockedRoute` and clears it when routes report `mic_available == Some(true)` (`crates/state/src/phone.rs:2421-2436,2564-2580`).

### 8.6 Suspend/resume

- Linux `power::spawn_logind_watcher` subscribes to logind `PrepareForSleep` on the system bus, emitting `PowerEvent::Suspend/Resume` into `UiState`; if the stream ends while suspended it emits synthetic Resume; bus/interface failures retry every 5 s (`crates/desktop/src/power.rs:9-99`). Coordinator handles UI power events by stepping `DesktopEvent::PowerSuspended/PowerResumed` and refreshing discovery on resume (`crates/desktop/src/coordinator.rs:613-619`).
- `DesktopCore` on suspend tears down active streams/settings with `Busy`, resets voice runtime, pushes routes/status; on resume pushes routes/status and emits `ResumeNetworkAndAudio` (`crates/state/src/desktop.rs:1743-1750,791-796`).
- Server power-resume watch callback rebinds the QUIC endpoint to the identity bind (closing old endpoint with `Ended` and waiting up to 2 s idle, retrying once after retiring old endpoint on bind failure), refreshes the pairing URI and mDNS publisher (`crates/desktop/src/server.rs:1990-2050`). On Windows `on_power_resume` also sends `DeviceWork::PowerResume` to the WASAPI device thread, which refreshes outputs/default device (`crates/desktop/src/server.rs:1635-1640`, `crates/desktop/src/audio/wasapi/mod.rs:353-355,453-465`).


## 9. Voice DSP Pipeline

### 9.1 Processing order and exact bounds

The implemented order in `Effects::process_with` is **high-pass -> noise suppression -> 3-band EQ -> voice gate/expander -> auto-level/compressor/limiter -> final +/-1 clamp** (`crates/desktop/src/audio/voice/worker.rs:310-403`). Noise suppression is invoked through a callback between high-pass and EQ: `Pipeline` calls `noise.process(samples)` and `InlinePipeline` calls its inline noise processor (`crates/desktop/src/audio/voice/worker.rs:405-477`).

Constants and behavior:

| Stage | Parameters / behavior | Location |
| --- | --- | --- |
| Input validation | Rejects non-finite samples or `abs > 16.0` with "Invalid microphone PCM"; `Worker::process` replaces such input with silence and resets. | `crates/desktop/src/audio/voice/worker.rs:315-317,933-938` |
| High-pass | Biquad high-pass at 80 Hz; toggle crossfades `hp_mix` by `1/240` per sample; filter state reset when fully off. | `crates/desktop/src/audio/voice/worker.rs:23,150,169-175,322-341` |
| Suppression | `none`, `rnnoise`, `deep_filter_net`; see algorithms below. Level attenuation limit applies to DeepFilterNet. | `crates/desktop/src/audio/voice/suppression.rs:89-171` |
| 3-band EQ | Low shelf 200 Hz (band 0), peak 1200 Hz (band 1), high shelf 5000 Hz (band 2); each gain integer `-12..=12` dB. Coefficients interpolate to target over `settling = 2400` samples (50 ms) after change; bypassed and settling 0 resets filter state. | `crates/desktop/src/audio/voice/worker.rs:176-245,254-258,344-363`, `crates/state/src/types.rs:7-9,234-279` |
| Expander / voice gate | VAD open threshold 0.55, close threshold 0.30, hold 12 frames, floor `0.1259` (about -18 dB), release time constant 0.200 s; toggle crossfades `expander_mix` by `1/240` per sample; if RNNoise is active its VAD is reused, otherwise a separate `nnnoiseless` `DenoiseState` computes VAD from pre-suppression input. | `crates/desktop/src/audio/voice/worker.rs:30-31,112-149,364-394` |
| Auto-level | Target speech RMS -16 dBFS, gain clamp 0..18 dB; speech gain step clamped `[-0.12, +0.03]` dB/frame; non-speech downward tracking; releases toward 0 dB after 20 inactive frames (0.200 s). | `crates/desktop/src/audio/voice/worker.rs:22,34-74` |
| Compressor / limiter | Compressor threshold -10 dB, ratio 2.5, knee 6 dB, window 1/480 s, attack 1/720 s, release 1/7200 s; limiter target `0.891 / max(|x|, 0.891)` capped at 1 with release coefficient 0.0002. | `crates/desktop/src/audio/voice/worker.rs:24-29,75-110` |
| Output guard | Reject non-finite processed samples; clamp every sample to `[-1, 1]`. | `crates/desktop/src/audio/voice/worker.rs:396-401` |

Suppression settings bounds: `SuppressionLevel::Light = 9 dB`, `Balanced = 18 dB`, `Max = 100 dB`, `CustomDb(u8) = 3..=100` (`crates/state/src/types.rs:281-330,511-531`). `CustomSuppressionDb` rejects values outside 3..=100 on deserialize (`crates/state/src/types.rs:281-330`).

### 9.2 Active suppression algorithms

`ALGORITHMS` contains only (`crates/desktop/src/audio/voice/suppression.rs:50-69`):

| Algorithm | Background worker | Delay | Model requirement | Notes |
| --- | --- | --- | --- | --- |
| `None` | No (inline) | 0 | none | Noise processor is no-op; returns VAD 0. |
| `RNNoise` | No (inline) | 480 samples | compiled `nnnoiseless` | `DenoiseState::process_frame` on scaled samples; level setting is ignored. |
| `DeepFilterNet` | Yes | 1440 samples | `DeepFilterNet3_onnx.tar.gz` | `deep_filter::tract::DfTract`; requires model hop size == 480; level maps to attenuation limit; VAD computed separately by RNNoise state. |

`available_suppression()` filters algorithms whose model locator returns an existing file (`crates/desktop/src/audio/voice/suppression.rs:81-87`). Model lookup order: `OMAMIC_DATA_DIR`, executable parent `../share/omamic`, executable directory, `$XDG_DATA_HOME/omamic` or `~/.local/share/omamic` (`crates/desktop/src/audio/voice/suppression.rs:20-37`). The manifest `packaging/models.json` contains only DeepFilterNet; `omamic doctor` verifies SHA-256 against it (`crates/desktop/src/doctor/common.rs:48-100`).

**Parked/unavailable:** `Suppression::DpdfNet` exists in the low-level `omamic-core` protocol enum and in `Processor`/`DpdfNet` implementation with model file `dpdfnet_baseline.onnx` (`crates/core/src/protocol.rs:222-230`, `crates/desktop/src/audio/voice/suppression.rs:10,16-18,97,124-127`). It is **not** in `ALGORITHMS`, the state/wire `Suppression` enum has only `None`/`Rnnoise`/`DeepFilterNet` (`crates/state/src/types.rs:502-509`), the desktop maps `DpdfNet` to `None` in `state_suppression` (`crates/desktop/src/server.rs:218-225`), and `packaging/models.json` has no DPDFNet entry. It is not advertised or reachable through normal UI/state paths.

### 9.3 Live reconfiguration versus warm swap

- **In-place live configuration** (same suppression algorithm): `ApplyVoice` persists the new voice settings, then on success calls `try_commit_settings`; if mic is active it emits `DesktopEffect::ConfigureVoiceWorker {op: active_op, voice}` (`crates/state/src/desktop.rs:2874-2947,2791-2873`). `LiveCoordinatorRuntime::configure_voice_worker` applies to a pending worker if not yet installed, otherwise sends `MediaPumpCmd::ConfigureVoiceWorker`; pump calls `worker.configure(voice)` only when `voice_op` matches (`crates/desktop/src/server.rs:1362-1377`, `crates/desktop/src/media_pump.rs:598-606`). `Worker::configure` rejects a suppression algorithm change and requires worker swap (`crates/desktop/src/audio/voice/worker.rs:662-672`). For inline workers it immediately configures pipeline; for background workers settings are carried in each pending `Job` and applied in `Voice::answer`; for bypassed worker settings update for future recovery. Continuous HP/expander mix and EQ interpolation make live edits click-free.
- **Warm swap** (suppression algorithm change): `ApplyVoice` sets `PendingSettingsOp::PreparingVoice` and emits `PrepareVoiceWorker` (`crates/state/src/desktop.rs:2909-2924`). Runtime snapshots current worker warm state via `SnapshotVoiceWarmState` (150 ms timeout), builds `Worker::warm(settings, history, level)` on blocking pool, and returns `MicWorkerReady` when still current (`crates/desktop/src/server.rs:1023-1058,765-805`). Coordinator then persists settings with `needs_worker_swap=true`, and on success `try_commit_settings` emits `SwapVoiceWorker` and retires old worker; pump `InstallVoiceWorker` applies `transition_from(&old_worker)` (crossfade first 240 samples from previous last output) and retires old off-thread (`crates/state/src/desktop.rs:2632-2660,2825-2863`, `crates/desktop/src/media_pump.rs:575-597`, `crates/desktop/src/audio/voice/worker.rs:685-699`).
- **Initial worker build fallback:** `spawn_voice_worker` uses `Worker::try_new`; if it fails and suppression is not `None`, it constructs `Worker::bypassed` instead of failing (`crates/desktop/src/server.rs:1060-1092`). A failed replacement prepared for a live algorithm swap is reported via `MicWorkerFailed` and does not silently substitute another algorithm (`crates/desktop/src/server.rs:765-805`, `crates/state/src/desktop.rs:2504-2541`).
- **Automatic recovery and runtime states:** `Worker::runtime()` returns `Off` when settings disable all processing; otherwise `Recovering` when disabled with a restart task pending, `Bypassed` when disabled without restart pending, and `Active` when enabled and alive (`crates/desktop/src/audio/voice/worker.rs:673-684`). On processing error, `Worker::process` keeps dry audio, sets `disabled=true`, sets transition, and backs off; `Worker::process` retries by re-enabling live inline workers or spawning a blocking warm rebuild for background workers; successful recovery calls `apply_recovered`, which re-applies any newer live settings via `configure` and matches settings (`crates/desktop/src/audio/voice/worker.rs:933-1017`). Backoff starts at `RETRY_BASE = 2 s` and doubles per attempt up to attempt cap 4 (2, 4, 8, 16, 32 s); a stable >30 s resets retry attempt (`crates/desktop/src/audio/voice/worker.rs:590-592,989-991,1174-1178`). Bypassed worker initial retry is scheduled 2 s after construction (`crates/desktop/src/audio/voice/worker.rs:642-660`).
- **History and deadline:** worker keeps at most 20 recent 480-sample frames; background processing uses ring capacity 8 and a 20 ms frame deadline; reset clears history/level/transition and increments generation; background thread resets pipeline on generation mismatch (`crates/desktop/src/audio/voice/worker.rs:590-592,704-755,907-932`).


## 10. Desktop Persistence, CLI, Diagnostics, and Network Surface

### 10.1 CLI

`crates/desktop/src/cli.rs:3-59`; dispatched in `crates/desktop/src/main.rs:33-59`.

| Invocation | Behavior |
| --- | --- |
| `omamic [--mirror NAME\|default] [--trusted\|--untrusted]` | Run desktop service. `--mirror NAME` overrides saved route; `--mirror default` follows default output; `--trusted`/`--untrusted` override saved trusted mode for this run; conflicts/unknown flags error. `--first-run` is accepted and ignored. |
| `omamic devices` | List paired phones via running coordinator IPC or saved trust store fallback. |
| `omamic doctor` | Run platform checks and print pass/warn/fail with fixes; non-zero exit if any fail. |
| `omamic forget NAME\|ID` | Unpair one phone by name or short fingerprint ID; ambiguity error. |
| `omamic forget --all` | Unpair all phones. |
| `omamic --version`, `-V` | Print `omamic <version>`. |
| `omamic --help`, `-h` | Print help text. |

`devices`/`forget` use a per-user local endpoint when the daemon is running: Unix socket `$XDG_RUNTIME_DIR/omamic/omamic.sock` (or state directory fallback), same-UID check; Windows named pipe `\\.\pipe\omamic-<SID>` with owner check (`crates/desktop/src/devices.rs:245-303,305-510`). Without daemon they read/modify `trust.json` under the agent lock (`crates/desktop/src/devices.rs:132-187`).

Environment variables and paths:

| Variable | Use | Source |
| --- | --- | --- |
| `XDG_STATE_HOME` / `HOME` | Linux state root: `$XDG_STATE_HOME/omamic` or `$HOME/.local/state/omamic`; blank/relative values ignored. | `crates/desktop/src/platform.rs:7-28` |
| `LOCALAPPDATA` | Windows state root: `%LOCALAPPDATA%\omamic`. | `crates/desktop/src/platform.rs:7-14` |
| `XDG_RUNTIME_DIR` | Linux socket directory `$XDG_RUNTIME_DIR/omamic/omamic.sock`. | `crates/desktop/src/devices.rs:245-253` |
| `XDG_DATA_HOME` / `HOME` | Fallback model lookup `$XDG_DATA_HOME/omamic` or `$HOME/.local/share/omamic`. | `crates/desktop/src/audio/voice/suppression.rs:20-37` |
| `OMAMIC_DATA_DIR` | First model lookup directory. | `crates/desktop/src/audio/voice/suppression.rs:28` |
| `OMAMIC_LOG=debug` | Enable debug logs (otherwise suppressed). | `crates/desktop/src/log.rs:20-28` |
| `OMAMIC_DISABLE_DISCOVERY` | Any value disables mDNS publisher. | `crates/desktop/src/discovery.rs:24-27` |
| `JOURNAL_STREAM` | systemd journal stream identity; if matching stderr device/inode, log with priority prefixes instead of timestamps. | `crates/desktop/src/log.rs:32-56` |
| `HOSTNAME`, `COMPUTERNAME` | Computer display/name fallback before `/proc/sys/kernel/hostname` or `omamic computer`. | `crates/desktop/src/server.rs:30-38` |
| `OMAMIC_REQUIRE_AUDIO_TESTS`, `CI` | Test-only: make missing audio binaries a route-test failure. | `crates/desktop/tests/routes.rs:159-175` |
| `OMAMIC_AUDIT_DIR`, `OMAMIC_AUDIT_SCENARIO` | Test-only ignored voice audit output selection. | `crates/desktop/src/audio/voice/audit.rs:80-92` |

Logging: stderr, journald priority format when `JOURNAL_STREAM` matches stderr inode, otherwise timestamped UTC when stderr is not a TTY, else plain `omamic: ...` (`crates/desktop/src/log.rs:51-97`). `omamicw` redirects child stderr to `%LOCALAPPDATA%\omamic\omamic.log`; rotates log above 1 MiB to `omamic.old.log` or falls back to `omamic.fallback.log` (`crates/desktop/src/bin/omamicw.rs:3-47`).

### 10.2 Diagnostics (`omamic doctor`)

- Linux checks (`crates/desktop/src/doctor/linux.rs:15-252`): systemd user service installed/active or foreground warning; `pactl info` server reachable and `pactl list sources` contains description `omamic Microphone` (fail if daemon running and missing); model checksums from `packaging/models.json` (warn if missing/only RNNoise, fail if corrupt); active firewall among ufw/firewalld/nftables for UDP 47165 with specific fix commands; mDNS availability via avahi or bind UDP 5353. Exit failure if any check fails.
- Windows checks (`crates/desktop/src/doctor/windows.rs:53-312`): agent pipe running; sign-in autostart from HKCU Run; VB-CABLE virtual microphone presence; Windows microphone privacy consent registry; model checksums; firewall rule `omamic (UDP 47165)` via `netsh`; active network profile public/private warning. Exit failure if any check fails.
- Other platforms print a warning that doctor only diagnoses Linux and Windows and return success (`crates/desktop/src/doctor/mod.rs:10-25`).
- Model manifest check reads `packaging/models.json`, verifies each file's SHA-256; missing warns "only RNNoise is available", corrupt fails (`crates/desktop/src/doctor/common.rs:48-100`).

### 10.3 On-disk state and durability

State root: `$XDG_STATE_HOME/omamic` or `$HOME/.local/state/omamic` on Linux; `%LOCALAPPDATA%\omamic` on Windows (`crates/desktop/src/platform.rs:7-14`). Directory created with 0700 on Unix; files opened/created with 0600 (`crates/desktop/src/platform.rs:89-120`).

| File | Contents / rules | Source |
| --- | --- | --- |
| `identity.json` | JSON `{certificate: byte[], private_key: byte[], bind: "addr:port"}`; self-signed `omamic.local` generated on missing; must be private regular file and <=64 KiB stored / <=32 KiB JSON; Windows DPAPI-protected; corrupt/non-private fails startup; default bind `[::]:47165`. | `crates/desktop/src/identity.rs:10-98`, `crates/desktop/src/platform.rs:186-252` |
| `trust.json` | `{"phones":[{certificate, name, last_seen}]}` bounded 16, unique cert/fingerprint; max 64 KiB; parse/read error **fails closed** (engine refuses to listen); missing = empty. | `crates/state/src/trust.rs:135-181`, `crates/desktop/src/persistence.rs:89-96`, `crates/desktop/src/server.rs:1779-1784` |
| `settings.json` | `PersistedSettings` fields revision/route/label/voice/saved_trusted/check_updates; max 16 KiB; corrupt/unreadable quarantined to `.json.corrupt.<nanos>` and defaults used. | `crates/state/src/types.rs:470-491`, `crates/desktop/src/persistence.rs:9,63-87,123-134` |
| `agent.lock` | Single-instance lock held by `Claim`; `try_lock` failure means already running. | `crates/desktop/src/identity.rs:55-67`, `crates/desktop/src/server.rs:157-180` |
| `welcomed` | Empty Linux marker written after first-run desktop welcome notification succeeds; prevents repeat. | `crates/desktop/src/notification.rs:3-33` |
| `last_update_check` | Unix seconds of last successful Windows update check; 24 h gate. | `crates/desktop/src/update_check.rs:108-116` |
| `omamic.log`, `omamic.old.log`, `omamic.fallback.log` | Windows `omamicw` child stderr logs/rotation. | `crates/desktop/src/bin/omamicw.rs:27-47` |

Atomic writes: `platform::write_atomic` creates a randomized `.new` temp with private options, writes all, `sync_all`, then renames (Unix) or `MoveFileExW` with replace+write-through (Windows); removes temp on failure; `sync_parent` syncs directory on Unix (`crates/desktop/src/platform.rs:121-176`). Settings/trust persistence actor serializes writes on its own FIFO channel; write failure before rename reports `Busy`, sync failure after replace reports `Busy` then `StorageDurabilityUncertain` (`crates/desktop/src/persistence.rs:136-267`).

### 10.4 Network surface and outbound inventory

| Direction / component | Protocol / endpoint | Trigger / behavior | Source |
| --- | --- | --- | --- |
| Desktop listener | QUIC UDP `identity.bind` (default `[::]:47165`) | Accepts phone connections; max 16 connection handles; handshake first record 5 s deadline. | `crates/desktop/src/identity.rs:91`, `crates/desktop/src/server.rs:1793-1796,2072-2088`, `crates/desktop/src/coordinator.rs:651-681,893-925` |
| Desktop mDNS | UDP 5353 multicast `_omamic._udp.local.` | Advertises service with TXT `v=3`, `id=<fingerprint>`; can be disabled with `OMAMIC_DISABLE_DISCOVERY`; refreshed on QR/discovery/power resume. | `crates/desktop/src/discovery.rs:5-49`, `crates/desktop/src/server.rs:1806,2051-2065` |
| Desktop LAN IP probe | UDP connect to `1.1.1.1:80` | `detect_lan_ipv4` binds ephemeral UDP, connects a route to choose advertised LAN IPv4, returns local addr or loopback; no application payload is written. | `crates/desktop/src/server.rs:40-49` |
| Windows update check | HTTPS GET `https://api.github.com/repos/M4Marvin/omamic/releases/latest` | Release builds only (`debug_assertions` off), when persisted `check_updates` true (default true); only on Windows; at most once per 24 h after successful check; WinHTTP default proxy, 5 s phases, max 256 KiB response; parses stable non-draft/non-prerelease newer semver; shows version only (no automatic download); fallback release URL `https://github.com/M4Marvin/omamic/releases/latest`. | `crates/desktop/src/update_check.rs:12-17,58-78,104-243`, `crates/state/src/types.rs:470-490` |
| Local IPC | Unix socket / Windows named pipe | CLI `devices`/`forget` control; per-UID/SID restricted; no external network. | `crates/desktop/src/devices.rs:245-510` |
| System/session bus | D-Bus session/system | Linux notifications, login1 PrepareForSleep, RealtimeKit thread priority; local only. | `crates/desktop/src/notification.rs:36-67`, `crates/desktop/src/approval.rs:111-202`, `crates/desktop/src/power.rs:42-99`, `crates/desktop/src/platform.rs:30-55` |
| Build-time model fetch | HTTPS raw GitHub URL | Not runtime; `packaging/fetch-model.sh` downloads manifest model and verifies SHA-256. | `packaging/fetch-model.sh:11-40`, `packaging/models.json:1-8` |

Windows update check is the only automatic off-device HTTP request in desktop runtime code; it is compiled only for `windows` or test (`crates/desktop/src/update_check.rs:1-17`).


## 11. Phone Native Engine (`omamic-phone`)

### 11.1 Threading and runtime model

- `PhoneEngine::new` validates/loads or generates the `PhoneRegistry`, persists a fresh registry via the `RegistryStorage` callback, creates `PhoneCore` plus shared audio/published state, and spawns a dedicated thread named `omamic-phone` running a current-thread Tokio runtime with `enable_all()` (`crates/phone/src/engine.rs:607-707`). The thread installs panic logging and raises priority (`crates/phone/src/android/mod.rs:151-193`), runs `run_loop`, and shuts down the runtime with a 5 s timeout after closing (`crates/phone/src/engine.rs:663-691`).
- The engine loop always owns `PhoneCore`; `run_loop` selects shutdown notify, next `PhoneCore` deadline, `Cmd` channel, and `PhoneEvent` channel in biased order; all protocol/audio state transitions execute on this single task (`crates/phone/src/engine.rs:1521-1613`). Deferred events are drained after each event.
- Each QUIC connection is served by its own Tokio task spawned on that runtime (`serve_connection`, `crates/phone/src/engine.rs:1349-1506`). It uses `Control` framing, forwards server records as `PhoneEvent::RpcReply`, forwards datagrams to the audio actor only when the connection is the active one, and sends `Closed`/`Cancelled` events through `ConnGuard` (`crates/phone/src/engine.rs:1253-1325,1440-1505`).
- Registry persistence runs on a separate spawned task fed by an unbounded `(seq, blob)` channel; storage `save` runs on `spawn_blocking`; results post `RegistryPersisted`/`RegistryPersistFailed` back to `PhoneCore` (`crates/phone/src/engine.rs:1535-1550`).
- The Oboe audio actor is a Tokio task (`OboeHandle::spawn_with_controls`) inside the same runtime (`crates/phone/src/oboe_actor.rs:606-721`). It owns audio backend setup/destruction (via `spawn_blocking` for open/drop), a 5 ms tick, the playback datagram receiver, mic encoding, and `PhoneEvent` reporting.

### 11.2 UniFFI / C ABI boundary

UniFFI setup: `uniffi::setup_scaffolding!()` (`crates/phone/src/lib.rs:25`); Kotlin package `audio.omamic.native`, immutable records, Android mode (`crates/phone/uniffi.toml:1-4`).

Exported free functions:

| Function | Contract | Source |
| --- | --- | --- |
| `protocol_version() -> u8` | Returns `3`. | `crates/phone/src/lib.rs:33-36` |
| `default_port() -> u16` | Returns `47165`. | `crates/phone/src/lib.rs:38-41` |
| `mdns_host(fingerprint) -> Option<String>` | Returns `omamic-<first 16 hex>.local` or `None` if too short. | `crates/phone/src/lib.rs:43-46` |
| `parse_pairing_uri(raw) -> Option<PairingTarget>` | Validates pairing URI; fields ip/port/endpoint/fingerprint/name/token. | `crates/phone/src/lib.rs:48-69` |
| `manual_endpoint(input) -> Option<SocketAddr>` | IPv4 optional `:port` parsing, default 47165, port >=1024, rejects unreachable. | `crates/phone/src/lib.rs:71-108` |
| `is_capture_source(source: i32) -> bool` | Allowed source IDs `{0,1,5,6,7,9,10}`. | `crates/phone/src/engine.rs:134-137` |
| `changes_audio_path(current, next) -> bool` | True when mic/playback/source/input/output/raw_supported differ (muted/gain/takeover excluded). | `crates/phone/src/engine.rs:139-147` |
| `prefer_endpoints(endpoints, subnets) -> Vec<String>` | Stable sort putting endpoints in provided subnets first, then dedupe. | `crates/phone/src/helpers.rs:101-113` |
| `classify_link(subnets, endpoint) -> Link` | `None` if no subnets (null), `Wifi` if empty, `Usb` if endpoint in a subnet, else `Tethered`. | `crates/phone/src/helpers.rs:115-127` |
| `voice_from_settings`, `voice_to_settings`, `voice_rebase`, `voice_apply_edit` | Voice draft/clamp/rebase/edit helpers; EQ clamps -12..12, level clamps 3..100, EQ band `%3`. | `crates/phone/src/helpers.rs:197-319` |

Exported object `PhoneEngine` (`#[uniffi::export]`, `crates/phone/src/engine.rs:604-908`) methods:

| Method | Behavior / precondition |
| --- | --- |
| `new(stored_registry: Option<Vec<u8>>, storage: Box<dyn RegistryStorage>) -> Arc<PhoneEngine>` | Constructor; if stored JSON is absent/invalid creates fresh self-signed identity and saves via callback; returns `Failure::Internal` on generation/random/thread errors, propagates callback failure. |
| `snapshot() -> PhoneStateSnapshot` | Current projected snapshot with live telemetry refresh. |
| `next_snapshot(seen_version: u64) -> Result<PhoneStateSnapshot, Failure>` | Blocks on Condvar until version > seen; returns `EngineClosed` after close. |
| `microphone_level() -> f32`, `capture_drops() -> u64` | Direct shared atomic reads. |
| `connect()` | Enqueue `Cmd::Connect` -> `UserConnect` (no-op without selected desktop). |
| `disconnect()` | Silences immediately, bumps audio generation, enqueues `Cmd::Disconnect`. |
| `start(settings: AudioSettings)` | Rejects/ignores if shutting down; if `mic || playback`, unsilences/allocates generation and sends `UserStart`; otherwise sends `UserStop` (audio off). |
| `stop()` | Silences immediately, bumps audio generation, sends `UserStop`. |
| `set_muted(bool)`, `set_playback_gain(f32)` | Sends mute event/sets gain (gain clamped 0..2, non-finite -> 1). |
| `select_desktop(fingerprint)`, `forget_desktop(fingerprint)` | Parse hex fingerprint; enqueue selection/forget. |
| `apply_route(Route)`, `apply_voice(VoiceSettings)`, `refresh_routes()` | Enqueue route/voice/refresh requests; state changes only on desktop replies. |
| `pair(PairingRequest) -> Result<(), Failure>` | Synchronously validates endpoint/fingerprint/token/names and generates 16-byte id + 32-byte nonzero nonce; returns `EngineClosed` if closed; enqueues pairing dial. |
| `confirm_pair()`, `cancel_pair()` | Enqueue accept/abort pairing. |
| `discovery_advert(fingerprint, SocketAddr)` | Parse fingerprint and enqueue discovery hint. |
| `audio_devices_changed()` | Enqueue `PhoneEvent::AudioDeviceChanged`. |
| `shutdown()` | Sets gate/closed, silences, wakes shutdown notify, sends Shutdown, closes Published (waking waiters with `EngineClosed`), joins worker unless called from worker thread. |

Callback trait `RegistryStorage { save(blob: Vec<u8>) -> Result<(), Failure> }` is `#[uniffi::export(callback_interface)]` (`crates/phone/src/engine.rs:263-266`). Kotlin `IdentityStore` implements `save` by AES-GCM encrypting and atomic-writing `identity.gcm`, throwing `Failure.Internal` on failure (`android/app/src/main/java/audio/omamic/IdentityStore.kt:116-146`).

Android C ABI (native audio adapter, called from Rust via `dlsym`): `omamic_audio_open(bridge, mic, playback, input, output, source, capture, render, fault)`, `omamic_audio_start(audio)`, `omamic_audio_info(audio, info)`, `omamic_audio_close(audio)` (`crates/phone/src/android/oboe_adapter.h:12-20`, `crates/phone/src/android/mod.rs:22-73`). Rust exports callbacks `omamic_capture`, `omamic_render`, `omamic_fault` with C ABI (`crates/phone/src/audio.rs:305-324`). The C++ `omamicInfo` layout matches `AudioInfo` fields (`crates/phone/src/android/oboe_adapter.h:5-9`, `crates/phone/src/android/mod.rs:5-20`, `crates/phone/src/audio.rs:169-183`). CMake builds `libomamic_phone.so` from `oboe_adapter.cpp` + whole-archive `libomamic_phone.a`, Oboe and log, C++17, `-Wall -Wextra -Werror`, 16 KiB page alignment (`crates/phone/src/android/CMakeLists.txt:1-32`).

Memory/thread safety rules: the `Bridge` heap pointer is passed to C++ and outlives the `Device` (device dropped before bridge; `crates/phone/src/audio.rs:198-216`); callbacks are realtime-safe and wrap work in `catch_unwind`; capture/render callbacks access `UnsafeCell` fields serialized by the audio device; `Audio`, `Bridge`, `Device` implement `Send`/`Sync` with documented safety comments (`crates/phone/src/audio.rs:296-303`, `crates/phone/src/android/mod.rs:146-149`); `Bridge::drop`/`Device::drop` closes Oboe streams before bridge deallocation (`crates/phone/src/audio.rs:290-303`, `crates/phone/src/android/oboe_adapter.cpp:176-188`).

### 11.3 Audio bridge, ring buffers, and low-latency path

- `Bridge::try_new` creates lock-free `rtrb` rings (`crates/phone/src/audio.rs:123-166`): capture samples capacity `CAPTURE_MS=200 ms` at 48 kHz (9600 f32), capture blocks capacity 200, playback packets 32, receiver install slots 4, retired receiver slots 4. `Captured` blocks hold up to `BLOCK=2048` samples with timestamp and gap flag (`crates/phone/src/audio.rs:15-26`).
- Oboe callbacks: `omamic_capture` ignores when inactive/silenced/nonpositive frames, chunks input into `BLOCK`-sized blocks, marks gaps and counts drops when rings are full; `omamic_render` zeros output when inactive/silenced, installs pending `Receiver` swaps (moving old receiver to retired ring), drains up to all queued playback packets into active receiver, renders `CHUNK` stereo frames via `Receiver::render`, applies phone `GainLimiter` (slew-limited gain ±1/480 per frame over 480 frames, nonfinite zero, limiter target 0.95 with release 0.0002) and publishes late/concealed/buffer/callback-frame telemetry (`crates/phone/src/audio.rs:321-424,43-69`).
- `Audio::listen` pushes `Option<Box<Receiver>>` to install ring, `Audio::push_packet` rejects >`MAX_DATAGRAM`, records arrival from bridge origin and increments `dropped_packets` if packet ring full; `collect` drains retired receivers (`crates/phone/src/audio.rs:236-263`).
- Audio source policy: `open_and_start` tries preferred `source`; when source is 0 it tries `[9,6,1]` if `raw_supported` else `[6,1]`; for duplex if all fail it retries mic-only for each source, then playback-only; if all fail returns `AudioUnavailable` (tests substitute Null backend) (`crates/phone/src/oboe_actor.rs:143-214`). Source IDs validated by `is_capture_source` list; Android InputPreset values are configured in C++.
- Oboe C++ stream configuration (`crates/phone/src/android/oboe_adapter.cpp:105-175`): input 1 channel, output 2 channels, float format, low-latency performance mode, exclusive sharing preferred with automatic shared fallback, InputPreset = source, Usage Media, ContentType Music, device IDs passed, input buffer capacity set from output when duplex, explicit 48 kHz retry with medium sample-rate conversion if device rate differs, format validation after open, output buffer set to 2 bursts, `setDelayBeforeCloseMillis(10)`. When both streams exist it uses `oboe::FullDuplexStream` with shared input/output; otherwise independent input/output callbacks (`crates/phone/src/android/oboe_adapter.cpp:59-104`). Errors/routing changes set fault bits (1 input, 2 output) and invoke callback; output xrun growth bumps output buffer by one burst up to capacity (`crates/phone/src/android/oboe_adapter.cpp:9-58,105-175`).
- Actor loop (`crates/phone/src/oboe_actor.rs:606-641`): 5 ms interval with `MissedTickBehavior::Skip`; biased select on commands, tick (drains up to 16 playback packets, drains capture, runs telemetry/fault tick), and playback channel while open. `OboeCmd::Open` first closes prior backend, rejects stale op/generation/silenced, opens on blocking pool, installs receiver if playback epoch exists, reports `AudioOpened` or `AudioOpenFailed` (`crates/phone/src/oboe_actor.rs:492-545`). `SetStreams` updates connection, creates/drops mic Encoder on epoch change, installs/uninstalls playback Receiver; `SetMuted` zeros level; `SetGain` updates live backend gain (`crates/phone/src/oboe_actor.rs:551-589`).
- Mic pump: `drain_capture` clears pending on gap or silence, accumulates samples and emits 480-frame Opus packets; mute zeros samples but keeps pacing; RMS level is published; datagram limit is `min(conn.max_datagram_size, MAX_DATAGRAM)`, oversized frames note drop + adapt bitrate, send result feeds `Encoder::adapt`, transport drop counters are published (`crates/phone/src/oboe_actor.rs:336-418`).
- Fault handling: tick collects faults, maps `info.error` bits (bit 1 mic, bit 2 playback) to `PhoneEvent::AudioFault` for matching open directions or all open directions if no match, and publishes `AudioInfo`/`ListeningStats`/callback/drop telemetry (`crates/phone/src/oboe_actor.rs:420-490`).
- Playback path: connection task receives QUIC datagrams, try-sends into 64-slot `playback_tx` only for the active connection; actor drains them into the active Receiver via `push_playback`; receiver install/retirement is lock-free via ring buffers (`crates/phone/src/engine.rs:1454-1465`, `crates/phone/src/oboe_actor.rs:592-637`).

### 11.4 Failure mapping

`crates/phone/src/failure.rs` defines phone-facing errors. Complete mapping and derivations:

- `Failure` variants and payloads are at `crates/phone/src/failure.rs:35-71`: `Cancelled`, `ConnectTimeout`, `ControlTimeout`, `IdentityChanged`, `ProtocolMismatch`, `Revoked`, `Moved`, `InUse{owner:Option<String>, generation:u64}`, `ComputerRefused{reason:Code}`, `UnexpectedReply`, `NoDesktopSelected`, `AudioUnavailable`, `AudioFault{stream:String}`, `PairingRejected`, `PairingTimedOut`, `PairingFailed{outcome:PairOutcome}`, `DesktopUnavailable`, `DesktopStorageFailed`, `LocalStorageFailed`, `EpochExhausted`, `EngineClosed`, `EngineBusy`, `Internal{detail:String}`.
- `Code` mirrors state `Code` 1:1 (`crates/phone/src/failure.rs:12-33`). `PairOutcome` is `Busy`, `Full`, `Cancelled` (`crates/phone/src/failure.rs:5-10`).
- `From<StateFailure>` maps `InUse` owner/generation, all direct variants, `ComputerRefused.code`, `AudioFault.stream` to lowercase `"mic"`/`"playback"`, and pairing outcomes: `Declined` -> `PairingRejected`; `Expired` -> `PairingTimedOut`; `Busy`/`Full` -> `PairingFailed{Busy/Full}`; `Cancelled`/`Committed` -> `PairingFailed{Cancelled}` (`crates/phone/src/failure.rs:84-132`).
- Projection adds `Failure::Moved` when snapshot error is `InUse{owner:None}` and connection is not `Connected` (`crates/phone/src/engine.rs:407-414`).
- Transport connect errors: TLS alert `NO_COMMON_PROTOCOL` (0x178) -> `ProtocolMismatch`; Quinn `TimedOut` -> `ConnectTimeout`; other transport error -> `IdentityChanged`; locally closed -> `Cancelled`; other -> `DesktopUnavailable` (`crates/phone/src/engine.rs:1200-1212`). Quinn application close codes map 0/1/0x20/0x21/0x22 to `Ended`/`Failed`/`Moved`/`Forgotten`/`Storage` (`crates/phone/src/engine.rs:1214-1227`).
- Engine-origin failures: `EngineClosed` when API called after shutdown or snapshot waiter observes published close (`crates/phone/src/engine.rs:495-498,850-865`); `Internal{detail}` for identity generation/serialization/randomness/thread spawn and pairing input validation (`crates/phone/src/engine.rs:618-645,690-694,796-848`); storage callback failure propagated from `PhoneEngine::new` (`crates/phone/src/engine.rs:636-641`); `RegistryPersistFailed` sets `LocalStorageFailed` only for current persist seq (`crates/state/src/phone.rs:874-885`).
- Dead/legacy: `Failure::EngineBusy` has no production constructor anywhere in the workspace; only the enum declaration and old UI mapper mention it (`crates/phone/src/failure.rs:67`, `android/app/src/main/java/audio/omamic/Failures.kt:163`).

