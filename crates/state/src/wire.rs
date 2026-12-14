//! Wire protocol v3: statically separated client requests, server replies
//! (always carrying a nonzero `ReqId`) and server pushes (no id at all), so
//! `request_id == 0` is unrepresentable for requests. Frames are a u32
//! length prefix plus JSON envelope `{"version":3,"record":…}`.
use crate::types::{
    Code, DesktopRoutes, DeviceId, DisplayName, Epoch, Generation, PairToken, ReqId, Revision,
    Route, Stream, VoiceSettings,
};
use serde::{Deserialize, Serialize};

pub const VERSION: u8 = 3;
pub const ALPN: &[u8] = b"omamic/3";
pub const DEFAULT_PORT: u16 = 47165;
pub const MAX_CONTROL: usize = 65536;
pub const HEADER: usize = 20;
pub const MAX_DATAGRAM: usize = 1100;
pub const FRAME: usize = 480;
pub const APPROVAL_WINDOW_MS: u64 = 60_000;

/// The two stream epochs a desktop reports as running. Separate slots make
/// a Playback epoch in the Mic slot unrepresentable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunningStreams {
    pub mic: Option<Epoch>,
    pub playback: Option<Epoch>,
}
impl RunningStreams {
    pub fn epoch(self, stream: Stream) -> Option<Epoch> {
        match stream {
            Stream::Mic => self.mic,
            Stream::Playback => self.playback,
        }
    }
    pub fn with_stream(mut self, stream: Stream, epoch: Option<Epoch>) -> Self {
        match stream {
            Stream::Mic => self.mic = epoch,
            Stream::Playback => self.playback = epoch,
        }
        self
    }
}

/// Who holds the audio. `owned = true` with `owner = None` (and every other
/// inconsistent pairing from v2) is unrepresentable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnershipState {
    Free,
    OwnedBySelf,
    OwnedByOther { owner: DisplayName },
}

/// Audio ownership plus the generation a takeover must expect.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ownership {
    pub generation: Generation,
    pub state: OwnershipState,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnedByOtherPayload {
    owner: DisplayName,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum OwnershipStateShadow {
    Free,
    OwnedBySelf,
    OwnedByOther(OwnedByOtherPayload),
}
impl<'de> Deserialize<'de> for OwnershipState {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match OwnershipStateShadow::deserialize(deserializer)? {
            OwnershipStateShadow::Free => OwnershipState::Free,
            OwnershipStateShadow::OwnedBySelf => OwnershipState::OwnedBySelf,
            OwnershipStateShadow::OwnedByOther(payload) => OwnershipState::OwnedByOther {
                owner: payload.owner,
            },
        })
    }
}
impl Ownership {
    pub fn owned_by_self(&self) -> bool {
        matches!(self.state, OwnershipState::OwnedBySelf)
    }
    pub fn owner_name(&self) -> Option<&DisplayName> {
        match &self.state {
            OwnershipState::OwnedByOther { owner } => Some(owner),
            _ => None,
        }
    }
}

/// Terminal outcome of pairing, emitted only after a durable commit or a
/// terminal rejection. It is never a provisional acknowledgement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairFinalOutcome {
    Committed,
    Declined,
    Busy,
    Full,
    Expired,
    Cancelled,
}

/// Messages a phone sends to a desktop.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", content = "payload")]
pub enum ClientMessage {
    GetState {},
    GetOwnership {},
    Capabilities {},
    Acquire {
        expected_generation: Option<Generation>,
    },
    Release {},
    Start {
        stream: Stream,
        epoch: Epoch,
    },
    Stop {
        stream: Stream,
    },
    ApplyRoute {
        expected_revision: Revision,
        route: Route,
    },
    ApplyVoice {
        expected_revision: Revision,
        voice: VoiceSettings,
    },
    Unpair {},
    PairRequest {
        id: DeviceId,
        name: DisplayName,
        commitment: [u8; 32],
        token: Option<PairToken>,
    },
    PairReveal {
        nonce: [u8; 32],
    },
    PairConfirm {
        id: DeviceId,
        accepted: bool,
    },
}

/// Server answers to a client request; always paired with its `ReqId`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", content = "payload")]
pub enum ServerReply {
    PairNonce {
        nonce: [u8; 32],
    },
    /// Provisional: the desktop is asking the person, nothing is committed.
    PairAwaitingConfirm {
        id: DeviceId,
    },
    PairFinal {
        id: DeviceId,
        outcome: PairFinalOutcome,
    },
    Capabilities {
        desktop: Option<DesktopRoutes>,
    },
    Status {
        revision: Revision,
        running: RunningStreams,
    },
    Ownership(Ownership),
    Error {
        code: Code,
    },
}

/// Unsolicited server messages; never paired with a request id.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", content = "payload")]
pub enum ServerPush {
    DesktopRoutes(DesktopRoutes),
    Ownership(Ownership),
    Status {
        revision: Revision,
        running: RunningStreams,
    },
    Error {
        code: Code,
    },
    PairFinal {
        id: DeviceId,
        outcome: PairFinalOutcome,
    },
}

/// A client request on the wire.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientRecord {
    pub id: ReqId,
    pub message: ClientMessage,
}
impl ClientRecord {
    pub fn new(id: ReqId, message: ClientMessage) -> Self {
        Self { id, message }
    }
}

/// A server message on the wire: a reply to a request, or a push.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum ServerRecord {
    Reply { id: ReqId, message: ServerReply },
    Push { message: ServerPush },
}

// Strict payload decoding: serde's `deny_unknown_fields` is not available on
// enum variants, so each message enum deserializes through a shadow whose
// payloads are `deny_unknown_fields` structs. Unknown fields anywhere in a
// payload are therefore rejected, while serialization stays derived.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyPayload {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AcquirePayload {
    expected_generation: Option<Generation>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartPayload {
    stream: Stream,
    epoch: Epoch,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StopPayload {
    stream: Stream,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyRoutePayload {
    expected_revision: Revision,
    route: Route,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyVoicePayload {
    expected_revision: Revision,
    voice: VoiceSettings,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairRequestPayload {
    id: DeviceId,
    name: DisplayName,
    commitment: [u8; 32],
    token: Option<PairToken>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairRevealPayload {
    nonce: [u8; 32],
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairConfirmPayload {
    id: DeviceId,
    accepted: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairNoncePayload {
    nonce: [u8; 32],
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairAwaitingConfirmPayload {
    id: DeviceId,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairFinalPayload {
    id: DeviceId,
    outcome: PairFinalOutcome,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CapabilitiesPayload {
    desktop: Option<DesktopRoutes>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusPayload {
    revision: Revision,
    running: RunningStreams,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ErrorPayload {
    code: Code,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplyPayload {
    id: ReqId,
    message: ServerReply,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PushPayload {
    message: ServerPush,
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "payload")]
enum ClientMessageShadow {
    GetState(EmptyPayload),
    GetOwnership(EmptyPayload),
    Capabilities(EmptyPayload),
    Acquire(AcquirePayload),
    Release(EmptyPayload),
    Start(StartPayload),
    Stop(StopPayload),
    ApplyRoute(ApplyRoutePayload),
    ApplyVoice(ApplyVoicePayload),
    Unpair(EmptyPayload),
    PairRequest(PairRequestPayload),
    PairReveal(PairRevealPayload),
    PairConfirm(PairConfirmPayload),
}
impl<'de> Deserialize<'de> for ClientMessage {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match ClientMessageShadow::deserialize(deserializer)? {
            ClientMessageShadow::GetState(_) => ClientMessage::GetState {},
            ClientMessageShadow::GetOwnership(_) => ClientMessage::GetOwnership {},
            ClientMessageShadow::Capabilities(_) => ClientMessage::Capabilities {},
            ClientMessageShadow::Acquire(p) => ClientMessage::Acquire {
                expected_generation: p.expected_generation,
            },
            ClientMessageShadow::Release(_) => ClientMessage::Release {},
            ClientMessageShadow::Start(p) => ClientMessage::Start {
                stream: p.stream,
                epoch: p.epoch,
            },
            ClientMessageShadow::Stop(p) => ClientMessage::Stop { stream: p.stream },
            ClientMessageShadow::ApplyRoute(p) => ClientMessage::ApplyRoute {
                expected_revision: p.expected_revision,
                route: p.route,
            },
            ClientMessageShadow::ApplyVoice(p) => ClientMessage::ApplyVoice {
                expected_revision: p.expected_revision,
                voice: p.voice,
            },
            ClientMessageShadow::Unpair(_) => ClientMessage::Unpair {},
            ClientMessageShadow::PairRequest(p) => ClientMessage::PairRequest {
                id: p.id,
                name: p.name,
                commitment: p.commitment,
                token: p.token,
            },
            ClientMessageShadow::PairReveal(p) => ClientMessage::PairReveal { nonce: p.nonce },
            ClientMessageShadow::PairConfirm(p) => ClientMessage::PairConfirm {
                id: p.id,
                accepted: p.accepted,
            },
        })
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "payload")]
enum ServerReplyShadow {
    PairNonce(PairNoncePayload),
    PairAwaitingConfirm(PairAwaitingConfirmPayload),
    PairFinal(PairFinalPayload),
    Capabilities(CapabilitiesPayload),
    Status(StatusPayload),
    Ownership(Ownership),
    Error(ErrorPayload),
}
impl<'de> Deserialize<'de> for ServerReply {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match ServerReplyShadow::deserialize(deserializer)? {
            ServerReplyShadow::PairNonce(p) => ServerReply::PairNonce { nonce: p.nonce },
            ServerReplyShadow::PairAwaitingConfirm(p) => {
                ServerReply::PairAwaitingConfirm { id: p.id }
            }
            ServerReplyShadow::PairFinal(p) => ServerReply::PairFinal {
                id: p.id,
                outcome: p.outcome,
            },
            ServerReplyShadow::Capabilities(p) => ServerReply::Capabilities { desktop: p.desktop },
            ServerReplyShadow::Status(p) => ServerReply::Status {
                revision: p.revision,
                running: p.running,
            },
            ServerReplyShadow::Ownership(ownership) => ServerReply::Ownership(ownership),
            ServerReplyShadow::Error(p) => ServerReply::Error { code: p.code },
        })
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "payload")]
enum ServerPushShadow {
    DesktopRoutes(DesktopRoutes),
    Ownership(Ownership),
    Status(StatusPayload),
    Error(ErrorPayload),
    PairFinal(PairFinalPayload),
}
impl<'de> Deserialize<'de> for ServerPush {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match ServerPushShadow::deserialize(deserializer)? {
            ServerPushShadow::DesktopRoutes(routes) => ServerPush::DesktopRoutes(routes),
            ServerPushShadow::Ownership(ownership) => ServerPush::Ownership(ownership),
            ServerPushShadow::Status(p) => ServerPush::Status {
                revision: p.revision,
                running: p.running,
            },
            ServerPushShadow::Error(p) => ServerPush::Error { code: p.code },
            ServerPushShadow::PairFinal(p) => ServerPush::PairFinal {
                id: p.id,
                outcome: p.outcome,
            },
        })
    }
}

#[derive(Deserialize)]
enum ServerRecordShadow {
    Reply(ReplyPayload),
    Push(PushPayload),
}
impl<'de> Deserialize<'de> for ServerRecord {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match ServerRecordShadow::deserialize(deserializer)? {
            ServerRecordShadow::Reply(p) => ServerRecord::Reply {
                id: p.id,
                message: p.message,
            },
            ServerRecordShadow::Push(p) => ServerRecord::Push { message: p.message },
        })
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientEnvelope {
    version: u8,
    record: ClientRecord,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ServerEnvelope {
    version: u8,
    record: ServerRecord,
}

fn frame<T: Serialize>(value: &T) -> Result<Vec<u8>, &'static str> {
    let json = serde_json::to_vec(value).map_err(|_| "control JSON")?;
    if json.len() > MAX_CONTROL {
        return Err("control too large");
    }
    let mut out = Vec::with_capacity(json.len() + 4);
    out.extend_from_slice(&(json.len() as u32).to_be_bytes());
    out.extend_from_slice(&json);
    Ok(out)
}

fn unframe(bytes: &[u8]) -> Result<&[u8], &'static str> {
    let header = bytes.get(..4).ok_or("control too short")?;
    let declared = u32::from_be_bytes(header.try_into().expect("four bytes")) as usize;
    if declared > MAX_CONTROL {
        return Err("control too large");
    }
    if declared != bytes.len() - 4 {
        return Err("control frame length");
    }
    Ok(&bytes[4..])
}

/// Encodes a client record. Succeeds iff the JSON fits `MAX_CONTROL`;
/// every constituent type is already validated, so a successful encode
/// always decodes back to the same record.
pub fn encode_client(record: &ClientRecord) -> Result<Vec<u8>, &'static str> {
    frame(&ClientEnvelope {
        version: VERSION,
        record: record.clone(),
    })
}
pub fn encode_server(record: &ServerRecord) -> Result<Vec<u8>, &'static str> {
    frame(&ServerEnvelope {
        version: VERSION,
        record: record.clone(),
    })
}
pub fn decode_client(bytes: &[u8]) -> Result<ClientRecord, &'static str> {
    let envelope: ClientEnvelope =
        serde_json::from_slice(unframe(bytes)?).map_err(|_| "control JSON")?;
    if envelope.version != VERSION {
        return Err("protocol version");
    }
    Ok(envelope.record)
}
pub fn decode_server(bytes: &[u8]) -> Result<ServerRecord, &'static str> {
    let envelope: ServerEnvelope =
        serde_json::from_slice(unframe(bytes)?).map_err(|_| "control JSON")?;
    if envelope.version != VERSION {
        return Err("protocol version");
    }
    Ok(envelope.record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        CustomSuppressionDb, Endpoint, EndpointList, EndpointText, GainDb, PlatformText,
        Suppression, SuppressionLevel, VoiceChainConfig, VoiceRuntime,
    };
    use proptest::prelude::*;

    fn framed(value: &serde_json::Value) -> Vec<u8> {
        let json = serde_json::to_vec(value).unwrap();
        let mut out = (json.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(&json);
        out
    }
    fn client_wire(message: serde_json::Value) -> Vec<u8> {
        framed(&serde_json::json!({"version": 3, "record": {"id": 1, "message": message}}))
    }

    #[test]
    fn constants_match_the_v3_contract() {
        assert_eq!(VERSION, 3);
        assert_eq!(ALPN, b"omamic/3");
        assert_eq!(DEFAULT_PORT, 47165);
        assert_eq!(MAX_CONTROL, 65536);
        assert_eq!(HEADER, 20);
        assert_eq!(MAX_DATAGRAM, 1100);
        assert_eq!(FRAME, 480);
        assert_eq!(APPROVAL_WINDOW_MS, 60_000);
    }

    #[test]
    fn raw_rejections_cover_id_zero_version_and_unknowns() {
        // id 0 is unrepresentable: ReqId deserialization rejects it.
        let zero_id = framed(&serde_json::json!({
            "version": 3,
            "record": {"id": 0, "message": {"type": "GetState", "payload": {}}}
        }));
        assert!(decode_client(&zero_id).is_err());
        // Wrong envelope version.
        let v2 = framed(&serde_json::json!({
            "version": 2,
            "record": {"id": 1, "message": {"type": "GetState", "payload": {}}}
        }));
        assert!(decode_client(&v2).is_err());
        // Unknown message variant.
        assert!(
            decode_client(&client_wire(
                serde_json::json!({"type": "Nope", "payload": {}})
            ))
            .is_err()
        );
        // Unknown envelope field.
        let extra = framed(&serde_json::json!({
            "version": 3, "extra": 0,
            "record": {"id": 1, "message": {"type": "GetState", "payload": {}}}
        }));
        assert!(decode_client(&extra).is_err());
        // Unknown field inside a message payload.
        let stop_extra = client_wire(serde_json::json!({
            "type": "Stop", "payload": {"stream": "mic", "extra": 0}
        }));
        assert!(
            decode_client(&stop_extra).is_err(),
            "unknown payload fields are rejected"
        );
        // Unknown record field.
        let record_extra = framed(&serde_json::json!({
            "version": 3,
            "record": {"id": 1, "bogus": 0, "message": {"type": "GetState", "payload": {}}}
        }));
        assert!(decode_client(&record_extra).is_err());
    }

    #[test]
    fn raw_rejections_cover_values_and_trailing_garbage() {
        let apply_voice = |voice: serde_json::Value| {
            client_wire(serde_json::json!({
                "type": "ApplyVoice",
                "payload": {"expected_revision": 0, "voice": voice}
            }))
        };
        for bad_voice in [
            serde_json::json!({"suppression": "none", "level": "balanced", "voice_chain": {"high_pass": true, "voice_gate_expander": true, "auto_leveling": true}, "eq_db": [13, 0, 0]}),
            serde_json::json!({"suppression": "none", "level": "balanced", "voice_chain": {"high_pass": true, "voice_gate_expander": true, "auto_leveling": true}, "eq_db": [-13, 0, 0]}),
            serde_json::json!({"suppression": "dpdf_net", "level": "balanced", "voice_chain": {"high_pass": true, "voice_gate_expander": true, "auto_leveling": true}, "eq_db": [0, 0, 0]}),
            serde_json::json!({"suppression": "none", "level": {"custom_db": 2}, "voice_chain": {"high_pass": true, "voice_gate_expander": true, "auto_leveling": true}, "eq_db": [0, 0, 0]}),
            serde_json::json!({"suppression": "none", "level": {"custom_db": 101}, "voice_chain": {"high_pass": true, "voice_gate_expander": true, "auto_leveling": true}, "eq_db": [0, 0, 0]}),
        ] {
            assert!(
                decode_client(&apply_voice(bad_voice.clone())).is_err(),
                "{bad_voice}"
            );
        }
        for good_db in [3, 100] {
            let voice = serde_json::json!({
                "suppression": "rnnoise",
                "level": {"custom_db": good_db},
                "voice_chain": {"high_pass": true, "voice_gate_expander": true, "auto_leveling": true},
                "eq_db": [0, 0, 0]
            });
            assert!(decode_client(&apply_voice(voice)).is_ok());
        }
        // 33 endpoints in a push: the streaming visitor rejects during decode.
        let endpoints: Vec<_> = (0..33)
            .map(|i| serde_json::json!({"name": format!("e{i}"), "label": "Out"}))
            .collect();
        let push = framed(&serde_json::json!({
            "version": 3,
            "record": {"Push": {"message": {"type": "DesktopRoutes", "payload": {
                "voice_runtime": null, "mic_available": null, "platform": "Linux", "name": "PC", "endpoints": endpoints,
                "effective": null, "resolved": null, "revision": 0,
                "voice": {"suppression": "none", "level": "balanced", "voice_chain": {"high_pass": true, "voice_gate_expander": true, "auto_leveling": true}, "eq_db": [0, 0, 0]},
                "suppression_algorithms": []
            }}}}
        }));
        assert!(decode_server(&push).is_err());
        // Control characters in endpoint text are rejected.
        let bad_label = framed(&serde_json::json!({
            "version": 3,
            "record": {"Push": {"message": {"type": "DesktopRoutes", "payload": {
                "voice_runtime": null, "mic_available": null, "platform": "Linux", "name": "PC",
                "endpoints": [{"name": "out", "label": "bad\nlabel"}],
                "effective": null, "resolved": null, "revision": 0,
                "voice": {"suppression": "none", "level": "balanced", "voice_chain": {"high_pass": true, "voice_gate_expander": true, "auto_leveling": true}, "eq_db": [0, 0, 0]},
                "suppression_algorithms": []
            }}}}
        }));
        assert!(decode_server(&bad_label).is_err());
        // Trailing garbage: after the frame, and inside it after the JSON.
        let record = ClientRecord::new(ReqId::MIN, ClientMessage::GetState {});
        let wire = encode_client(&record).unwrap();
        let mut trailed = wire.clone();
        trailed.push(b'x');
        assert!(decode_client(&trailed).is_err());
        let mut json = wire[4..].to_vec();
        json.push(b'x');
        let mut reframed = (json.len() as u32).to_be_bytes().to_vec();
        reframed.extend_from_slice(&json);
        assert!(decode_client(&reframed).is_err());
        // Oversized declared length.
        assert!(decode_client(&vec![b' '; MAX_CONTROL + 1]).is_err());
        assert!(decode_server(&vec![0xffu8; MAX_CONTROL + 1]).is_err());
    }

    #[test]
    fn wire_strictness_rejects_unknown_and_missing_fields() {
        // Unknown field inside OwnershipState's owned_by_other payload.
        let ownership_extra = framed(&serde_json::json!({
            "version": 3,
            "record": {"Reply": {"id": 1, "message": {"type": "Ownership", "payload": {
                "generation": 1,
                "state": {"owned_by_other": {"owner": "Phone", "extra": 1}}
            }}}}
        }));
        assert!(
            decode_server(&ownership_extra).is_err(),
            "unknown OwnershipState field"
        );
        // Unknown field inside VoiceChainConfig.
        let chain_extra = client_wire(serde_json::json!({
            "type": "ApplyVoice",
            "payload": {"expected_revision": 0, "voice": {
                "suppression": "none", "level": "balanced",
                "voice_chain": {"high_pass": true, "voice_gate_expander": true, "auto_leveling": true, "extra": 1},
                "eq_db": [0, 0, 0]
            }}
        }));
        assert!(
            decode_client(&chain_extra).is_err(),
            "unknown VoiceChainConfig field"
        );
        // Missing required fields are rejected, never default-filled.
        for voice in [
            serde_json::json!({}),
            serde_json::json!({"suppression": "none", "eq_db": [0, 0, 0]}),
            serde_json::json!({"suppression": "none", "level": "balanced", "eq_db": [0, 0, 0]}),
        ] {
            let wire = client_wire(serde_json::json!({
                "type": "ApplyVoice",
                "payload": {"expected_revision": 0, "voice": voice}
            }));
            assert!(
                decode_client(&wire).is_err(),
                "truncated voice must reject: {voice}"
            );
        }
        // Unknown field on the outer server envelope record.
        let record_extra = framed(&serde_json::json!({
            "version": 3,
            "record": {"Reply": {"id": 1, "bogus": 0, "message": {"type": "Error", "payload": {"code": "Busy"}}}}
        }));
        assert!(
            decode_server(&record_extra).is_err(),
            "unknown ServerRecord field"
        );
    }
    fn safe_text(max: usize) -> impl Strategy<Value = String> {
        prop::collection::vec(
            prop_oneof![
                Just('a'),
                Just('Z'),
                Just('0'),
                Just(' '),
                Just('-'),
                Just('é'),
            ],
            1..=max,
        )
        .prop_map(|chars| chars.into_iter().collect())
    }
    fn display_name() -> impl Strategy<Value = DisplayName> {
        safe_text(64).prop_map(|text| DisplayName::new(text).expect("generated name is valid"))
    }
    fn endpoint_text() -> impl Strategy<Value = EndpointText> {
        safe_text(256).prop_map(|text| EndpointText::new(text).expect("generated text is valid"))
    }
    fn platform_text() -> impl Strategy<Value = PlatformText> {
        safe_text(32).prop_map(|text| PlatformText::new(text).expect("generated text is valid"))
    }
    fn epoch() -> impl Strategy<Value = Epoch> {
        any::<u32>().prop_filter_map("nonzero epoch", Epoch::new)
    }
    fn req_id() -> impl Strategy<Value = ReqId> {
        any::<u32>().prop_filter_map("nonzero req id", ReqId::new)
    }
    fn stream() -> impl Strategy<Value = Stream> {
        prop_oneof![Just(Stream::Mic), Just(Stream::Playback)]
    }
    fn route() -> impl Strategy<Value = Route> {
        proptest::option::weighted(0.99, endpoint_text()).prop_map(|name| Route::Mirror { name })
    }
    fn level() -> impl Strategy<Value = SuppressionLevel> {
        prop_oneof![
            Just(SuppressionLevel::Light),
            Just(SuppressionLevel::Balanced),
            Just(SuppressionLevel::Max),
            (3u8..=100).prop_map(|db| SuppressionLevel::CustomDb(
                CustomSuppressionDb::new(db).expect("generated db is valid")
            )),
        ]
    }
    fn suppression() -> impl Strategy<Value = Suppression> {
        prop_oneof![
            Just(Suppression::None),
            Just(Suppression::Rnnoise),
            Just(Suppression::DeepFilterNet),
        ]
    }
    fn gain() -> impl Strategy<Value = GainDb> {
        (-12i8..=12).prop_map(|value| GainDb::new(value).expect("generated gain is valid"))
    }
    fn voice_settings() -> impl Strategy<Value = VoiceSettings> {
        (
            suppression(),
            level(),
            (any::<bool>(), any::<bool>(), any::<bool>()),
            (gain(), gain(), gain()),
        )
            .prop_map(|(suppression, level, chain, eq_db)| VoiceSettings {
                suppression,
                level,
                voice_chain: VoiceChainConfig {
                    high_pass: chain.0,
                    voice_gate_expander: chain.1,
                    auto_leveling: chain.2,
                },
                eq_db: [eq_db.0, eq_db.1, eq_db.2],
            })
    }
    fn endpoint() -> impl Strategy<Value = Endpoint> {
        (endpoint_text(), endpoint_text()).prop_map(|(name, label)| Endpoint { name, label })
    }
    fn desktop_routes() -> impl Strategy<Value = DesktopRoutes> {
        (
            proptest::option::weighted(
                0.99,
                prop_oneof![
                    Just(VoiceRuntime::Off),
                    Just(VoiceRuntime::Active),
                    Just(VoiceRuntime::Bypassed),
                    Just(VoiceRuntime::Recovering),
                ],
            ),
            proptest::option::weighted(0.99, any::<bool>()),
            platform_text(),
            endpoint_text(),
            prop::collection::vec(endpoint(), 0..=32),
            route(),
            proptest::option::weighted(0.99, endpoint_text()),
            any::<u64>(),
            voice_settings(),
            prop::collection::vec(suppression(), 0..=8),
        )
            .prop_map(
                |(
                    voice_runtime,
                    mic_available,
                    platform,
                    name,
                    endpoints,
                    effective,
                    resolved,
                    revision,
                    voice,
                    algorithms,
                )| {
                    DesktopRoutes {
                        voice_runtime,
                        mic_available,
                        platform,
                        name,
                        endpoints: EndpointList::new(endpoints).expect("generated list is bounded"),
                        effective: Some(effective),
                        resolved,
                        revision: Revision(revision),
                        voice,
                        suppression_algorithms: crate::types::SuppressionList::new(algorithms)
                            .expect("generated list is bounded"),
                    }
                },
            )
    }
    fn running() -> impl Strategy<Value = RunningStreams> {
        (
            proptest::option::weighted(0.99, epoch()),
            proptest::option::weighted(0.99, epoch()),
        )
            .prop_map(|(mic, playback)| RunningStreams { mic, playback })
    }
    fn ownership() -> impl Strategy<Value = Ownership> {
        (
            any::<u64>().prop_map(Generation),
            prop_oneof![
                Just(OwnershipState::Free),
                Just(OwnershipState::OwnedBySelf),
                display_name().prop_map(|owner| OwnershipState::OwnedByOther { owner }),
            ],
        )
            .prop_map(|(generation, state)| Ownership { generation, state })
    }
    fn client_message() -> impl Strategy<Value = ClientMessage> {
        prop_oneof![
            Just(ClientMessage::GetState {}),
            Just(ClientMessage::GetOwnership {}),
            Just(ClientMessage::Capabilities {}),
            Just(ClientMessage::Release {}),
            Just(ClientMessage::Unpair {}),
            any::<u64>().prop_map(|g| ClientMessage::Acquire {
                expected_generation: Some(Generation(g)),
            }),
            Just(ClientMessage::Acquire {
                expected_generation: None
            }),
            (stream(), epoch()).prop_map(|(stream, epoch)| ClientMessage::Start { stream, epoch }),
            stream().prop_map(|stream| ClientMessage::Stop { stream }),
            (any::<u64>().prop_map(Revision), route()).prop_map(|(expected_revision, route)| {
                ClientMessage::ApplyRoute {
                    expected_revision,
                    route,
                }
            }),
            (any::<u64>().prop_map(Revision), voice_settings()).prop_map(
                |(expected_revision, voice)| {
                    ClientMessage::ApplyVoice {
                        expected_revision,
                        voice,
                    }
                }
            ),
            (
                any::<[u8; 16]>().prop_map(DeviceId),
                display_name(),
                any::<[u8; 32]>(),
            )
                .prop_map(|(id, name, commitment)| ClientMessage::PairRequest {
                    id,
                    name,
                    commitment,
                    token: None,
                }),
            any::<[u8; 32]>().prop_map(|nonce| ClientMessage::PairReveal { nonce }),
            (any::<[u8; 16]>().prop_map(DeviceId), any::<bool>())
                .prop_map(|(id, accepted)| { ClientMessage::PairConfirm { id, accepted } }),
        ]
    }
    fn server_reply() -> impl Strategy<Value = ServerReply> {
        prop_oneof![
            any::<[u8; 32]>().prop_map(|nonce| ServerReply::PairNonce { nonce }),
            any::<[u8; 16]>().prop_map(|id| ServerReply::PairAwaitingConfirm { id: DeviceId(id) }),
            (
                any::<[u8; 16]>(),
                prop_oneof![
                    Just(PairFinalOutcome::Committed),
                    Just(PairFinalOutcome::Declined),
                    Just(PairFinalOutcome::Busy),
                    Just(PairFinalOutcome::Full),
                    Just(PairFinalOutcome::Expired),
                    Just(PairFinalOutcome::Cancelled),
                ],
            )
                .prop_map(|(id, outcome)| ServerReply::PairFinal {
                    id: DeviceId(id),
                    outcome
                }),
            proptest::option::weighted(0.99, desktop_routes())
                .prop_map(|desktop| ServerReply::Capabilities { desktop }),
            (any::<u64>().prop_map(Revision), running())
                .prop_map(|(revision, running)| ServerReply::Status { revision, running }),
            ownership().prop_map(ServerReply::Ownership),
            prop_oneof![
                Just(Code::Busy),
                Just(Code::Unauthorized),
                Just(Code::Unsupported),
                Just(Code::Invalid),
                Just(Code::RevisionConflict),
                Just(Code::RouteConflict),
            ]
            .prop_map(|code| ServerReply::Error { code }),
        ]
    }
    fn server_push() -> impl Strategy<Value = ServerPush> {
        prop_oneof![
            desktop_routes().prop_map(ServerPush::DesktopRoutes),
            ownership().prop_map(ServerPush::Ownership),
            (any::<u64>().prop_map(Revision), running())
                .prop_map(|(revision, running)| ServerPush::Status { revision, running }),
            prop_oneof![Just(Code::Busy), Just(Code::RouteConflict)]
                .prop_map(|code| ServerPush::Error { code }),
        ]
    }
    fn server_record() -> impl Strategy<Value = ServerRecord> {
        prop_oneof![
            (req_id(), server_reply())
                .prop_map(|(id, message)| ServerRecord::Reply { id, message }),
            server_push().prop_map(|message| ServerRecord::Push { message }),
        ]
    }

    proptest! {
        #[test]
        fn client_records_round_trip(record in (req_id(), client_message()).prop_map(|(id, message)| ClientRecord::new(id, message))) {
            match encode_client(&record) {
                Ok(wire) => prop_assert_eq!(decode_client(&wire).unwrap(), record),
                Err(_) => prop_assert!(serde_json::to_vec(&record).unwrap().len() > MAX_CONTROL),
            }
        }

        #[test]
        fn server_records_round_trip(record in server_record()) {
            match encode_server(&record) {
                Ok(wire) => prop_assert_eq!(decode_server(&wire).unwrap(), record),
                Err(_) => prop_assert!(serde_json::to_vec(&record).unwrap().len() > MAX_CONTROL),
            }
        }

        #[test]
        fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..4096)) {
            let _ = decode_client(&bytes);
            let _ = decode_server(&bytes);
        }
    }
}
