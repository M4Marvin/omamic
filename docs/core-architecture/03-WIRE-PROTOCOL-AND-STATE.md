# 03 — Wire Protocol and State

> **Updated in Wave 4.5:** the protocol is now v2 (`VERSION = 2`, ALPN `omamic/2`); sections below may still describe v1 — code wins.

Scope: `crates/core/src/protocol.rs` (828 lines), `crates/core/src/protocol/types.rs` (26),
`crates/core/src/session.rs` (241), `crates/core/src/wake.rs` (120),
`crates/desktop/src/stream.rs` (1583), the stream/datagram primitives in
`crates/core/src/transport.rs`, and the connection/session/packet-dispatch portions of
`crates/phone/src/engine.rs`. Cross-file citations are used only where a call site in an
assigned file delegates to code owned by another subagent (media codec/receiver, desktop
`server.rs` connection shell, phone `audio.rs` packet queue). Every claim carries a
`path:line::symbol` citation. Code wins over comments; contradictions are logged in
`## Issues & Risks Found`.

## 1. Constants and layers

| Constant | Value | Source |
|---|---|---|
| `VERSION` | `1` (`u8`) | `crates/core/src/protocol.rs:7::VERSION` |
| `ALPN` | `b"omamic/1"` | `crates/core/src/protocol.rs:8::ALPN` |
| `PORT` | `47165` (`u16`) | `crates/core/src/protocol.rs:9::PORT` |
| `HEADER` | `20` bytes (media header size) | `crates/core/src/protocol.rs:10::HEADER` |
| `MAX_DATAGRAM` | `1100` bytes | `crates/core/src/protocol.rs:11::MAX_DATAGRAM` |
| `MAX_CONTROL` | `65536` bytes (JSON body, excluding 4-byte prefix) | `crates/core/src/protocol.rs:12::MAX_CONTROL` |
| `FRAME` | `480` (samples per channel per packet) | `crates/core/src/protocol.rs:13::FRAME` |
| `APPROVAL_WINDOW` | `60s` (`Duration`) | `crates/core/src/protocol.rs:14::APPROVAL_WINDOW` |
| `FLAG_REDUNDANT` | `1` (bit 0 of header byte 1) | `crates/core/src/protocol.rs:93::FLAG_REDUNDANT` |
| `FLAG_KNOWN` | `FLAG_REDUNDANT` (only known flag bit) | `crates/core/src/protocol.rs:94::FLAG_KNOWN` |

Three distinct version layers exist and must not be conflated:

1. QUIC wire version: `supported_versions(vec![1])` at
   `crates/core/src/transport.rs:28::endpoint` (QUIC v1).
2. TLS ALPN: `ALPN = b"omamic/1"` set on both peers at
   `crates/core/src/transport.rs:176::server` and
   `crates/core/src/transport.rs:313::quic_client`.
3. Application version: `VERSION = 1` at `crates/core/src/protocol.rs:7::VERSION`, checked in
   the media header byte 0 (`crates/core/src/protocol.rs:108::Header::write`,
   `:123::Header::parse`) and in each control `Record.version`
   (`crates/core/src/protocol.rs:435::Record::decode`).

Close codes (`crates/core/src/protocol.rs:24::close`):

| Constant | Value | Meaning in code |
|---|---|---|
| `close::ENDED` | `VarInt 0` (`from_u32(0)`) | normal end; phone may reconnect (`errors`: `crates/phone/src/engine.rs:1222::retryable`) |
| `close::FAILED` | `VarInt 1` | session failed on the computer (`crates/core/src/protocol.rs:29::close::FAILED`) |
| `close::MOVED` | `VarInt 0x20` (32) | another phone took the audio (`crates/core/src/protocol.rs:32::close::MOVED`) |
| `close::FORGOTTEN` | `VarInt 0x21` (33) | computer no longer trusts this phone (`crates/core/src/protocol.rs:34::close::FORGOTTEN`) |
| `close::STORAGE` | `VarInt 0x22` (34) | registry save failed (`crates/core/src/protocol.rs:36::close::STORAGE`) |
| `close::NO_COMMON_PROTOCOL` | `0x178` (376) as `u64` | QUIC transport code for TLS `no_application_protocol` (`crates/core/src/protocol.rs:39::close::NO_COMMON_PROTOCOL`) |

Golden-value test pins `[0, 1, 0x20, 0x21, 0x22]` and `0x100 + 120` at
`crates/core/src/protocol.rs:521::tests::close_codes_keep_their_wire_values`.

## 2. Control plane: framing, `Record`, `Message`

### 2.1 Framing (length-prefixed JSON over one QUIC bidi stream)

Serialization is `serde_json` only in the assigned files — no bincode/postcard:
`serde_json::to_vec(self)` at `crates/core/src/protocol.rs:421::Record::encode` and
`serde_json::from_slice(json)` at `crates/core/src/protocol.rs:434::Record::decode`.

Wire layout per record (verbatim from `crates/core/src/protocol.rs:420::Record::encode`):

```
offset 0..4    u32 big-endian length N of the JSON body   (line 426: (json.len() as u32).to_be_bytes())
offset 4..4+N  UTF-8 JSON of Record                       (line 427)
```

- Encode rejects `json.len() > MAX_CONTROL (65536)` with `"control too large"`
  (`crates/core/src/protocol.rs:422::Record::encode`).
- Decode rejects `json.len() > MAX_CONTROL` before parsing
  (`crates/core/src/protocol.rs:431::Record::decode`), then rejects `record.version != VERSION`
  with `"protocol version"` (`crates/core/src/protocol.rs:435::Record::decode`).
- Stream reading: `Control::read_before` fills 4 bytes, decodes the prefix as
  `u32::from_be_bytes(self.input[..4]...)` (`crates/core/src/transport.rs:404::Control::read_before`),
  rejects `size == 0 || size > MAX_CONTROL` and poisons the stream
  (`crates/core/src/transport.rs:405::Control::read_before`), then fills `size + 4` bytes
  (`crates/core/src/transport.rs:409::Control::read_before`).
- The receive buffer is fixed at `MAX_CONTROL + 4` bytes
  (`crates/core/src/transport.rs:353::Control::new`).
- `Record::new` stamps `version: VERSION` (`crates/core/src/protocol.rs:417::Record::new`).

Rate limit: after a full record is buffered, a 1-second window counter increments and
`count > 32` (i.e. 33 records in the window) poisons with `"control rate"`
(`crates/core/src/transport.rs:410::Control::read_before`). The counter is checked after
reading, before `Record::decode` (`crates/core/src/transport.rs:414::Control::read_before`).

### 2.2 `Record` and `Message` (verbatim)

`crates/core/src/protocol.rs:153::Record`:

```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub version: u8,
    pub request_id: u32,
    pub message: Message,
}
```

`crates/core/src/protocol.rs:160::Message` — adjacently tagged
`#[serde(tag = "type", content = "payload")]` (line 159). All 17 variants:

```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum Message {
    Capabilities {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        desktop: Option<DesktopRoutes>,
    },
    GetState {},
    ApplySettings {
        expected_revision: u64,
        route: Route,
    },
    ApplyVoice {
        expected_revision: u64,
        voice: VoiceSettings,
    },
    Start(Config),
    Stop {
        stream: Stream,
    },
    Status {
        revision: u64,
        running: [Option<Config>; 2],
    },
    Error {
        code: Code,
    },
    Unpair {},
    PairRequest {
        id: DeviceId,
        #[serde(deserialize_with = "bounds::display_name")]
        name: String,
        commitment: [u8; 32],
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "bounds::optional_text::<_, 64>"
        )]
        token: Option<String>,
    },
    PairNonce {
        nonce: [u8; 32],
    },
    PairReveal {
        nonce: [u8; 32],
    },
    PairResult {
        id: DeviceId,
        outcome: PairOutcome,
    },
    GetOwnership {},
    Acquire {
        expected_generation: Option<u64>,
    },
    Release {},
    Ownership {
        generation: u64,
        #[serde(deserialize_with = "bounds::optional_text::<_, 64>")]
        owner: Option<String>,
        owned: bool,
    },
}
```

(`crates/core/src/protocol.rs:160::Message` through `:221::Message::Ownership`.)

Word-form of the tagging: `{"version":1,"request_id":7,"message":{"type":"Start","payload":{"stream":"mic","epoch":1}}}`
is the documented example at `crates/core/src/protocol.rs:144::Record`; golden tests pin the
exact bytes for `GetState` (`:735::tests::framing_and_validation`), `Start`
(`:720::tests::start_golden_names_the_stream`), `ApplySettings`
(`:708::tests::apply_route_golden_wire_format`), and `Capabilities`
(`:636::tests::desktop_routes_golden_wire_format`).

`request_id` semantics in code:

- Phone allocates ids in `rpc_within`:
  `self.request = self.request.wrapping_add(1).max(1)` — id 0 is never allocated by the phone
  (`crates/phone/src/engine.rs:776::Connected::rpc_within`).
- Desktop echoes the request id in `reply`
  (`crates/desktop/src/stream.rs:266::Streaming::reply`,
  `crates/desktop/src/stream.rs:537::Streaming::request`).
- Desktop-originated pushes use `request_id = 0`:
  `self.reply(0, self.capabilities())` at `crates/desktop/src/stream.rs:318::Streaming::publish_voice_runtime`
  and `request_id = 0` inventory replies at `crates/desktop/src/stream.rs:461::Streaming::route_finished`,
  `:493::Streaming::route_finished`.
- Phone treats every `request_id == 0` record as a push:
  `Record { request_id: 0, message, .. } => self.pushed(message)` at
  `crates/phone/src/engine.rs:719::Connected::event` and `:790::Connected::rpc_within`.

### 2.3 Nested types (verbatim signatures)

`Stream` — `#[serde(rename_all = "snake_case")]`, discriminants used as array indices and as
`wire() = self as u16 + 1` (`crates/core/src/protocol.rs:70::Stream::wire`):

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    Mic,
    Playback,
}
```
(`crates/core/src/protocol.rs:44::Stream`; `Mic` = 0, `Playback` = 1.)
`Stream::ALL = [Mic, Playback]` (`:49::Stream::ALL`), `index()` is `self as usize` (`:50`),
`channels()` is Mic→1, Playback→2 (`:53`), `max_bitrate()` Mic→80_000, Playback→192_000 bps
(`:60`), `min_bitrate()` is `max_bitrate() / 2` (`:67`).

`Config` (`crates/core/src/protocol.rs:76::Config`):

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub stream: Stream,
    pub epoch: NonZeroU32,
}
```

`epoch` is a JSON number ≥ 1: `"epoch":0` fails decode because `NonZeroU32` rejects 0
(test at `crates/core/src/protocol.rs:725::tests::start_golden_names_the_stream`); a numeric
`stream` (`"stream":2`) also fails (`:723`).

`PairOutcome` — plain unit names, no rename (`crates/core/src/protocol.rs:223::PairOutcome`):
`Accepted, Declined, Cancelled, Full, Unavailable`.

`Code` — plain unit names (`crates/core/src/protocol.rs:404::Code`):
`Busy, Unauthorized, Unsupported, Invalid, RevisionConflict, RouteConflict`.

`Route::Mirror { name: Option<String> }` is externally tagged; golden bytes are
`{"Mirror":{"name":"alsa_output.usb"}}` (`crates/core/src/protocol.rs:708::tests::apply_route_golden_wire_format`),
field bound `bounds::optional_text::<_, MAX_ENDPOINT_TEXT=256>`
(`crates/core/src/protocol.rs:233::Route`, `:254::MAX_ENDPOINT_TEXT`).

`Endpoint` (`crates/core/src/protocol.rs:247::Endpoint`): `name: String` and `label: String`,
each decoded with `bounds::text::<_, 256>` (non-empty, ≤256 chars, checked during parse per
`:248`).

`DesktopRoutes` (`crates/core/src/protocol.rs:276::DesktopRoutes`): fields in declaration
order — `voice_runtime: Option<VoiceRuntime>` (default, skipped when `None`, `:277`),
`mic_available: Option<bool>` (default, skipped when `None`, `:283`),
`platform: String` (bounded 32 chars, `:285`), `name: String` (bounded 256, `:287`),
`endpoints: Vec<Endpoint>` (`bounds::at_most::<_, _, 32=MAX_ENDPOINTS>`, `:289`, `:256`),
`effective: Option<Route>` (required, may be `null`, `:291`),
`resolved: Option<String>` (default, skipped when `None`, bounded 256, `:292`),
`revision: u64` (required, `:298`), `voice: VoiceSettings` (`#[serde(default)]`, `:299`),
`suppression_algorithms: Vec<Suppression>` (default, `at_most 8`, `:301`).

`VoiceRuntime` — snake_case (`crates/core/src/protocol.rs:307::VoiceRuntime`):
`Off, Active, Bypassed, Recovering`.

`VoiceSettings` (`crates/core/src/protocol.rs:317::VoiceSettings`): container
`#[serde(default)]` (line 316); `suppression: Suppression`; `level: SuppressionLevel`
(default, skipped when `Balanced`, decoded via `bounds::level`, `:319`);
`voice_chain: VoiceChainConfig` (default, skipped when default, `:325`);
`eq_db: [i8; 3]` via `bounds::gains`, each gain must be in `-12..=12`
(`crates/core/src/protocol.rs:484::bounds::gains`).

`VoiceChainConfig` (`crates/core/src/protocol.rs:345::VoiceChainConfig`):
`high_pass`, `voice_gate_expander`, `auto_leveling`, each `#[serde(default = "default_true")]`
(default `true`, `:339::default_true`, `:353::impl Default for VoiceChainConfig`).

`Suppression` — snake_case (`crates/core/src/protocol.rs:369::Suppression`):
`None` (default), `Rnnoise`, `DeepFilterNet`, `DpdfNet`.

`SuppressionLevel` — snake_case (`crates/core/src/protocol.rs:379::SuppressionLevel`):
`Light`, `Balanced` (default), `Max`, `CustomDb(u8)`.
Serialized golden form for the custom variant is `{"custom_db":40}` (test at
`:684::tests::suppression_level_and_chain_are_optional_and_bounded`); decode rejects
`CustomDb(db)` outside `3..=100` at `crates/core/src/protocol.rs:492::bounds::level`.

`DeviceId` / `Fingerprint` — transparent fixed arrays over JSON: `DeviceId(pub [u8; 16])`,
`Fingerprint(pub [u8; 32])` (`crates/core/src/protocol/types.rs:6::DeviceId`,
`:10::Fingerprint`), i.e. JSON arrays of 16 / 32 numbers in `0..=255` (serde array checking).
`hex()` renders lowercase hex (`crates/core/src/protocol/types.rs:12::hex`), used by both
`Display` impls (`:16::DeviceId`, `:22::Fingerprint`).

## 3. Decode-time bounds (enforced while parsing)

All bounds below run inside serde deserializers, before the enclosing `Message` is built,
except the whole-record length and version checks in `Record::decode`
(`crates/core/src/protocol.rs:430::Record::decode`):

| Bound | Limit | Enforcement site |
|---|---|---|
| `PairRequest.name` | 1..=64 chars, no control chars | `crates/core/src/protocol.rs:466::bounds::display_name` (`check(..., 64)` at `:467`, control-char rejection at `:468`) |
| `PairRequest.token` | optional, ≤64 chars when present | `crates/core/src/protocol.rs:196::Message::PairRequest` (`bounds::optional_text::<_, 64>`) |
| `Ownership.owner` | optional, ≤64 chars when present | `crates/core/src/protocol.rs:217::Message::Ownership` |
| `Route::Mirror.name` | optional, ≤256 chars | `crates/core/src/protocol.rs:233::Route::Mirror` |
| `Endpoint.name` / `label` | 1..=256 chars | `crates/core/src/protocol.rs:248::Endpoint` via `bounds::text` (`:453` → `check` at `:446`: empty or `> max` chars rejected) |
| `DesktopRoutes.platform` | 1..=32 chars | `crates/core/src/protocol.rs:285::DesktopRoutes` |
| `DesktopRoutes.name` | 1..=256 chars | `crates/core/src/protocol.rs:287::DesktopRoutes` |
| `DesktopRoutes.resolved` | optional ≤256 chars | `crates/core/src/protocol.rs:295::DesktopRoutes` |
| `DesktopRoutes.endpoints` | ≤ `MAX_ENDPOINTS = 32` (`:256`) | `crates/core/src/protocol.rs:289::DesktopRoutes` via `bounds::at_most` (`:474`) — note: the `Vec` is fully deserialized first, length checked after (`:477`) |
| `DesktopRoutes.suppression_algorithms` | ≤ 8 | `crates/core/src/protocol.rs:301::DesktopRoutes` via `bounds::at_most` |
| `VoiceSettings.eq_db` | each in `-12..=12` | `crates/core/src/protocol.rs:484::bounds::gains` |
| `VoiceSettings.level` custom | `3..=100` | `crates/core/src/protocol.rs:492::bounds::level` |
| Whole JSON body | ≤ 65536 bytes | `crates/core/src/protocol.rs:431::Record::decode`; stream prefix check `crates/core/src/transport.rs:405::Control::read_before` |

Unknown JSON fields are skipped by serde at every level (no `deny_unknown_fields` on
`Record`/`Message`): record-level, payload-level, field-level, and nested extra objects are
pinned by tests at `crates/core/src/protocol.rs:545::tests::unknown_fields_are_skipped_at_every_level`,
including an oversized unknown field pushing the body past `MAX_CONTROL` → decode error
(`:555`). In contrast `Trust`/`SavedPeer` in `crates/core/src/session.rs:39::Trust` do carry
`#[serde(deny_unknown_fields)]` — that is the on-disk registry format, not the wire format.

[DEAD CODE] `bounds::optional_text` on `Ownership.owner` has no `#[serde(default)]`
(`crates/core/src/protocol.rs:217::Message::Ownership`): the field must be present in JSON
(possibly `null`); omitting it fails the whole record decode. Same shape difference vs
`PairRequest.token`, which does carry `default` (`:194`).

## 4. Message inventory: direction, carrier, handler, reply

Carrier for every row below is the single QUIC bidi control stream via `Control`
(`crates/core/src/transport.rs:336::Control`), except the two media rows (datagrams, §5).
Only one bidi stream is permitted by transport config
(`max_concurrent_bidi_streams(1)`, `max_concurrent_uni_streams(0)` at
`crates/core/src/transport.rs:74::limits`); the phone opens it with
`connection.open_bi().await?` (`crates/phone/src/engine.rs:1186::connect`); the desktop
accepts it (cross-file: `crates/desktop/src/server.rs:352::serve_connection`, 5 s timeout).

| Message | Direction | Desktop handler (reply) | Phone sender / consumer |
|---|---|---|---|
| `Capabilities { desktop }` | phone→desktop request; desktop→phone reply + push | Request: `list_outputs(id, false)`, deferred reply (`crates/desktop/src/stream.rs:547::Streaming::request`); reply in `route_finished` Inventory arm (`:461`). Push (id 0): `publish_voice_runtime` (`:318`) | Send: `refresh_routes` (`crates/phone/src/engine.rs:817::Connected::refresh_routes`) with `desktop: None`; consume reply `:818`, push in `pushed` (`:751`) |
| `GetState {}` | phone→desktop | `Message::GetState {} => self.status()` (`crates/desktop/src/stream.rs:546::Streaming::request`); pre-Acquire idle loop also answers (`crates/desktop/src/server.rs:443::serve_phone`, cross-file) | `connect` gate (`crates/phone/src/engine.rs:1204::connect`): `Status` ok, `Error{Unauthorized}` → `Failure::Revoked` (`:1208`), other `Error` → `ComputerRefused` (`:1209`), anything else → `UnexpectedReply` (`:1210`) |
| `ApplySettings { expected_revision, route }` | phone→desktop | `apply_settings` (`crates/desktop/src/stream.rs:566`, body `:743`); deferred reply after route open+persist (`route_finished` Apply arm `:485`) | `route` (`crates/phone/src/engine.rs:848::Connected::route`) |
| `ApplyVoice { expected_revision, voice }` | phone→desktop | `apply_voice` (`crates/desktop/src/stream.rs:559`, body `:706`); deferred reply after worker prepare+persist (`voice_step` `:321`) | `voice` (`crates/phone/src/engine.rs:893::Connected::voice`) |
| `Start(Config)` | phone→desktop | `start` (`crates/desktop/src/stream.rs:551`, body `:579`); mic reply deferred to `mic_ready` (`:300`), playback reply immediate or after reopen (`:618`, `:491`) | `start_stream` (`crates/phone/src/engine.rs:1131::Connected::start_stream`); success requires `running[stream.index()] == Some(config)` (`:1132`) |
| `Stop { stream }` | phone→desktop | `stop` (`crates/desktop/src/stream.rs:555`, body `:676`) | `stop_stream` (`crates/phone/src/engine.rs:1141::Connected::stop_stream`), `stop_streams` (`:913`), `mute` (`:1104`) |
| `Status { revision, running }` | desktop→phone | Built by `status()` (`crates/desktop/src/stream.rs:248::Streaming::status`) from `session.revision`/`session.running` | Cached on every matching reply (`crates/phone/src/engine.rs:801::Connected::rpc_within`) |
| `Error { code }` | desktop→phone (in assigned desktop code) | Default arm `Code::Unsupported` (`crates/desktop/src/stream.rs:570::Streaming::request`); typed errors in `start`/`apply_*`/`mic_ready`/`voice_step` | Reply matching in each `rpc` caller; push form `Error{RouteConflict}` → `capture_lost = true` (`crates/phone/src/engine.rs:765::Connected::pushed`). [UNVERIFIED] No desktop id-0 `Error` send site exists in `stream.rs`; the phone push branch has no sender in assigned files |
| `Unpair {}` | phone→desktop | `hub.forget(&cert)` then exit `Exit::Unpaired`, no reply (`crates/desktop/src/stream.rs:539::Streaming::request`) | `Command::Forget`: `let _ = c.rpc(Message::Unpair {}).await` — result discarded (`crates/phone/src/engine.rs:1477::Supervisor::command`) |
| `PairRequest { id, name, commitment, token }` | phone→desktop | First-record dispatch (`crates/desktop/src/server.rs:355::serve_connection`, cross-file); full flow owned by pairing subagent | Phone pairing flow (out of scope here); wire type at `crates/core/src/protocol.rs:188::Message::PairRequest` |
| `PairNonce { nonce }` | desktop→phone | Sent by pairing flow (`crates/desktop/src/server.rs:644`, cross-file) | — |
| `PairReveal { nonce }` | phone→desktop | Read by pairing flow (`crates/desktop/src/server.rs:647`, cross-file) | — |
| `PairResult { id, outcome }` | desktop→phone | Sent by pairing flow (`crates/desktop/src/server.rs:568`, cross-file) | — |
| `GetOwnership {}` | phone→desktop | Streaming: `hub.status(self.c)` (`crates/desktop/src/stream.rs:545::Streaming::request`); idle loop: same (`crates/desktop/src/server.rs:442::serve_phone`, cross-file) | `connect` (`crates/phone/src/engine.rs:1212::connect`); observe poll (`:1704::Supervisor::observe`) |
| `Acquire { expected_generation }` | phone→desktop | NOT handled in `stream.rs` — falls to `Unsupported` there (`:570`); real handler is the pre-stream idle loop (`crates/desktop/src/server.rs:456::serve_phone`, cross-file), which on `owned: true` enters `own_audio` → `stream::run` (`:461`) | `acquire` (`crates/phone/src/engine.rs:931::Connected::acquire`); on unowned reply returns `Failure::InUse { owner }` (`:944`) |
| `Release {}` | phone→desktop | Streaming: returns `Exit::Released(id)`, no reply written by `stream.rs` (`crates/desktop/src/stream.rs:544::Streaming::request`); caller replies `hub.status` (`crates/desktop/src/server.rs:463::serve_phone`). Idle loop: direct `hub.status` reply (`crates/desktop/src/server.rs:442`) | `release` (`crates/phone/src/engine.rs:927::Connected::release`) — only sent when `self.owned` (`:926`) |
| `Ownership { generation, owner, owned }` | desktop→phone | `hub.status` (cross-file, `crates/desktop/src/server.rs:442`) | Cached on reply (`crates/phone/src/engine.rs:805::Connected::rpc_within`); drives `acquire` retry at `:937` |

Any other known `Message` variant reaching `Streaming::request` (e.g. a `Pair*` or
`Status` sent by the phone on an established streaming session, or `Acquire` if it ever
reached `stream.rs`) gets `Message::Error { code: Code::Unsupported }` with the request's
id and the session continues (`crates/desktop/src/stream.rs:570::Streaming::request`,
reply at `:574`). An *unknown* variant name fails JSON decode entirely (§6) and poisons
the stream — no `Error` reply is possible.

Pairing crypto carried by these messages (`crates/core/src/session.rs`):
`commitment(nonce) = SHA256(b"omamic pairing commitment" ‖ nonce)`
(`:10::commitment`); `verification_code` hashes domain string `b"omamic pairing code"` plus,
per part in `[phone, desktop, phone_nonce, desktop_nonce]`, a big-endian `u32` length prefix
followed by the part bytes (`:24::verification_code`), takes
`u32::from_be_bytes(digest[..4]...) % 1_000_000` (`:30`) and formats `"{:03} {:03}"` (`:31`).

## 5. Media datagrams: header byte layout

Two datagram flows share one format, distinguished only by `Config` (stream wire value +
epoch) which the receiver was constructed with:

- Phone mic → desktop: encoded on the phone (`crates/phone/src/engine.rs:620::Media::handoffs`
  calls `Encoder::encode`), sent via `Outbox::flush` (`:659`), received at
  `crates/desktop/src/stream.rs:238::Streaming::serve` → `datagram` (`:789`).
- Desktop playback → phone: encoded on the desktop (`crates/desktop/src/stream.rs:885::Streaming::send_capture`),
  received on the phone at `crates/phone/src/engine.rs:551::Media::event`.

Header (20 bytes, all multi-byte fields big-endian), `crates/core/src/protocol.rs:96::Header`:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub config: Config,
    pub sequence: u32,
    pub timestamp: u64,
    pub redundant: bool,
}
```

`write` (`crates/core/src/protocol.rs:104::Header::write`) returns `Err("invalid header")`
iff `out.len() < HEADER` (`:105`); bytes past offset 20 are not touched.

| Offset | Size | Type / encoding | Meaning | Source |
|---|---|---|---|---|
| 0 | 1 | `u8` | protocol `VERSION` (=1) | `:108::Header::write` |
| 1 | 1 | flags `u8` | bit 0 `FLAG_REDUNDANT=1` set iff payload carries redundant tail; `0` otherwise | `:109::Header::write`, `:93::FLAG_REDUNDANT` |
| 2..4 | 2 | `u16` BE | stream wire value: Mic=1, Playback=2 (`self as u16 + 1`) | `:110::Header::write`, `:70::Stream::wire` |
| 4..8 | 4 | `u32` BE | `epoch.get()` (`NonZeroU32`, ≥1) | `:111::Header::write` |
| 8..12 | 4 | `u32` BE | `sequence` | `:112::Header::write` |
| 12..20 | 8 | `u64` BE | `timestamp` | `:113::Header::write` |
| 20.. | rest | Opus payload (+ optional redundant tail) | encoded frame(s) | caller |

`parse` signature and decode checks (`crates/core/src/protocol.rs:116::Header::parse`):

```rust
pub fn parse(
    bytes: &[u8],
    config: Config,
    limit: usize,
) -> Result<(Self, &[u8]), &'static str>
```

Rejects with `"invalid media packet"` iff any of (`:121`):

1. `bytes.len() <= HEADER` — payload must be at least 1 byte (`:121`); a header-only packet is rejected (test `:769`).
2. `bytes.len() > limit.min(MAX_DATAGRAM)` (`:122`) — callers in the media path pass `MAX_DATAGRAM` (`crates/core/src/media/receiver.rs:153::Receiver::push`, cross-file), so the effective cap is 1100 bytes total including header.
3. `bytes[0] != VERSION` (`:123`).
4. `bytes[1] & !FLAG_KNOWN != 0` — any flag bit other than bit 0 (`:124`).
5. `bytes[2..4] != config.stream.wire().to_be_bytes()` — stream mismatch (`:125`).
6. `bytes[4..8] != config.epoch.get().to_be_bytes()` — epoch mismatch (`:126`).

Because condition 1 is the first `||` operand, the slice accesses in operands 3–6 are only
evaluated when `len > 20` (short-circuit), so no out-of-bounds read is reachable; the
`try_into().expect("checked header size")` conversions at `:133` and `:135` are guarded by
that same check. This is pinned by the proptest at
`crates/core/src/protocol.rs:781::tests::arbitrary_bytes_never_panic` (arbitrary 0..2048-byte
inputs to both `Record::decode` and `Header::parse`). Payload returned is `&bytes[HEADER..]`
(`:139`).

### 5.1 Payload tail (redundant copy)

When `FLAG_REDUNDANT` is set, the payload layout is
`[primary Opus frame][previous frame][u16 BE previous length]` — written in the codec at
`crates/core/src/media/codec.rs:143::Encoder::encode` (cross-file; length at `:144`),
split on decode by `payload_parts` (`crates/core/src/media/codec.rs:23::payload_parts`):
rejects `payload.len() < 5` when redundant (`:30`), reads the last 2 bytes as BE `u16`
tail length (`:33`), rejects `tail == 0 || payload.len() <= tail + 2` (`:35`). Tail inclusion
is conditional on fit: `HEADER + size + 2 + prev_len <= limit` in
`crates/core/src/media/codec.rs:129::Encoder::encode` (cross-file) — see Issue LOW-7 on the
contradicting comment at `crates/core/src/protocol.rs:89::FLAG_REDUNDANT`.

### 5.2 Sequence and timestamp semantics

Encoder state (cross-file, cited because the wire meaning is defined there):
`sequence`/`timestamp` start at 0 (`crates/core/src/media/codec.rs:73::Encoder::try_new`),
and after each packet `sequence = sequence.wrapping_add(1)` (`:154`) and
`timestamp = timestamp.wrapping_add(FRAME as u64)` = +480 (`:155`).

- `sequence`: `u32`, increments by 1 per 10 ms packet (480 samples @ 48 kHz,
  `SampleRate::Hz48000` at `crates/core/src/media/codec.rs:59::Encoder::try_new`); wraps
  modulo 2³² after 2³² packets ≈ 497 days of continuous streaming. Receiver distance uses
  wrapping signed arithmetic: `header.sequence.wrapping_sub(sequence) as i32`
  (`crates/core/src/media/receiver.rs:162::Receiver::push`, cross-file).
- `timestamp`: `u64` count of *samples per channel* since encoder creation (not wall-clock,
  not milliseconds, not microseconds), +480 per packet. Receiver validates exact equality
  `header.timestamp == timestamp.wrapping_add(distance as u64 * FRAME as u64)` and returns
  `"timestamp discontinuity"` otherwise (`crates/core/src/media/receiver.rs:178::Receiver::push`,
  cross-file). Clock-drift estimation divides the same delta by `RATE * (arrival - time)`
  with `RATE = crate::pcm::RATE` (`crates/core/src/media/receiver.rs:16::RATE`,
  `:217::Receiver::push`) — i.e. both sides consistently treat the unit as samples at the PCM
  rate; no ms/µs/sample mismatch exists in assigned or cited code.
- Arrival times fed to the receiver are seconds (`f64`): desktop uses
  `self.origin.elapsed().as_secs_f64()` (`crates/desktop/src/stream.rs:794::Streaming::datagram`),
  phone stamps `self.bridge.origin.elapsed().as_secs_f64()` at queue time
  (`crates/phone/src/audio.rs:258::Audio::push_packet`, cross-file). The two origins are
  different instants but the receiver only uses arrival *differences* (cross-file
  `crates/core/src/media/receiver.rs:158::Receiver::push` deadline, `:216` drift window).

Duplicate/reordered datagrams (receiver, cross-file):
`distance < 0` packets only fill a slot if it is marked missed, sequence matches, and
`distance >= -SLOTS (16)` (`crates/core/src/media/receiver.rs:163::Receiver::push`,
`:15::SLOTS`); a packet whose slot already has data (`slot.len != 0`) does not overwrite
(`:184`); `distance >= 16` clears the receiver and re-pushes the same packet
(`:173::Receiver::push`, increments `resets`); the redundant tail targets
`sequence.wrapping_sub(1)` only when still awaited (`:195`).

Epoch/stream binding: a `Receiver` is constructed for one `Config`
(`Receiver::try_new(config)` at `crates/desktop/src/stream.rs:601::Streaming::start` and
`crates/phone/src/engine.rs:544::Media::listen`); datagrams carrying any other epoch/stream
fail `Header::parse` checks 5–6 above. What happens to that error at each consumer is in
§10 / Issue HIGH-1.

## 6. Version negotiation and forward compatibility

There is no negotiation exchange beyond the three checks:\
(a) ALPN `omamic/1` must be selected during the TLS handshake or the peer aborts with
transport code `0x178` (`crates/core/src/transport.rs:176`, `:313`);
(b) phone maps that code to `Failure::ProtocolMismatch` at
`crates/phone/src/engine.rs:1174::connect`; (c) app `VERSION` must equal 1 in every media
header and every control record (§1). No version range, no fallback version, no
per-connection capability exchange exists in assigned files.

Forward compatibility is field-level only:

- Unknown JSON object fields are skipped at every nesting level in control records
  (`crates/core/src/protocol.rs:545::tests::unknown_fields_are_skipped_at_every_level`).
- New optional fields must be added with `#[serde(default)]` (pattern used by
  `PairRequest.token` `:194`, `DesktopRoutes.voice_runtime`/`.mic_available` `:277`/`:283`,
  `VoiceSettings.level` `:319`) and old readers then see `None`/default.
- Unknown *enum variants* are fatal to the whole record: `Message` tag, `Code`, `Stream`,
  `Suppression`, `SuppressionLevel`, `VoiceRuntime`, `PairOutcome` have no catch-all variant
  in their definitions (§2.3); serde_json fails, `Record::decode` returns `"control JSON"`
  (`crates/core/src/protocol.rs:434`), `Control::read_before` poisons the stream
  (`crates/core/src/transport.rs:421`).
- Unknown media flag bits are fatal per-packet (`bytes[1] & !FLAG_KNOWN != 0`,
  `crates/core/src/protocol.rs:124`), by design per the comment at `:89` — a receiver that
  ignored the redundant bit would mis-slice the payload.
- Unknown `Stream` wire values in a header fail `Header::parse` check 5 for every
  configured receiver (`:125`).

## 7. Transport primitives as used by the protocol

All limits from `limits()` (`crates/core/src/transport.rs:72::limits`), applied to both
peers (`:181::server`, `:318::quic_client`):

| Setting | Value | Site |
|---|---|---|
| `max_concurrent_bidi_streams` | 1 | `crates/core/src/transport.rs:74::limits` |
| `max_concurrent_uni_streams` | 0 | `crates/core/src/transport.rs:75::limits` |
| `datagram_receive_buffer_size` | `32 * MAX_DATAGRAM` = 35200 bytes | `:76` |
| `datagram_send_buffer_size` | `2 * MAX_DATAGRAM` = 2200 bytes | `:77` |
| `stream_receive_window` | `MAX_CONTROL + 4` = 65540 | `:78` |
| `receive_window` | `2 * MAX_CONTROL` = 131072 | `:79` |
| `send_window` | `2 * MAX_CONTROL` = 131072 | `:80` |
| `max_idle_timeout` | 10 s | `:81` |
| `keep_alive_interval` | 3 s | `:86` |
| TLS versions | TLS 1.3 only | `:170::server`, `:245::provisional_client`, `:302::client` |
| Early data | disabled (`max_early_data_size = 0` server `:177`; `enable_early_data = false` client `:314`) | — |

QUIC version: `vec![1]` at `crates/core/src/transport.rs:28::endpoint`.

### 7.1 `Control` (one bidi stream, length-prefixed records)

`crates/core/src/transport.rs:336::Control` fields: `send`, `recv`, rate window
(`window`, `count`), fixed `input: Box<[u8]>` of `MAX_CONTROL + 4` (`:341`, `:353`),
`filled`, `started: Option<Instant>`, `poisoned: bool` (`:344`).

Signatures:

```rust
pub async fn write(&mut self, record: &Record) -> Result<()>            // transport.rs:364
pub async fn read(&mut self) -> Result<Record>                            // transport.rs:381
pub async fn read_with_timeout(&mut self, timeout: Duration) -> Result<Record>  // transport.rs:392
async fn read_before(&mut self, first_byte: Option<tokio::time::Instant>) -> Result<Record>  // :396
async fn fill_to(&mut self, end: usize, first_byte: Option<tokio::time::Instant>) -> Result<()>  // :430
```

Behavior, exact:

- `write`: if `poisoned`, immediate `Err("control stream poisoned")` (`:365`). Encodes via
  `Record::encode` (`:368`); `write_all` wrapped in `tokio::time::timeout(5s)` (`:369`,
  constant at `:333::CONTROL_READ_TIMEOUT` is *not* used here — the literal
  `Duration::from_secs(5)` at `:369` is). On write error *or* timeout: `poison()` (`:359`,
  sets `poisoned = true`, `filled = 0`, `started = None`) and returns the error (`:371`/`:376`).
- `read`: only the *first* record (`count == 0`) gets a first-byte deadline of
  `now + CONTROL_READ_TIMEOUT (5s)` (`:385`, `:333`); later records have no first-byte
  deadline (`:386`) — an idle connected peer may say nothing for minutes (comment `:383`,
  code `:385`).
- `read_with_timeout(timeout)`: deadline `now + timeout` covering first byte through whole
  record (`:392`).
- Once any byte of a record arrives, `started` is stamped (`:464`
  `get_or_insert_with(Instant::now)` — only on the first successful chunk) and the record
  must complete by `started + 5s` (`CONTROL_READ_TIMEOUT`, `:436`) regardless of caller
  deadlines; effective deadline is `min(record_deadline, first_byte)` (`:437`).
- `fill_to` timeout (`Elapsed`) returns `Err` **without poisoning** and keeps `filled`/
  `started` (`:452` comment, `:453`); stream read error poisons (`:454`); clean EOF
  (`Ok(None)`) poisons with `"control closed"` (`:458`).
- Partial framing survives `select!` cancellation of the read future because `filled` lives
  in `self` (comment `:400`, field `:342`) — this is load-bearing for both serve loops,
  which race `control.read()` against media branches.
- Successful decode resets `filled = 0`, `started = None` (`:426`).

Deadlines summary for control reads: first record first-byte ≤5 s (`:385`), every record
completion ≤5 s from its first byte (`:436`), write ≤5 s (`:369`), desktop accepts the
stream and reads the first record within 5 s each (cross-file
`crates/desktop/src/server.rs:352`, `:353`), phone `rpc` reply wait 5 s
(`crates/phone/src/engine.rs:773::Connected::rpc`), phone connect handshake 5 s
(`:1167::connect`).

### 7.2 `MediaSender` (fixed-slot datagram sender)

`crates/core/src/transport.rs:486::MediaSender`, `MEDIA_SLOTS = 8` (`:471`); each slot owns a
`BytesMut` pre-sized to `MAX_DATAGRAM` (`:494`).

```rust
pub async fn send(&mut self, connection: &quinn::Connection, packet: &[u8]) -> Result<bool>  // :510
```

- Hard error: `packet.len() > connection.max_datagram_size().unwrap_or(0).min(MAX_DATAGRAM)`
  → `Err("path datagram limit")` (`:511`). Note `unwrap_or(0)`: if the peer advertised no
  datagram size, *every* packet errors.
- If all 8 slots still have outstanding views (`Arc::strong_count != 1`), yields once
  (`:522`, `:527`) then re-scans; if still none free, increments `self.dropped` with
  `saturating_add` (`:534`) and returns `Ok(false)` (`:535`) — the caller treats `false` as
  congestion (`adapt(false)`, cross-file `crates/core/src/media/codec.rs:82::Encoder::adapt`).
- Slot reuse: `Arc::get_mut(...).expect("slot has no outstanding views")` (`:537`),
  `buffer[..packet.len()].copy_from_slice(packet)` (`:538`, bounded by the ≤1100 check),
  then `connection.send_datagram(bytes)?` (`:540`) — a quinn error here propagates as `Err`.
- [DEAD CODE] `MediaSender::dropped()` getter (`crates/core/src/transport.rs:506`) and the
  `dropped` counter (`:488`, `:534`): no caller exists in `crates/` (grep for `.dropped()`
  finds only the definition). The phone maintains a *separate* counter in `Outbox`
  (`crates/phone/src/engine.rs:641`, incremented at `:661`); the desktop never counts
  transport drops.

Send call sites: desktop `self.sender.send(self.c, &self.packet[..size]).await?`
(`crates/desktop/src/stream.rs:886::Streaming::send_capture`) followed by
`encoder.adapt(sent)?` (`:887`); phone `Outbox::flush`
(`crates/phone/src/engine.rs:659::Outbox::flush`) returning `sent`, used at `:627`
(`e.adapt(self.outbox.flush(...).await?)?`).

Receive call sites: desktop `self.c.read_datagram()` branch
(`crates/desktop/src/stream.rs:238::Streaming::serve`), error propagated with `?`;
phone `self.connection.read_datagram()` in `Media::event`
(`crates/phone/src/engine.rs:551::Media::event`), `packet?` at `:552`.

Datagram size handed to the encoder before `MediaSender` sees it: desktop reads
`let limit = self.c.max_datagram_size().unwrap_or(0)` (`crates/desktop/src/stream.rs:884`)
and phone `let limit = self.connection.max_datagram_size().unwrap_or(0)`
(`crates/phone/src/engine.rs:619::Media::handoffs`); the codec then takes
`min(packet.len(), path_limit, MAX_DATAGRAM)` (cross-file
`crates/core/src/media/codec.rs:119::Encoder::encode`).

## 8. Shared session logic (`crates/core/src/session.rs`)

`Session` (`crates/core/src/session.rs:116::Session`): `running: [Option<Config>; 2]`,
`revision: u64`, private `epochs: [Option<NonZeroU32>; 2]` (index by `Stream::index`).

```rust
pub fn validate_start(&self, config: Config) -> Result<(), Code>   // session.rs:130
pub fn start(&mut self, config: Config) -> Result<(), Code>        // session.rs:139
pub fn stop(&mut self, stream: Stream)                             // session.rs:146
```

- `validate_start`: if an epoch exists for this stream and
  `config.epoch.get().wrapping_sub(previous.get()) as i32 <= 0`, returns `Err(Code::Invalid)`
  (`:131`). Epochs are per-stream slots of one counter on the phone (§9.2); the comparison
  is a wrapping signed distance, so a jump of ≥2³¹ is read as "behind".
- `start` re-validates, stores epoch and `running[config.index()] = Some(config)` (`:141`).
- `stop` clears only `running`; the epoch slot is intentionally kept, so a later `Start`
  must still use a higher epoch (test `:238::pairing_tests::session_epochs_only_move_forward`).
- `Session::new(revision)` seeds the revision from the desktop's persisted settings revision
  (`:123`); created per connection at `crates/desktop/src/stream.rs:181::Streaming::new` —
  epochs therefore reset on every new connection (see LOW-6 note in §12 ambiguity list is
  not raised as an issue; the reset is consistent because the phone's epoch counter also
  resets per `Connected`, `crates/phone/src/engine.rs:1192::connect`).

`Trust` (on-disk registry, not wire): `MAX_PHONES = 16` (`crates/core/src/session.rs:34`),
`TOUCH_INTERVAL = 24*60*60` s (`:36`); `approve` rejects empty/oversized cert (>4096 bytes)
or name (>64 chars) with `Code::Invalid` (`:72`), `Busy` when full without an explicit
`replace` (`:80`); `touched` uses `saturating_sub` (`:104`).

## 9. State machines

### 9.1 Desktop (`crates/desktop/src/stream.rs`)

There is no desktop connection-state enum in `stream.rs`; the connection lifecycle is the
`serve()` loop (`:202::Streaming::serve`) plus five sub-state slots in `Streaming`
(`:129::Streaming`):

```rust
enum Exit { Released(u32), Unpaired }                                  // stream.rs:29
struct MicStart { request_id: u32, config: Config, worker: Task<(Worker, Receiver)> }  // :36
enum VoiceChange {
    Preparing { request_id: u32, settings: VoiceSettings, expected: u64, task: Task<Option<Worker>> },   // :42
    Committing { request_id: u32, settings: VoiceSettings, expected: u64, next: Box<Option<Worker>>, task: Task<()> },  // :49
}
enum RouteWork {
    Inventory { request_id: u32, recover: bool, task: Pending<Vec<Endpoint>> },   // :75
    Apply { request_id: u32, route: Route, task: Pending<Applied> },              // :83
    Reopen { start: Option<(u32, Config)>, task: Pending<Option<CaptureRoute>> }, // :88
}
```

`serve()` is a `tokio::select!` with `biased` polling in this exact order
(`crates/desktop/src/stream.rs:208::Streaming::serve`):

1. `mic_start.worker` ready → `mic_ready` (`:210`)
2. `ports.outputs.changed()` (only if `route_work.is_none()`) → `list_outputs(0, true)` (`:213`)
3. `voice_change` step → `voice_step` (`:218`)
4. `route_work` done → `route_finished` + `recover_capture` (`:221`)
5. capture `resolved.changed()` (only if `route_work.is_none()`) → `list_outputs(0, false)` or `lose_capture` (`:225`)
6. `control.read()` (only if `route_work.is_none()`) → `request` (`:233`)
7. `c.read_datagram()` → `datagram` (`:238`)
8. `wake.wait()` → `audio_ready` (`:239`)

After every iteration: `publish_voice_runtime().await?` (`:244`) — a failed push write
terminates the session (see §10).

Transitions (trigger → effect, all in `stream.rs`):

| From | Trigger | To / effect | Site |
|---|---|---|---|
| idle (no mic) | `Start{Mic}` + `mic_available` + epoch valid | `mic_start = Some(...)`, reply deferred (`Ok(None)`) | `:587::Streaming::start` (`Busy` if already starting `:581`, `RouteConflict` if mic unavailable `:588`) |
| `mic_start` | worker task resolves Ok | `voice`/`receiver` replaced, `session.start(config)`, `Status` reply | `:280::Streaming::mic_ready` (failure → `Error{Invalid}` reply `:291`, session stays idle) |
| `mic_start` | worker task resolves Err | `mic_start = None`, `Error{Invalid}` reply, no session change | `:289::Streaming::mic_ready`, `:291` |
| any | `Stop{Mic}` while `mic_start.is_some()` | `Error{Busy}`, start continues | `:677::Streaming::stop` |
| idle/listening | `Start{Playback}` + capture ok | `encoder` set, `session.start`, `Status` reply | `:607::Streaming::start` → `:658::Streaming::begin_playback` |
| idle/listening | `Start{Playback}` + capture missing/faulted | `RouteWork::Reopen{start: Some((id, config))}`, reply deferred | `:608`, `:615` |
| `Reopen{start}` | task done | `start_playback` then deferred reply (error `RouteConflict` if capture exists but won't activate) | `:487::Streaming::route_finished`, `:648::Streaming::start_playback` |
| listening | capture `fault` flag on wake | `lose_capture`: drop capture, `lost = true`, `recover_capture` reopens once | `:858::Streaming::send_capture`, `:892::Streaming::lose_capture`, `:904::Streaming::recover_capture` |
| listening | capture dropped + outputs change lists it again (`listed_again`) | `RouteWork::Reopen{start: None}` | `:435::Streaming::listed_again`, `:455`, `:462` |
| streaming mic | `mic_available` false observed in `audio_ready` | stop Mic direction only (`Error`-free `Status` push follows via `publish_voice_runtime`), session/connection survive | `:806::Streaming::audio_ready` |
| any | `ApplyVoice` revision match, no voice change pending, suppression installed | `VoiceChange::Preparing` | `:713`, `:716`, `:719`, `:733::Streaming::apply_voice` |
| `Preparing` | worker ready + revision still matches + no route `Apply` in flight | persist settings (spawn_blocking), `VoiceChange::Committing` | `:323::Streaming::voice_step`, `:360::Streaming::voice_prepared` (`:369` guard) |
| `Preparing` | revision moved / route applying | worker retired, `Error{RevisionConflict}` | `:370::Streaming::voice_prepared` |
| `Committing` | persisted Ok + revision matches | worker swapped (old retired via `spawn_blocking` drop `:118::retire`), `ports.voice`/revisions updated, `Status` reply | `:336::Streaming::voice_step`, `:397::Streaming::voice_committed` |
| `Committing` | persisted Err | worker retired, `Error{Invalid}` | `:350::Streaming::voice_step` |
| any | `ApplySettings` revision match, not `Committing`, playback not running | `RouteWork::Apply` (open capture, then persist) | `:750`, `:753`, `:756`, `:772::Streaming::apply_settings` |
| `Apply` | open+persist done with `Some(next)` | install route, reset `MediaSender`, revision++, `Status` reply | `:467::Streaming::route_finished` (persist-failure sub-case: warning only, `:476`) |
| any | `Capabilities` request | `RouteWork::Inventory{recover:false}`, reply deferred | `:547::Streaming::request`, `:427::Streaming::list_outputs` |
| any | `Release{}` | exit loop (no reply here) | `:544::Streaming::request` |
| any | `Unpair{}` | forget cert, exit loop (no reply) | `:539::Streaming::request` |
| any | control read error / datagram read error / wake error / write error | `serve` returns `Err` → `run` returns it → connection closed by caller (cross-file `crates/desktop/src/server.rs:338` closes `FAILED` on Err, `ENDED` on Ok) | `:234`, `:238`, `:240`, `:244`; `run` at `:152` |

While `route_work.is_some()`, branch 6 (control reads) is disabled (`:233` guard) — new
requests are not read until route work settles, while datagram (7) and wake (8) branches
keep audio flowing (intent documented at `:72`, test
`:1147::tests::microphone_keeps_flowing_while_the_audio_thread_lists_outputs`). The
`RouteWork` tasks themselves are `Pending` futures with internal timeouts in the desktop
server (cross-file `crates/desktop/src/server.rs:658::Pending`, `:672` 2 s slots, `:685`,
`:699` 3 s inventory, `:760` 3 s) — `stream.rs` imposes no timeout of its own on them, and
none at all on `mic_start`/`voice_change` tasks (Issue MEDIUM-3).

Stale-audio guardrails in the desktop media path: demand older than 40 ms clears receiver +
mic block + voice reset (`crates/desktop/src/stream.rs:824::Streaming::fill_demand`);
`fill_mic` itself is wrapped in a 40 ms timeout (`:837`); capture frames: only the first
popped frame's age is checked (`popped == 0 && frame.at.elapsed() > 40ms` → drain all,
reset count, `break`, `:869::Streaming::send_capture`), and `frame.gap` resets the 480-frame
assembly counter (`:866`). `captured_frames` assembly is bounded by construction:
`captured: [f32; FRAME * 2]` (`:139`), index `at = captured_frames * 2` with
`captured_frames < FRAME` enforced by the reset at `:883` before the next increment.

Session teardown in `run` (`crates/desktop/src/stream.rs:152::run`): sets `ports.reset`,
takes any `Committing` next worker, drops workers on `spawn_blocking` and `await`s it with
`?` (`:167`) — a join failure here replaces the session result with that error.

### 9.2 Phone (`crates/phone/src/engine.rs`, session/dispatch parts only)

Public state (`crates/phone/src/engine.rs:164::SessionState`):

```rust
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Enum)]
pub enum SessionState {
    Idle,
    Authenticated,
    Streaming,
    Reconnecting,
}
```

It is **derived, not stored** — `Supervisor::status` computes it by priority
(`crates/phone/src/engine.rs:1360::Supervisor::status`): `retry.is_some()` →
`Reconnecting`; else `media.audio.is_some()` → `Streaming`; else `connected.is_some()` →
`Authenticated`; else `Idle`. There is no standby/sleep state (see §9.4).

Internal recovery enum (verbatim, `crates/phone/src/engine.rs:1256::Recovery`):

```rust
#[derive(Clone, Copy, Debug, PartialEq)]
enum Recovery {
    Automatic,
    Manual,
    PairAgain,
}
```

`Recovery::after(error, retry_anyway)` (`:1263::Recovery::after`): `PairAgain` iff the cause
chain has `ApplicationClosed(FORGOTTEN)` or `Failure::Revoked` (`:1264`); else `Automatic`
iff `retry_anyway || retryable(error)` (`:1272`); else `Manual` (`:1275`).

`retryable(error)` (`:1217::retryable`) walks the error source chain: `quinn` `Reset` /
`TimedOut` → true (`:1221`); `ApplicationClosed` → true iff code == `close::ENDED` (0)
(`:1222`); `ConnectionClosed` → true iff `CONNECTION_REFUSED` (`:1226`); transient `io`
kinds (`NetworkUnreachable`, `HostUnreachable`, `ConnectionRefused`, `ConnectionReset`,
`NotConnected`, `TimedOut`) → true (`:1232`); `tokio` `Elapsed`, `Failure::ControlTimeout`,
`Failure::ConnectTimeout` → true (`:1243`). Everything else (including `ApplicationClosed`
with `FAILED`/`STORAGE`/`MOVED` codes and plain `&str` errors) → false.

Supervisor event enum (`crates/phone/src/engine.rs:1280::Event`):
`Cancelled, Request(Option<Request>), HandedOff(Result<Box<Connected>>), Connection(Result<()>), Retry, Observe`.
`Supervisor::next` (`:1398`) `select!`s biased: cancel → UI request → handoff → connection
event → retry timer → observe tick (observe only when `connected && !owned && handoff.is_none()`,
`:1407`). Each loop iteration in `run` (`:1779`) then processes pending `capture_lost` /
`mic_lost` flags (`:1815`, `:1821`) and `check_audio_devices` (`:1827`) before publishing.

`Connected` (`crates/phone/src/engine.rs:678::Connected`) holds protocol state:
`request: u32` (next id source, `:682`), `unanswered: u32` (`:685`), `epoch: u32` (`:686`),
`revision: u64` (`:687`), `running: [Option<Config>; 2]` (`:688`), `direction_errors` (`:689`),
`desktop` (`:690`), `owner`/`generation`/`owned` (`:691`), `capture_lost` (`:694`), `mic_lost` (`:697`).

Connection establishment (`crates/phone/src/engine.rs:1155::connect`):

1. Bind `0.0.0.0:0` (IPv4) or `[::]:0` (IPv6) by endpoint family (`:1156`).
2. QUIC connect with 5 s timeout (`:1167`); transport error code `0x178` →
   `Failure::ProtocolMismatch` (`:1174`), other errors boxed as-is (`:1178`).
3. `peer_certificate(connection) != identity.desktop` → `Failure::IdentityChanged` (`:1183`).
4. `open_bi()` with **no timeout wrapper** (`:1186`) — bounded only by the QUIC idle timeout
   (10 s, §11) if the peer never signals stream credit.
5. `GetState` RPC (5 s): `Status` → continue; `Error{Unauthorized}` → `Failure::Revoked`
   (`:1206`); other `Error{code}` → `ComputerRefused` (`:1209`); other message →
   `UnexpectedReply` (`:1210`).
6. `GetOwnership` RPC (`:1212`), `refresh_routes` (`:1213`), then return `Connected` with
   `epoch: 0, request: 0, unanswered: 0` (`:1190`).

Epoch allocation: `start_stream` does `checked_add(1).and_then(NonZeroU32::new)` on the single
shared counter (`:1124`), stores it *before* the RPC (`:1129` — a refused/timed-out start
still consumes the epoch), builds `Config { stream, epoch }` (`:1130`). First start on a
connection gets epoch 1 regardless of stream. Exhaustion (`u32::MAX` reached) →
`Err("epoch exhausted")` (`:1128`), a plain string error: `retryable` false →
`Recovery::Manual` via `lost` (§12, LOW-3).

Phone transitions (trigger → effect):

| From | Trigger | To / effect | Site |
|---|---|---|---|
| `Idle` | `Command::Connect` and `connect()` Ok | `Authenticated` (`connected()` clears error/retry/attempt) | `:1461::Supervisor::command`, `:1339::Supervisor::connected` |
| `Idle` | `Command::Connect` and `connect()` Err | stays `Idle` (`retry` remains `None` — no retry is scheduled by this branch), `recovery = after(e, false)`, `error` set | `:1467` |
| `Authenticated` | `Command::Set` with mic/playback wanted, `apply()` opens audio | `Streaming` (derived when `media.audio.is_some()`) | `:1562::Supervisor::set` → `:1597::apply_settings` → `:953::Connected::apply` |
| `Streaming`/`Authenticated` | `Set` with neither direction wanted | `release()`: local stop RPCs + `Release{}` if owned; stays connected → `Authenticated` | `:954::Connected::apply`, `:924::Connected::release` |
| any connected | `Command::Stop` | `stop_wanting_audio`, `release()`; if release RPC fails, `connected = None` → `Idle` | `:1502::Supervisor::command` |
| any | `Command::Disconnect` | `stop_wanting_audio`, drop `Connected` (Drop closes connection `close::ENDED` "phone stopped", `:703::Connected::drop`) | `:1513` |
| any | cancel notify / `cancel()` | `stop_wanting_audio`, drop connected, clear error | `:1437::Supervisor::cancel`; `shut_down` additionally forces `Recovery::Manual` (`:1443`) |
| connected | connection event `Err` | `connection_failed` (below) | `:1811::run` |
| connected | `AudioDiscontinuity` (capture watchdog, §9.3) with <3 recoveries in 10 s window | in-place recovery: `media.clear()` + `apply(desired)`; on Ok, error cleared, state kept | `:1658::Supervisor::connection_failed` (`audio_recoveries` reset when `last_recovery.elapsed() > 10s`, `:1655`) |
| connected | error with `retryable`/`retry_anyway`, `desired.reconnect && active()` | `lost()` → `retry_soon()` (500 ms, attempt reset) → `Reconnecting` | `:1348::Supervisor::lost`, `:1334::retry_soon` |
| connected | close code `MOVED` | `stop_wanting_audio()` (deliberate), then immediate observer `connect()`; on Ok `connected = Some(observer)` with error cleared but desires stopped | `:1678`, `:1690::Supervisor::connection_failed` |
| connected | close code `FORGOTTEN` | `stop_wanting_audio()`, `Recovery::PairAgain` forced | `:1687` |
| connected | non-retryable error | `lost()` with `Recovery::Manual`, `retry = None` → derived `Idle` with `error` set; no timer ever fires until an external `Connect`/`Set`/`Address` command | `:1766::Supervisor::reconnect` gate, `:1275::Recovery::after` |
| `Reconnecting` | retry timer fires | `reconnect()`: `connect()` + `apply(desired)` raced against cancel | `:1745::Supervisor::reconnect`, `:1812` |
| `Reconnecting` | attempt fails, recovery still `Automatic` | exponential backoff (§9.4) | `:1770` |
| any with `active()` | `Command::Address{endpoint}` to a *reachable* new endpoint while connected elsewhere | handoff future started (`connect` to new address); old connection kept until handoff lands | `:1522::Supervisor::address`, `:1541` |
| handoff pending | handoff resolves Ok and target == current identity endpoint and not already there | replace `connected`; if `active()`, `apply(desired)` on the replacement (failure → `lost(e, false)`) | `:1628::Supervisor::handed_off` |
| any | `active()` false on `Set` while connected | `release()` then store desired settings | `:1604::Supervisor::apply_settings` |

`Command` set (`crates/phone/src/engine.rs:137::Command`): `Status, Connect, RefreshRoutes,
Forget, Address{endpoint}, Route{expected_revision, route}, Voice{expected_revision, voice},
Set{settings}, Stop, Disconnect`. `Set` is the only command raced against the cancel notify
(`:1563::Supervisor::set`).

### 9.3 Phone media dispatch (`Media`, `Outbox`, `Connected::event`)

`Media::event` (`crates/phone/src/engine.rs:549::Media::event`) selects between
`connection.read_datagram()` (`:551`) and the audio wake (`:558`,
`omamic_core::optional(audio.wake.wait())`):

- Datagram branch: `packet?` propagates connection errors (`:552`). The packet is queued
  only if `listening.is_some() && audio.is_some()` (`:553` →
  `audio.push_packet(&packet)` `:554`); otherwise it is silently discarded (no counter in
  `engine.rs`). Then `handoffs().await?` (`:556`).
- Wake branch: `ready?` propagates wake errors (`:559`), then `handoffs().await?` (`:560`).

`handoffs` (`:565::Media::handoffs`) — cancellation-safe by construction because state lives
in `Media`/`Outbox`, not in the future (comment `:579`):

- `audio.fault()` → `audio.silence()`, return `Ok` (capture silently dropped until the
  supervisor's `check_audio_devices` reacts) (`:569`).
- If `last_capture_at.elapsed() > 40ms`, `outbox.pending = None` (drop unsent packet) (`:575`).
- Loop bounded to 32 iterations (`:578` `for _ in 0..32`).
- Per iteration: flush pending packet first (`:582`); pull a capture block if none held
  (`:583`); block older than 40 ms → drop block, reset `captured_len`, drop pending,
  continue (`:593`); no encoder → drop block, continue (`:599`).
- Sample fill: `captured[captured_len]` index at `:606`, guarded by reset at `:625` after
  the full-frame fault checks at `:611` and `:621` (see Issue MEDIUM-1 for the residue path).
- On full frame (480): RMS stored (`:616`), `last_capture_at = now` (`:618`),
  `encode(..., limit)` with `limit = max_datagram_size().unwrap_or(0)` (`:619`),
  `outbox.pending = Some(len)` (`:626`), immediate `flush` + `adapt` (`:627`).
- `gap` block → `captured_len = 0` (`:586`).
- `Outbox::flush` (`:654::Outbox::flush`): `pending == None` → `Ok(true)`; else
  `sender.send(...)`, on `!sent` increments own `dropped += 1` (`:661`, plain `+=`, no
  saturating op), clears `pending` regardless of outcome (`:663`). `Media::clear` replaces
  the whole `MediaSender` (`:539`) but not the `Outbox.dropped` counter (`:641`).

`Connected::event` (`crates/phone/src/engine.rs:709::Connected::event`) adds, per call:

- Capture watchdog: deadline `last_capture_at + 3s`, armed only when
  `encoder.is_some() && audio.is_some()` (`:710`). Firing yields
  `Err(Failure::AudioDiscontinuity)` (`:715`) — the only receive-independent liveness signal
  for the *send* (mic) direction; there is no equivalent deadline for the *listening*
  direction.
- Control branch (`:718`): `request_id == 0` → `pushed()`; else if `unanswered > 0` →
  decrement and `Ok` (any id accepted, `:720`); else `Err(Failure::UnexpectedReply)`.
  `record?` propagates read/decode/poison errors as connection failure (`:718`).
- `pushed()` (`:749::Connected::pushed`): `Capabilities{desktop: Some}` updates
  `revision`/`desktop` and computes the one-shot `mic_lost` edge (`:755`, requires previous
  `mic_available != Some(false)`); `Error{RouteConflict}` → `capture_lost = true` (`:765`);
  anything else → `UnexpectedReply` error (`:768`).

`rpc_within` (`:775::Connected::rpc_within`): bumps request id (`:776`), writes record
(`:777`, write errors propagate), then loops selecting between deadline (`sleep(limit)`,
default 5 s via `rpc` `:772`), `control.read()`, and `media.event()` (`:812` — so audio keeps
flowing during RPCs). Timeout → `unanswered += 1`, `Err(ControlTimeout)` (`:784`); connection
stays up. A reply with `request_id == 0` is routed to `pushed()` and the loop continues
(`:790`). A reply whose id != current while `unanswered > 0` is consumed as a late reply
(decrement, continue, `:794`); otherwise `UnexpectedReply` (`:798`). `Status`/`Ownership`
replies update cached `revision`/`running`/`generation`/`owner`/`owned` (`:801`, `:805`)
before returning.

`Supervisor::observe` (`:1700`): every `OBSERVE_PERIOD = 1s` (`:676`), only when connected,
unowned, and no handoff (`:1407`), calls `rpc_within(GetOwnership, 1s)` and discards the
result with `let _ =` (`:1704`) — errors are never surfaced; connection death is detected
via `Connected::event` instead (comment `:1698`).

### 9.4 Reconnect/backoff, standby/sleep, `wake.rs` role

Backoff (phone, `crates/phone/src/engine.rs:1745::Supervisor::reconnect`):

- First retry after a loss: fixed 500 ms (`retry_soon`, `:1334`), and `attempt` reset to 0
  there (`:1335`) and on every successful `connected()` (`:1345`) and on `Address` retarget
  (`:1546`).
- Subsequent consecutive failures inside `reconnect()`: `attempt = (attempt + 1).min(5)`
  (`:1770`), delay `= (500ms << attempt).min(15000) + (u16 random % 250)ms` (`:1773`) —
  i.e. 1000, 2000, 4000, 8000, 15000 ms (+0..249 ms jitter). The cap is 15000 ms because
  `attempt` saturates at 5, so delays repeat at ≈15.0–15.25 s.
- Jitter source: `getrandom::fill(&mut [0u8; 2])` with the result discarded (`:1771`,
  `let _ =`); on fill failure the buffer stays zero → jitter 0 (deterministic fallback).
- **No maximum attempt count and no total-duration cap**: while `Recovery == Automatic` the
  loop retries forever (`:1766` only stops scheduling when recovery ≠ Automatic;
  `lost()` schedules only if `desired.reconnect && active()`, `:1352`).
- Cancel during an attempt: `Failure::Cancelled` → `stop_wanting_audio()`, no retry (`:1760`).

Standby/sleep: no standby state, no OS sleep/wake detection, and no power-related timer
exists in any assigned file (grep-verified absence of sleep-state handling beyond
`tokio::time::sleep_until` for the retry/capture deadlines). `SessionState::Idle` is a
derived display value (§9.2), not a standby mode. The desktop has no reconnect logic in
`stream.rs` at all: `serve()` returning is final for that connection; re-accepting is the
caller's job (cross-file `crates/desktop/src/server.rs:330::serve_connection`).

`wake.rs` role — it is **not** power wake/sleep detection. It is a real-time-safe coalescing
wakeup from audio callbacks (`crates/core/src/wake.rs:1`), two implementations:

Linux/Android variant (`Wake(Arc<File>)` over eventfd, `:13`):

- `try_new`: `eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC)` (`:26`); `< 0` → `last_os_error` (`:27`).
- `signal()`: writes `1u64`, retries only on `EINTR`; any other result (including `EAGAIN`
  when the counter saturates) breaks silently (`:34`, `:42`). No return value — write
  failures are unobservable to callers.
- `drain()`: reads 8 bytes; `read == 8` → `true` (`:57`); `EINTR` → retry (`:62`);
  `EAGAIN`/`EWOULDBLOCK` → `true` (nothing drained, reported as success, `:63`);
  other errors → `false` (`:66`); short/zero read → `false` (`:69`).
- `WakeListener::try_new` registers the fd with `tokio::io::unix::AsyncFd` (`:97`, `:102`).
- `wait()`: `fd.readable().await?` (`:111`), then `if drain() { guard.clear_ready() }`
  (`:112`) — if `drain()` returns `false`, readiness is *not* cleared, so the next `wait()`
  returns immediately again (busy-loop hazard, Issue LOW-4).

Non-Linux/Android variant (`Wake(Arc<tokio::sync::Notify>)`, `:76`): `signal()` is
`notify_one()` (`:84`); `wait()` awaits `notified()` (`:117`); there is no `drain()` method
on this variant (cfg asymmetry, `:50` vs `:84`).

Use sites in assigned files: desktop constructs `WakeListener::try_new(self.ports.wake.clone())?`
at `crates/desktop/src/stream.rs:203::Streaming::serve` (failure is fatal to the session)
and selects on `wake.wait()` at `:239`; phone selects on
`optional(self.audio.as_ref().map(|audio| audio.wake.wait()))` at
`crates/phone/src/engine.rs:558::Media::event`. (The producing callbacks that call
`signal()` live in desktop/phone audio code outside this assignment.)

## 10. Keepalive and timeout inventory

QUIC-level (both directions, from `limits()`, `crates/core/src/transport.rs:72`):

- Ping keepalive interval: 3 s (`:86::limits::keep_alive_interval`). Quinn sends a PING when
  the connection has been idle for this interval (config value only; frame mechanics are
  quinn-internal and not in assigned files).
- Idle timeout: 10 s (`:81`) — a peer silent for >10 s (despite 3 s pings attempting to
  refresh it) is declared timed out.

Application-level: **none in assigned files.** There is no ping/pong message variant in
`Message` (`crates/core/src/protocol.rs:160`), and no timer in `stream.rs` or `engine.rs`
that sends a periodic no-op record. The 1 s `GetOwnership` observe poll
(`crates/phone/src/engine.rs:676::OBSERVE_PERIOD`, `:1704::Supervisor::observe`) is ownership
refresh for unowned phones only, its errors are swallowed (`:1704`), and it does not run
when the phone owns the audio (`:1407` guard) or on the desktop side at all. Liveness on an
established connection therefore rests entirely on the QUIC 3 s/10 s pair above plus the
first-record deadlines in §7.1.

Timeout table (all values exact):

| What | Duration | Site |
|---|---|---|
| QUIC idle timeout | 10 s | `crates/core/src/transport.rs:81::limits` |
| QUIC keep-alive ping | 3 s | `crates/core/src/transport.rs:86::limits` |
| Control write timeout | 5 s (then poison) | `crates/core/src/transport.rs:369::Control::write` |
| Control first-record first-byte | 5 s (`CONTROL_READ_TIMEOUT` `:333`) | `crates/core/src/transport.rs:385::Control::read` |
| Control record completion from first byte | 5 s | `crates/core/src/transport.rs:436::Control::fill_to` |
| Control incoming-record rate | >32 records / 1 s window → poison | `crates/core/src/transport.rs:410::Control::read_before` |
| Phone RPC reply wait (`rpc`) | 5 s | `crates/phone/src/engine.rs:772::Connected::rpc` |
| Phone observe RPC wait | 1 s (`OBSERVE_PERIOD`) | `crates/phone/src/engine.rs:676`, `:1704` |
| Phone QUIC connect | 5 s | `crates/phone/src/engine.rs:1167::connect` |
| Phone capture watchdog | 3 s since last frame | `crates/phone/src/engine.rs:710::Connected::event` |
| Phone stale capture block / unsent packet | 40 ms | `crates/phone/src/engine.rs:575`, `:593::Media::handoffs` |
| Desktop stale demand | 40 ms | `crates/desktop/src/stream.rs:824::Streaming::fill_demand` |
| Desktop `fill_mic` budget | 40 ms | `crates/desktop/src/stream.rs:837::Streaming::fill_demand` |
| Desktop stale capture first frame | 40 ms | `crates/desktop/src/stream.rs:869::Streaming::send_capture` |
| Desktop first stream accept + first record | 5 s each (cross-file) | `crates/desktop/src/server.rs:352`, `:353` |
| Pairing approval window | 60 s (`APPROVAL_WINDOW`); phone allow = window + 10 s (cross-file `crates/phone/src/pairing.rs:294`) | `crates/core/src/protocol.rs:14::APPROVAL_WINDOW` |
| Audio discontinuity in-place recoveries | <3 per 10 s window | `crates/phone/src/engine.rs:1655::Supervisor::connection_failed` |
| Reconnect backoff | 500 ms, then 1000/2000/4000/8000/15000 ms + 0..249 ms jitter, unbounded attempts | `crates/phone/src/engine.rs:1334`, `:1770` |

## 11. Error propagation matrix

K = kills connection/session (propagated with `?` to the serve loop / supervisor);
D = dropped silently at that site; R = replied with protocol `Error{code}`, session continues.

| Failure | Desktop (`stream.rs`) | Phone (`engine.rs`) |
|---|---|---|
| Control JSON decode error (bad JSON, unknown variant, version ≠1, oversized) | K — `Control::read_before` poisons (`crates/core/src/transport.rs:421`), `request?` exits serve (`crates/desktop/src/stream.rs:234`) | K — `record?` (`crates/phone/src/engine.rs:718`, `:789`) → `connection_failed` |
| Length prefix 0 or >65536 | K (poison, `"control length"`, `crates/core/src/transport.rs:405`) | K (same path) |
| Rate >32 records/s | K (poison `"control rate"`, `crates/core/src/transport.rs:415`) | K (same path) |
| Stream EOF (peer half-close of recv) | K (`"control closed"` poison `:458`, then `:234`) | K (same) |
| Stream write error / 5 s write timeout | K (poison `:371`/`:376`; surfaces at next `reply`/`publish_voice_runtime` `:244`/`:266`) | K at that RPC (`:777` `await?`) — except swallowed in `observe` (`:1704`), where the *next* `Connected::event` read hits the poison and kills |
| Record stalls >5 s after first byte | K — `Elapsed` propagates (`crates/desktop/src/stream.rs:234`) even though framing is preserved in `Control` | K via `record?` (`:718`/`:789`); in `observe` swallowed (`:1704`) but next event-loop read repeats it |
| Known message, wrong state (e.g. `Stop{Mic}` during mic start) | R — `Error{Busy}` (`crates/desktop/src/stream.rs:678`), session continues | n/a |
| Known message unsupported by streaming handler (`Pair*`, `Status`, `Acquire` pre-ownership) | R — `Error{Unsupported}` (`crates/desktop/src/stream.rs:570`) | `Status`/`Ownership` replies cached (`:801`/`:805`); unexpected types → `UnexpectedReply` K (`:798`) |
| `Start` refused (epoch, mic unavailable, busy) | R — `Error{code}` (`crates/desktop/src/stream.rs:580` closure) | `Ok(Err(code))` → `direction_errors[stream] = ComputerRefused` (`crates/phone/src/engine.rs:1028::Connected::run_streams`), direction disabled, connection survives |
| Datagram read (QUIC) error | K — `datagram?` (`crates/desktop/src/stream.rs:238`) | K — `packet?` (`crates/phone/src/engine.rs:552`) |
| Datagram content invalid (header parse, timestamp discontinuity, bad redundant tail) | **D** — `let _ = receiver.push(...)` (`crates/desktop/src/stream.rs:794::Streaming::datagram`); no log, no counter | **D** — queued then `let _ = receiver.push(...)` in audio callback (cross-file `crates/phone/src/audio.rs:386`); oversized (>1100) dropped at queue (`:253`); packets arriving while not listening / no audio dropped at `crates/phone/src/engine.rs:553` |
| Datagram before any `Start` (no receiver) | D — early `return Ok(())` (`crates/desktop/src/stream.rs:790`) | D (see above) |
| Encoder encode error (frame/limit) | K — `encoder.encode(...)?` (`crates/desktop/src/stream.rs:885`) | K — `e.encode(...)?` (`crates/phone/src/engine.rs:620`) → connection loss path |
| `MediaSender` path-limit error | K — `sender.send(...).await?` (`crates/desktop/src/stream.rs:886`) | K — `flush(...).await?` (`crates/phone/src/engine.rs:582`, `:627`) |
| `MediaSender` all slots busy | D (counted in dead counter) + `adapt(false)` bitrate step (cross-file codec `:84`) | D (`outbox.dropped += 1` `:661`, surfaced as `transport_drops` `:1394`) + `adapt(false)` |
| Audio device fault (phone) | n/a | D at handoff (`silence()`, `Ok`, `:569`) then supervisor `check_audio_devices` applies new desired state (`:1708`, `:1726`) |
| Capture discontinuity (phone, incl. 3 s watchdog) | n/a | K for that `Connected` pass → in-place recovery (≤3/10 s) or `lost()` (`:1654`) |
| Route persist failure (desktop `ApplySettings`) | **D-with-success-reply** — warning log only, `Status` still replied (`crates/desktop/src/stream.rs:476`) | sees success `Status`; route resurrects old value after desktop restart (persisted revision was still bumped in-session, `:482`) |
| Voice persist failure | R — `Error{Invalid}` (`crates/desktop/src/stream.rs:351`) | `ComputerRefused{Invalid}` direction error via `voice` match (`crates/phone/src/engine.rs:902`) |
| Mic worker prepare failure | R — `Error{Invalid}` (`crates/desktop/src/stream.rs:291`) | `direction_errors[Mic]`, mic direction disabled (`:1029`) |
| Capture lost mid-listen (desktop) | D-with-recovery — `lose_capture` → `Reopen` once, then waits for outputs change (`crates/desktop/src/stream.rs:892`, `:904`); session stays `running` | hears silence; no phone-side playback watchdog exists (§9.3) |
| Virtual mic vanishes mid-stream | D-with-transition — mic direction stopped, control/listening survive (`crates/desktop/src/stream.rs:806`); push announces `mic_available=false` (`:318`), phone stops its mic (`crates/phone/src/engine.rs:740::Connected::stop_microphone`) | handled via `mic_lost` edge (`:755`) |
| Peer application close `FAILED` (1) | — (desktop sends it, cross-file `crates/desktop/src/server.rs:341`) | Manual recovery (not `retryable`, `:1222`), no auto-retry |
| Peer application close `ENDED` (0) | — | Retryable → automatic reconnect if desired (`:1222`, `:1352`) |
| Peer application close `MOVED` (0x20) | — | Deliberate: desires stopped, observer reconnect (`:1678`, `:1690`) |
| Peer application close `FORGOTTEN` (0x21) | — | Deliberate: desires stopped, `PairAgain` (`:1687`) |
| Peer application close `STORAGE` (0x22) | — (sent only by pairing path, cross-file `crates/desktop/src/pairing.rs:224`) | Manual (generic non-retryable `ApplicationClosed`, `:1222`) |
| ALPN mismatch (transport code 0x178) | — | `Failure::ProtocolMismatch` (`:1174`); not in `retryable` list → Manual unless `retry_anyway` |

## 12. Ambiguities and dead code noted (not raised as issues)

- [UNVERIFIED / AMBIGUOUS] `crates/phone/src/engine.rs:765::Connected::pushed` handles a
  pushed (id 0) `Error{RouteConflict}`, but no desktop id-0 `Error` send site exists in
  `crates/desktop/src/stream.rs` (only `Capabilities` pushes at `:318`, `:461`, `:493`).
  Sender may exist outside `stream.rs`; not verifiable within assignment.
- [DEAD CODE] `crates/core/src/transport.rs:506::MediaSender::dropped` counter/getter —
  incremented at `:534`, never read anywhere under `crates/` (grep-verified). The phone's
  parallel `Outbox.dropped` (`crates/phone/src/engine.rs:641`) is the one surfaced in
  `Status.transport_drops` (`:1394`). Desktop transport drops are therefore unobservable
  except through encoder bitrate adaptation.
- [UNVERIFIED / AMBIGUOUS] The comment at `crates/core/src/session.rs:113` ("Epochs only
  move forward so a stale Start from before a reconnect cannot resurrect an old stream")
  describes the per-connection `Session`; because the desktop builds a fresh `Session` per
  connection (`crates/desktop/src/stream.rs:181`) and the phone resets its epoch counter per
  `Connected` (`crates/phone/src/engine.rs:1192`), cross-connection epoch monotonicity is
  *not* provided by this mechanism — it is provided by QUIC connection separation. The
  comment is accurate only within one connection.
- [STUB] `crates/core/src/wake.rs:74` non-Linux/Android `Wake` wraps
  `tokio::sync::Notify` and has no `drain()` (the Linux `drain` at `:50` is cfg-gated);
  `WakeListener::wait` branches at `:108` accordingly. This is a complete alternative
  implementation, not a stub, but callers must not assume `drain` exists off Linux/Android.

## Issues & Risks Found

- **[HIGH] Receiver decode errors silently swallowed on both media directions** (`crates/desktop/src/stream.rs:794::Streaming::datagram`)
  - **Severity:** HIGH
  - **What happens:** Desktop: `let _ = receiver.push(datagram, self.origin.elapsed().as_secs_f64());` discards every `Err` from `Receiver::push`, which includes `Header::parse` failures (wrong version/flags/stream/epoch, `crates/core/src/protocol.rs:121::Header::parse`), `"timestamp discontinuity"` (cross-file `crates/core/src/media/receiver.rs:178`), and malformed redundant tails (cross-file `crates/core/src/media/codec.rs:30::payload_parts`). Phone: packets are queued at `crates/phone/src/engine.rs:554::Media::event` and the audio callback likewise does `let _ = receiver.push(...)` (cross-file `crates/phone/src/audio.rs:386`); packets arriving while `listening.is_none()` or `audio.is_none()` are discarded at `crates/phone/src/engine.rs:553` with no counter. Neither side logs or counts these drops in assigned code.
  - **Trigger / Impact:** Any persistent header/timestamp desync — e.g. an encoder restarted with a new epoch while the peer receiver still holds the old `Config`, or a timestamp stride bug — blackholes that audio direction for the rest of the session while `Status.running` still reports the stream up. The phone's only media watchdog covers the send (capture) direction (`crates/phone/src/engine.rs:710::Connected::event`, armed only when `encoder.is_some()`); a dead listening direction has no detector, and the desktop has no receive-health check at all. Failure mode presented to the user: connected, "streaming", silence.

- **[MEDIUM] Phone `captured_len == FRAME` residue can panic on the next handoff** (`crates/phone/src/engine.rs:606::Media::handoffs`)
  - **Severity:** MEDIUM
  - **What happens:** `self.captured[self.captured_len] = sanitize(s)` (`:606`) is only safe while `captured_len < 480` (`FRAME`). The reset `self.captured_len = 0` sits at `:625`, *after* both full-frame fault checks (`:611` pre-encode and `:621` post-encode), which `return Err(Failure::AudioDiscontinuity)` with `captured_len == 480` and the current `capture_block` still held. Most callers then clear or drop the `Media` (`connection_failed` in-place recovery `media.clear()` at `:1663`, or `lost()` dropping `Connected` at `:1351`), but two swallow the error and keep the same `Media`: `Supervisor::observe` (`let _ = c.rpc_within(...)` at `:1704`, where `media.event()` runs inside `rpc_within` at `:812`) and `Command::RefreshRoutes` (error stored to `self.error` only, `:1454`). On the next `handoffs`, if the retained block is still ≤40 ms old (`:593` stale check) and `audio.fault()` has cleared in the meantime (fault is device `info().error != 0`, cross-file `crates/phone/src/audio.rs:232::Audio::fault`; whether/when that clears spontaneously is [UNVERIFIED] in this assignment), execution reaches `captured[480]` — an out-of-bounds panic that unwinds the supervisor task.
  - **Trigger / Impact:** Transient audio-device fault exactly at a full-frame boundary, followed within ~40 ms by an observe tick or a `RefreshRoutes` command, with the device error clearing before the next handoff. Result: engine task panic instead of the designed discontinuity recovery; session dies without `connection_failed` handling.

- **[MEDIUM] `MediaSender` path-limit error kills the session instead of dropping one frame** (`crates/core/src/transport.rs:511::MediaSender::send`)
  - **Severity:** MEDIUM
  - **What happens:** `packet.len() > connection.max_datagram_size().unwrap_or(0).min(MAX_DATAGRAM)` returns hard `Err("path datagram limit")` (`:517`), distinct from the congestion path `Ok(false)` (`:535`) that callers feed to `encoder.adapt(sent)` (`crates/desktop/src/stream.rs:887`, `crates/phone/src/engine.rs:627`). Both callers propagate with `?` (`crates/desktop/src/stream.rs:886`, `crates/phone/src/engine.rs:659::Outbox::flush`), terminating the serve loop / connection. The limit is sampled per packet at `crates/desktop/src/stream.rs:884` / `crates/phone/src/engine.rs:619` with `unwrap_or(0)`, so a peer advertising no datagram size — or any shrink of the advertised size between encode and send — errors every packet.
  - **Trigger / Impact:** Path MTU / peer transport-parameter change mid-session, or a same-ALPN peer build that does not enable datagrams. One frame's worth of condition escalates to full session teardown, whereas dropped-slot congestion (the common case) is handled gracefully.

- **[MEDIUM] Control record 5-second completion deadline permanently wedges preserved framing** (`crates/core/src/transport.rs:436::Control::fill_to`)
  - **Severity:** MEDIUM
  - **What happens:** Once any byte arrives, `started` is stamped once (`:464`) and never re-stamped until a record completes (`:427` resets it only on success). Every subsequent `fill_to` computes `record_deadline = started + 5s` (`:436`); after that instant `timeout_at` elapses immediately, returns `Err(Elapsed)` *without* poisoning (`:453`), and keeps the stale `started`. Retrying the read on the same `Control` can therefore never make progress again — the partial-framing preservation the code is built around (`:400` comment, `:342` field) is defeated by the absolute deadline. Both serve loops propagate the first such error as fatal (`crates/desktop/src/stream.rs:234`, `crates/phone/src/engine.rs:718`).
  - **Trigger / Impact:** A record whose bytes trickle or stall >5 s mid-record (congested link, peer descheduled, flow-control pause) — after which the connection cannot recover even if the peer resumes sending, because all later reads instant-timeout. Recovery requires full reconnect; on the phone the swallowed-observe path (`crates/phone/src/engine.rs:1704`) spins `rpc_within` timeouts until `Connected::event`'s read also faults.

- **[MEDIUM] Desktop route-apply persistence failure is reported to the phone as success** (`crates/desktop/src/stream.rs:476::Streaming::route_finished`)
  - **Severity:** MEDIUM
  - **What happens:** In the `RouteWork::Apply` completion arm, `if let Err(error) = persisted { warning!(...) }` (`:476`) logs and continues: the route is installed (`:480`), the in-session revision is bumped (`:482`), `MediaSender` is reset (`:484`), and a success `Status` is replied (`:485`). The symmetric voice path returns `Error{Invalid}` on persist failure (`crates/desktop/src/stream.rs:350::Streaming::voice_step`).
  - **Trigger / Impact:** Disk/settings write failure during `ApplySettings`. The phone shows the new route and stores the bumped revision; after a desktop restart the old persisted route returns with no error ever having been surfaced on either side.

- **[MEDIUM] Deferred mic/voice preparation has no timeout or cancellation in `stream.rs`** (`crates/desktop/src/stream.rs:210::Streaming::serve`)
  - **Severity:** MEDIUM
  - **What happens:** `MicStart.worker` (`spawn_blocking` at `:599`) and `VoiceChange` tasks (`spawn_blocking` at `:726`) are awaited in select branches (`:210`, `:218`) with no `tokio::time::timeout` in `stream.rs`. While `mic_start` is pending, `Stop{Mic}` is refused with `Busy` (`:677`), so the phone cannot cancel a stuck start; its `Start` RPC times out at 5 s (`crates/phone/src/engine.rs:772`) and the epoch is already consumed (`crates/phone/src/engine.rs:1129`). (Route-work tasks, by contrast, carry internal 2–3 s timeouts in the server layer — cross-file `crates/desktop/src/server.rs:672`, `:699`, `:760`.) Whether `Worker::try_new`/`Worker::warm` can actually hang is [UNVERIFIED] here (desktop audio code, other subagent).
  - **Trigger / Impact:** A wedged voice-worker preparation leaves the deferred `Start`/`ApplyVoice` reply unsent indefinitely and `Stop` refused, until the peer disconnects (which exits via the datagram/control error branches, `:234`/`:238`). Phone-side, repeated RPC cycles burn `unanswered` counts (§9.3) against a session that cannot answer.

- **[LOW] Phone consumes any reply as "late" while `unanswered > 0`, masking desync** (`crates/phone/src/engine.rs:720::Connected::event`)
  - **Severity:** LOW
  - **What happens:** Both `Connected::event` (`:720`) and `rpc_within` (`:794`) accept *any* non-zero `request_id` as the awaited late reply when `unanswered > 0`, decrementing a bare counter without comparing ids. Correctness rests entirely on the comment's invariant that desktop replies are strictly ordered and exactly-once (`crates/phone/src/engine.rs:683`); the desktop does hold deferred replies (`MicStart` `:300`, `VoiceChange`) that are written later than replies to subsequent requests can be (`stream.rs` keeps reading control while they pend, branch guard at `:233` only excludes `route_work`).
  - **Trigger / Impact:** A deferred `Start` reply plus a timed-out RPC interleaving can assign the late reply to the wrong wait, after which the genuine reply arrives with `unanswered == 0` and is treated as `UnexpectedReply`, tearing down a healthy connection (`:798`, `:724`).

- **[LOW] Biased select lets a datagram backlog starve the audio wake branch** (`crates/desktop/src/stream.rs:238::Streaming::serve`)
  - **Severity:** LOW
  - **What happens:** `tokio::select!` is `biased` (`:208`) with the datagram branch (7th, `:238`) polled before `wake.wait()` (8th, `:239`). Each loop iteration processes exactly one datagram; while the QUIC receive buffer (35200 bytes ≈ 32 maximal packets, `crates/core/src/transport.rs:76`) is continuously non-empty, the wake branch is never selected.
  - **Trigger / Impact:** Catch-up burst after any stall longer than the mic packet period (10 ms): up to 32 queued datagrams are drained before one `audio_ready` pass runs, delaying `send_capture`/`fill_demand` by that drain and letting capture demand go stale (40 ms discard at `:824`). Bounded by the fixed buffer, hence LOW; a sustained flood at/above loop speed from the paired phone extends it indefinitely.

- **[LOW] `WakeListener::wait` does not clear readiness when `drain()` fails** (`crates/core/src/wake.rs:112::WakeListener::wait`)
  - **Severity:** LOW
  - **What happens:** Linux/Android `wait()` clears the `AsyncFd` guard only `if self.fd.get_ref().drain()` (`:112`); `drain()` returns `false` on non-`EAGAIN` read errors and on short reads (`:66`, `:69`). The guard then stays ready, so every subsequent `wait()` returns `Ok(())` immediately without any actual wakeup; both consumers treat that as an audio-ready event (`crates/desktop/src/stream.rs:239`, `crates/phone/src/engine.rs:558`) and loop at full speed. Conversely `EAGAIN` (nothing to drain) returns `true` (`:63`), clearing readiness for a wakeup that never arrived — harmless here because the branches re-check their queues.
  - **Trigger / Impact:** eventfd read error (descriptor closed under the listener, or a partial read). Result is a busy-spin of the serve loop burning CPU until connection teardown; no error is ever propagated because `wait()` itself returns `Ok`.

- **[LOW] Reconnect retries are unbounded and jitter failure is silent** (`crates/phone/src/engine.rs:1770::Supervisor::reconnect`)
  - **Severity:** LOW
  - **What happens:** `attempt = (attempt + 1).min(5)` (`:1770`) caps the *delay* at 15000 ms but nothing caps the *count*: while `Recovery::Automatic` (`:1766`) and the user wants audio (`desired.reconnect && active()`, `:1352`), attempts repeat every ≈15 s forever. Jitter comes from `getrandom::fill(&mut random)` whose result is discarded (`let _ =`, `:1772`); on failure `random` stays `[0; 2]` and jitter is deterministically 0.
  - **Trigger / Impact:** Desktop powered off / unreachable network with the phone left wanting audio: indefinite 15 s-period connection attempts (radio wakeups) for the life of the session, or perfectly synchronized retries after a mass outage if the RNG fill fails.

- **[LOW] Application-close `FAILED`/`STORAGE` never auto-reconnect** (`crates/phone/src/engine.rs:1222::retryable`)
  - **Severity:** LOW
  - **What happens:** `retryable` returns true for `ApplicationClosed` only when the code is `close::ENDED` (0) (`:1222`). The desktop closes every failed session with `close::FAILED` (1) (cross-file `crates/desktop/src/server.rs:341`) and the pairing path uses `close::STORAGE` (0x22) (cross-file `crates/desktop/src/pairing.rs:224`); both therefore land in `Recovery::Manual` (`:1275`) with `retry = None`, and no timer or further attempt occurs until the user issues `Connect`/`Set`/`Address`.
  - **Trigger / Impact:** Any transient desktop-side session error (the common `FAILED` path) leaves the phone parked in derived `Idle` (`:1367`) with an error string, despite the network and desktop being healthy seconds later. `ENDED` — the clean phone-initiated close — is the only application-close code that self-heals.

- **[LOW] Protocol comment claims the redundant flag is set on every packet; the encoder sets it conditionally** (`crates/core/src/protocol.rs:89::FLAG_REDUNDANT`)
  - **Severity:** LOW
  - **What happens:** The doc comment at `crates/core/src/protocol.rs:89` states "the fork sets the flag on every packet." The encoder actually sets `redundant` only when a previous frame exists *and* fits: `previous.is_some_and(|(len, _)| HEADER + size + 2 + len <= limit)` (cross-file `crates/core/src/media/codec.rs:129::Encoder::encode`); the first packet of a stream always has it clear (cross-file test `crates/core/src/media/codec.rs:269`). Receivers correctly branch on the bit (`crates/core/src/protocol.rs:137::Header::parse`), so this is a comment/code contradiction without wire impact.
  - **Trigger / Impact:** A future implementer trusting the comment and ignoring the bit would mis-slice every first/tight packet; current code is unaffected.

- **[LOW] Epoch exhaustion parks the phone in `Manual` recovery** (`crates/phone/src/engine.rs:1124::Connected::start_stream`)
  - **Severity:** LOW
  - **What happens:** `checked_add(1).and_then(NonZeroU32::new)` fails only at `u32::MAX` (`:1126`), yielding plain `Err("epoch exhausted")` (`:1128`). That error is not matched by `retryable` (§9.2), so `Recovery::after` yields `Manual` and no retry is scheduled; recovery requires a fresh connection (epoch counter resets per `Connected`, `:1192`) triggered manually.
  - **Trigger / Impact:** 2³² stream starts on one connection — practically unreachable (would take >1 year of 100 starts/s) — after which the phone silently stops offering streams until reconnected. Recorded because the failure is permanent-in-state rather than a wrap to a fresh epoch range.
