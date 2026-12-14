//! Pure `PhoneCore`: the single process-wide phone engine as one
//! deterministic state machine. It owns the `PhoneRegistry`, keeps discovery
//! purely ephemeral, separates user intent from connection/hardware state,
//! and tracks RPCs by `ReqId` — there is no `unanswered` counter and no
//! boolean soup: pending work is explicit enums carrying the id that
//! started it, so stale completions are discarded by id check.
use crate::registry::{PhoneRegistry, SavedDesktop};
use crate::sas;
use crate::types::{
    CertDer, Code, ConnId, DesktopRoutes, DeviceId, DisplayName, Epoch, Failure, Fingerprint,
    GainDb, Generation, MonoMs, OpId, PairToken, ReqId, Revision, Route, Stream, VoiceSettings,
};
use crate::wire::{
    ClientMessage, ClientRecord, Ownership, PairFinalOutcome, RunningStreams, ServerPush,
    ServerRecord, ServerReply,
};
use std::collections::BTreeMap;
use std::net::SocketAddr;

pub const RPC_TIMEOUT_MS: u64 = 5_000;
pub const PAIR_NONCE_TIMEOUT_MS: u64 = 10_000;
pub const AUDIO_OPEN_TIMEOUT_MS: u64 = 2_000;
pub const CONNECT_DEADLINE_MS: u64 = 5_000;
/// Reconnect backoff cap: 500 << attempt.min(5) ms, capped, plus jitter.
pub const RECONNECT_CAP_MS: u64 = 15_000;

fn reconnect_delay(attempt: u32, jitter_sample: u64) -> MonoMs {
    let base = (500u64 << attempt.min(5)).min(RECONNECT_CAP_MS);
    MonoMs(base + jitter_sample % 250)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioRouteConfig {
    pub voice: VoiceSettings,
    pub gain: GainDb,
}

/// Which directions an active intent drives. The neither-direction
/// state is unrepresentable: a muted MicOnly is the connected-but-silent
/// intent (queries work, nothing is acquired or opened).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveDirections {
    MicOnly { muted: bool },
    PlaybackOnly,
    Duplex { muted: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioIntent {
    Stopped,
    Active {
        directions: ActiveDirections,
        config: AudioRouteConfig,
        takeover: Option<Generation>,
    },
}
impl AudioIntent {
    pub fn mic_effective(&self) -> bool {
        matches!(
            self,
            AudioIntent::Active {
                directions: ActiveDirections::MicOnly { muted: false }
                    | ActiveDirections::Duplex { muted: false },
                ..
            }
        )
    }
    pub fn playback_effective(&self) -> bool {
        matches!(
            self,
            AudioIntent::Active {
                directions: ActiveDirections::PlaybackOnly | ActiveDirections::Duplex { .. },
                ..
            }
        )
    }
    pub fn is_active(&self) -> bool {
        matches!(self, AudioIntent::Active { .. })
    }
}

/// How a pairing attempt was authorized. The expected desktop fingerprint
/// is mandatory in all cases; only CameraQr forwards its token, and only
/// CameraQr/UserTrustedMode may auto-confirm the SAS code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairTrust {
    RequireUserConfirm,
    CameraQr {
        token: crate::pairing_uri::PairingToken,
    },
    UserTrustedMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveConn {
    pub conn: ConnId,
    pub endpoint: SocketAddr,
    pub fingerprint: Fingerprint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnLifecycle {
    NoDesktop,
    Idle,
    Connecting {
        op: OpId,
        endpoint: SocketAddr,
        deadline: MonoMs,
        attempt: u32,
    },
    Reconnecting {
        attempt: u32,
        retry_at: MonoMs,
    },
    Connected(ActiveConn),
    Revoked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HardwareAudioState {
    Closed,
    Opening {
        op: OpId,
        want_mic: bool,
        want_playback: bool,
        deadline: MonoMs,
    },
    Open {
        has_mic: bool,
        has_playback: bool,
    },
    Closing {
        op: OpId,
        deadline: MonoMs,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InFlightKind {
    GetState,
    GetOwnership,
    Acquire,
    StartMic,
    StartPlayback,
    StopMic,
    StopPlayback,
    Release,
    Capabilities,
    ApplyRoute,
    ApplyVoice,
    PairRequest,
    PairReveal,
    PairConfirm,
}
impl InFlightKind {
    fn is_pairing(self) -> bool {
        matches!(
            self,
            InFlightKind::PairRequest | InFlightKind::PairReveal | InFlightKind::PairConfirm
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InFlightRpc {
    pub kind: InFlightKind,
    pub deadline: MonoMs,
}

/// Pairing client state machine. Every phase carries an explicit deadline,
/// including `Confirming`.
#[derive(Clone, PartialEq, Eq)]
pub enum PairingClientState {
    Idle,
    Connecting {
        op: OpId,
        endpoint: SocketAddr,
        deadline: MonoMs,
        id: DeviceId,
        name: DisplayName,
        expected: Fingerprint,
        trust: PairTrust,
        phone_nonce: [u8; 32],
    },
    AwaitingNonce {
        conn: ConnId,
        req: ReqId,
        id: DeviceId,
        commitment: [u8; 32],
        phone_nonce: [u8; 32],
        trust: PairTrust,
        name: DisplayName,
        endpoint: SocketAddr,
        desktop_cert: CertDer,
        deadline: MonoMs,
    },
    AwaitingApproval {
        conn: ConnId,
        req: ReqId,
        id: DeviceId,
        code: String,
        trusted_qr: bool,
        desktop_cert: CertDer,
        name: DisplayName,
        endpoint: SocketAddr,
        deadline: MonoMs,
    },
    Confirming {
        conn: ConnId,
        id: DeviceId,
        code: String,
        trusted_qr: bool,
        desktop_cert: CertDer,
        name: DisplayName,
        endpoint: SocketAddr,
        deadline: MonoMs,
    },
    AwaitingFinal {
        conn: ConnId,
        req: ReqId,
        id: DeviceId,
        desktop_cert: CertDer,
        name: DisplayName,
        endpoint: SocketAddr,
        deadline: MonoMs,
    },
}

impl std::fmt::Debug for PairingClientState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Phases carry nonces and SAS codes; never render them.
        write!(f, "{:?}", std::mem::discriminant(self))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DirectionView {
    Stopped,
    Starting,
    Running,
    Error(Failure),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionView {
    NoDesktop,
    Idle,
    Connecting,
    Reconnecting,
    Connected {
        endpoint: SocketAddr,
        fingerprint: Fingerprint,
    },
    Revoked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingView {
    Idle,
    Connecting,
    AwaitingNonce,
    AwaitingApproval { code: String },
    Confirming { code: String },
    AwaitingFinal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedDesktopSummary {
    pub fingerprint: Fingerprint,
    pub name: DisplayName,
    pub endpoint: SocketAddr,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PhoneSnapshot {
    pub version: u64,
    pub selected: Option<Fingerprint>,
    pub connection: ConnectionView,
    pub intent: AudioIntent,
    pub mic: DirectionView,
    pub playback: DirectionView,
    pub hardware: HardwareAudioState,
    pub desktop_routes: Option<DesktopRoutes>,
    pub ownership: Option<Ownership>,
    pub pairing: PairingView,
    pub saved: Vec<SavedDesktopSummary>,
    pub error: Option<Failure>,
}

#[derive(Clone)]
pub enum PhoneEvent {
    UserStart {
        takeover: Option<Generation>,
        mic: bool,
        muted: bool,
        playback: bool,
        config: AudioRouteConfig,
    },
    UserStop,
    UserSelectDesktop {
        fingerprint: Fingerprint,
    },
    UserForgetDesktop {
        fingerprint: Fingerprint,
    },
    UserApplyRoute {
        route: Route,
    },
    UserApplyVoice {
        voice: VoiceSettings,
    },
    UserRefreshRoutes,
    UserPair {
        endpoint: SocketAddr,
        id: DeviceId,
        name: DisplayName,
        expected: Fingerprint,
        trust: PairTrust,
        phone_nonce: [u8; 32],
    },
    UserPairConfirm {
        accepted: bool,
    },
    DiscoveryAdvert {
        fingerprint: Fingerprint,
        endpoint: SocketAddr,
    },
    Connected {
        conn: ConnId,
        op: OpId,
        verified_cert: CertDer,
        endpoint: SocketAddr,
    },
    HandoffConnected {
        conn: ConnId,
        op: OpId,
        verified_cert: CertDer,
        endpoint: SocketAddr,
    },
    Disconnected {
        conn: ConnId,
        code: crate::types::CloseCode,
    },
    AudioFault {
        direction: Stream,
    },
    AudioDeviceChanged,
    RegistryPersistFailed {
        seq: u64,
    },
    HandoffFailed {
        op: OpId,
        failure: Failure,
    },
    ConnectionFailed {
        op: OpId,
        failure: Failure,
    },
    RpcReply {
        conn: ConnId,
        record: ServerRecord,
    },
    AudioOpened {
        op: OpId,
        has_mic: bool,
        has_playback: bool,
    },
    AudioOpenFailed {
        op: OpId,
        failure: Failure,
    },
    AudioClosed {
        op: OpId,
    },
    DeadlineReached,
}

#[derive(Clone)]
pub enum PhoneEffect {
    SendWire {
        conn: ConnId,
        record: ClientRecord,
    },
    OpenConnection {
        op: OpId,
        endpoint: SocketAddr,
    },
    CloseConnection {
        conn: ConnId,
    },
    OpenAudio {
        op: OpId,
        want_mic: bool,
        want_playback: bool,
        config: AudioRouteConfig,
    },
    CloseAudio {
        op: OpId,
    },
    PersistRegistry {
        seq: u64,
        blob: Vec<u8>,
    },
}

impl std::fmt::Debug for PhoneEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Events can carry pairing nonces; never render payloads.
        write!(f, "{:?}", std::mem::discriminant(self))
    }
}
impl std::fmt::Debug for PhoneEffect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PhoneEffect::SendWire { conn, record } => f
                .debug_struct("SendWire")
                .field("conn", conn)
                .field("id", &record.id)
                .finish(),
            PhoneEffect::OpenConnection { op, endpoint } => f
                .debug_struct("OpenConnection")
                .field("op", op)
                .field("endpoint", endpoint)
                .finish(),
            PhoneEffect::CloseConnection { conn } => f
                .debug_struct("CloseConnection")
                .field("conn", conn)
                .finish(),
            PhoneEffect::OpenAudio {
                op,
                want_mic,
                want_playback,
                config: _,
            } => f
                .debug_struct("OpenAudio")
                .field("op", op)
                .field("want_mic", want_mic)
                .field("want_playback", want_playback)
                .field("config", &"<audio config>")
                .finish(),
            PhoneEffect::CloseAudio { op } => f.debug_struct("CloseAudio").field("op", op).finish(),
            PhoneEffect::PersistRegistry { seq, blob } => f
                .debug_struct("PersistRegistry")
                .field("seq", seq)
                .field("blob", &format_args!("<{} bytes>", blob.len()))
                .finish(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IntentStage {
    Synced,
    Handshaking,
    Acquiring,
    StartingStreams,
}

pub struct PhoneCore {
    registry: PhoneRegistry,
    discovery: BTreeMap<Fingerprint, Vec<SocketAddr>>,
    intent: AudioIntent,
    lifecycle: ConnLifecycle,
    hardware: HardwareAudioState,
    pairing: PairingClientState,
    in_flight: BTreeMap<ReqId, InFlightRpc>,
    desktop_routes: Option<DesktopRoutes>,
    ownership: Option<Ownership>,
    running: RunningStreams,
    revision: Revision,
    error: Option<Failure>,
    stage: IntentStage,
    next_req: u32,
    next_op: u64,
    persist_seq: u64,
    session_gen: u64,
    snapshot_version: u64,
    mic_epoch: u32,
    playback_epoch: u32,
    mic_sent_epoch: Option<Epoch>,
    playback_sent_epoch: Option<Epoch>,
    jitter_sample: u64,
    pairing_forgotten: std::collections::BTreeSet<Fingerprint>,
}

impl PhoneCore {
    pub fn new(incarnation: u64, registry: PhoneRegistry, reconnect_jitter_sample: u64) -> Self {
        let lifecycle = if registry.selected().is_some() {
            ConnLifecycle::Idle
        } else {
            ConnLifecycle::NoDesktop
        };
        Self {
            registry,
            discovery: BTreeMap::new(),
            intent: AudioIntent::Stopped,
            lifecycle,
            hardware: HardwareAudioState::Closed,
            pairing: PairingClientState::Idle,
            in_flight: BTreeMap::new(),
            desktop_routes: None,
            ownership: None,
            running: RunningStreams::default(),
            revision: Revision(0),
            error: None,
            stage: IntentStage::Synced,
            next_req: 0,
            next_op: 0,
            persist_seq: 0,
            session_gen: 0,
            snapshot_version: incarnation.saturating_mul(1 << 32),
            mic_epoch: 0,
            playback_epoch: 0,
            mic_sent_epoch: None,
            playback_sent_epoch: None,
            jitter_sample: reconnect_jitter_sample,
            pairing_forgotten: std::collections::BTreeSet::new(),
        }
    }

    pub fn handle(&mut self, now: MonoMs, event: PhoneEvent) -> Vec<PhoneEffect> {
        self.snapshot_version = self.snapshot_version.saturating_add(1);
        let mut fx = Vec::new();
        self.sweep(now, &mut fx);
        match event {
            PhoneEvent::DeadlineReached => {}
            PhoneEvent::UserStart {
                takeover,
                mic,
                muted,
                playback,
                config,
            } => {
                let directions = match (mic, playback) {
                    (true, true) => ActiveDirections::Duplex { muted },
                    (true, false) => ActiveDirections::MicOnly { muted },
                    (false, true) => ActiveDirections::PlaybackOnly,
                    (false, false) => ActiveDirections::MicOnly { muted: true },
                };
                self.user_start(
                    AudioIntent::Active {
                        directions,
                        config,
                        takeover,
                    },
                    now,
                    &mut fx,
                )
            }
            PhoneEvent::UserStop => self.user_stop(now, &mut fx),
            PhoneEvent::UserSelectDesktop { fingerprint } => {
                self.user_select(now, fingerprint, &mut fx)
            }
            PhoneEvent::UserForgetDesktop { fingerprint } => self.user_forget(fingerprint, &mut fx),
            PhoneEvent::UserApplyRoute { route } => {
                if let Some(conn) = self.active_conn() {
                    let revision = self.revision;
                    self.send(
                        now,
                        conn,
                        InFlightKind::ApplyRoute,
                        ClientMessage::ApplyRoute {
                            expected_revision: revision,
                            route,
                        },
                        &mut fx,
                    );
                }
            }
            PhoneEvent::UserApplyVoice { voice } => {
                if let Some(conn) = self.active_conn() {
                    let revision = self.revision;
                    self.send(
                        now,
                        conn,
                        InFlightKind::ApplyVoice,
                        ClientMessage::ApplyVoice {
                            expected_revision: revision,
                            voice,
                        },
                        &mut fx,
                    );
                }
            }
            PhoneEvent::UserRefreshRoutes => {
                if let Some(conn) = self.active_conn() {
                    self.send(
                        now,
                        conn,
                        InFlightKind::Capabilities,
                        ClientMessage::Capabilities {},
                        &mut fx,
                    );
                }
            }
            PhoneEvent::UserPair {
                endpoint,
                id,
                name,
                expected,
                trust,
                phone_nonce,
            } => {
                if phone_nonce == [0u8; 32] {
                    self.error = Some(Failure::PairingFailed {
                        outcome: crate::wire::PairFinalOutcome::Cancelled,
                    });
                } else if matches!(self.pairing, PairingClientState::Idle) {
                    let op = self.next_op();
                    self.pairing = PairingClientState::Connecting {
                        op,
                        endpoint,
                        deadline: MonoMs(now.0.saturating_add(CONNECT_DEADLINE_MS)),
                        id,
                        name,
                        expected,
                        trust,
                        phone_nonce,
                    };
                    fx.push(PhoneEffect::OpenConnection { op, endpoint });
                }
            }
            PhoneEvent::UserPairConfirm { accepted } => {
                self.user_pair_confirm(now, accepted, &mut fx)
            }
            PhoneEvent::DiscoveryAdvert {
                fingerprint,
                endpoint,
            } => {
                let seen = self.discovery.entry(fingerprint).or_default();
                if !seen.contains(&endpoint) {
                    seen.push(endpoint);
                }
            }
            PhoneEvent::Connected {
                conn,
                op,
                verified_cert,
                endpoint,
            }
            | PhoneEvent::HandoffConnected {
                conn,
                op,
                verified_cert,
                endpoint,
            } => self.on_connected(now, conn, op, verified_cert, endpoint, &mut fx),
            PhoneEvent::Disconnected { conn, code } => {
                self.on_disconnected(now, conn, code, &mut fx)
            }
            PhoneEvent::ConnectionFailed { op, failure }
            | PhoneEvent::HandoffFailed { op, failure } => self.connect_failed(now, op, failure),
            PhoneEvent::RpcReply { conn, record } => self.on_rpc_reply(now, conn, record, &mut fx),
            PhoneEvent::AudioOpened {
                op,
                has_mic,
                has_playback,
            } => self.on_audio_opened(now, op, has_mic, has_playback, &mut fx),
            PhoneEvent::AudioOpenFailed { op, failure } => {
                if matches!(&self.hardware, HardwareAudioState::Opening { op: opening, .. } if *opening == op)
                {
                    self.hardware = HardwareAudioState::Closed;
                    self.error = Some(failure);
                }
            }
            PhoneEvent::AudioClosed { op } => {
                if matches!(&self.hardware, HardwareAudioState::Closing { op: closing, .. } if *closing == op)
                {
                    self.hardware = HardwareAudioState::Closed;
                    if self.intent.is_active()
                        && (self.intent.mic_effective() || self.intent.playback_effective())
                    {
                        self.ensure_streams_started(now, &mut fx);
                    }
                }
            }
            PhoneEvent::AudioFault { direction } => {
                match direction {
                    Stream::Mic => self.mic_sent_epoch = None,
                    Stream::Playback => self.playback_sent_epoch = None,
                }
                self.error = Some(Failure::AudioFault { stream: direction });
                self.close_hardware(now, &mut fx);
            }
            PhoneEvent::AudioDeviceChanged => {
                if matches!(self.error, Some(Failure::AudioFault { .. })) {
                    self.error = None;
                }
                self.close_hardware(now, &mut fx);
            }
            PhoneEvent::RegistryPersistFailed { seq: _ } => {
                self.error = Some(Failure::DesktopUnavailable);
            }
        }
        self.reconcile(now, &mut fx);
        fx
    }

    pub fn snapshot(&self) -> PhoneSnapshot {
        let connection = match &self.lifecycle {
            ConnLifecycle::NoDesktop => ConnectionView::NoDesktop,
            ConnLifecycle::Idle => ConnectionView::Idle,
            ConnLifecycle::Connecting { .. } => ConnectionView::Connecting,
            ConnLifecycle::Reconnecting { .. } => ConnectionView::Reconnecting,
            ConnLifecycle::Connected(active) => ConnectionView::Connected {
                endpoint: active.endpoint,
                fingerprint: active.fingerprint,
            },
            ConnLifecycle::Revoked => ConnectionView::Revoked,
        };
        let pairing = match &self.pairing {
            PairingClientState::Idle => PairingView::Idle,
            PairingClientState::Connecting { .. } => PairingView::Connecting,
            PairingClientState::AwaitingNonce { .. } => PairingView::AwaitingNonce,
            PairingClientState::AwaitingApproval { code, .. } => {
                PairingView::AwaitingApproval { code: code.clone() }
            }
            PairingClientState::Confirming { code, .. } => {
                PairingView::Confirming { code: code.clone() }
            }
            PairingClientState::AwaitingFinal { .. } => PairingView::AwaitingFinal,
        };
        PhoneSnapshot {
            version: self.snapshot_version,
            selected: self.registry.selected(),
            connection,
            intent: self.intent.clone(),
            mic: self.direction_view(Stream::Mic),
            playback: self.direction_view(Stream::Playback),
            hardware: self.hardware.clone(),
            desktop_routes: self.desktop_routes.clone(),
            ownership: self.ownership.clone(),
            pairing,
            saved: self
                .registry
                .saved()
                .iter()
                .map(|desktop| SavedDesktopSummary {
                    fingerprint: desktop.fingerprint(),
                    name: desktop.name().clone(),
                    endpoint: desktop.verified_endpoint(),
                })
                .collect(),
            error: self.error.clone(),
        }
    }

    fn direction_view(&self, stream: Stream) -> DirectionView {
        let active = match stream {
            Stream::Mic => self.intent.mic_effective(),
            Stream::Playback => self.intent.playback_effective(),
        };
        if !active {
            return DirectionView::Stopped;
        }
        let connected = matches!(self.lifecycle, ConnLifecycle::Connected(_));
        let hw_open = match (stream, &self.hardware) {
            (Stream::Mic, HardwareAudioState::Open { has_mic, .. }) => *has_mic,
            (Stream::Playback, HardwareAudioState::Open { has_playback, .. }) => *has_playback,
            _ => false,
        };
        if connected && hw_open && self.running.epoch(stream).is_some() {
            return DirectionView::Running;
        }
        let opening = match (stream, &self.hardware) {
            (Stream::Mic, HardwareAudioState::Opening { want_mic, .. }) => *want_mic,
            (Stream::Playback, HardwareAudioState::Opening { want_playback, .. }) => *want_playback,
            _ => false,
        };
        let kind = match stream {
            Stream::Mic => InFlightKind::StartMic,
            Stream::Playback => InFlightKind::StartPlayback,
        };
        if opening || self.has_inflight(kind) {
            return DirectionView::Starting;
        }
        if matches!(&self.error, Some(Failure::AudioFault { stream: fault }) if *fault == stream) {
            return DirectionView::Error(Failure::AudioFault { stream });
        }
        match &self.error {
            Some(error @ Failure::ComputerRefused { .. }) => DirectionView::Error(error.clone()),
            _ => DirectionView::Stopped,
        }
    }

    fn next_op(&mut self) -> OpId {
        self.next_op += 1;
        OpId(self.next_op)
    }

    fn alloc_req(&mut self) -> ReqId {
        loop {
            self.next_req = self.next_req.wrapping_add(1);
            if self.next_req == 0 {
                self.next_req = 1;
            }
            if let Some(req) = ReqId::new(self.next_req)
                && !self.in_flight.contains_key(&req)
            {
                return req;
            }
        }
    }

    fn send(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        kind: InFlightKind,
        message: ClientMessage,
        fx: &mut Vec<PhoneEffect>,
    ) -> ReqId {
        let req = self.alloc_req();
        self.in_flight.insert(
            req,
            InFlightRpc {
                kind,
                deadline: MonoMs(now.0.saturating_add(match kind {
                    InFlightKind::PairRequest => PAIR_NONCE_TIMEOUT_MS,
                    InFlightKind::PairReveal | InFlightKind::PairConfirm => {
                        crate::wire::APPROVAL_WINDOW_MS
                    }
                    _ => RPC_TIMEOUT_MS,
                })),
            },
        );
        fx.push(PhoneEffect::SendWire {
            conn,
            record: ClientRecord::new(req, message),
        });
        req
    }

    fn has_inflight(&self, kind: InFlightKind) -> bool {
        self.in_flight.values().any(|rpc| rpc.kind == kind)
    }

    fn current_attempt(&self) -> u32 {
        match &self.lifecycle {
            ConnLifecycle::Connecting { attempt, .. }
            | ConnLifecycle::Reconnecting { attempt, .. } => *attempt,
            _ => 0,
        }
    }

    fn active_conn(&self) -> Option<ConnId> {
        match &self.lifecycle {
            ConnLifecycle::Connected(active) => Some(active.conn),
            _ => None,
        }
    }

    fn owned_by_self(&self) -> bool {
        self.ownership.as_ref().is_some_and(|o| o.owned_by_self())
    }

    fn persist_registry(&mut self, fx: &mut Vec<PhoneEffect>) {
        self.persist_seq += 1;
        match serde_json::to_vec(&self.registry) {
            Ok(blob) => fx.push(PhoneEffect::PersistRegistry {
                seq: self.persist_seq,
                blob,
            }),
            Err(_) => {
                self.error = Some(Failure::DesktopUnavailable);
            }
        }
    }

    /// The next instant the shell must wake this core for a deadline:
    /// connection, reconnect, RPC, pairing, or hardware transitions.
    pub fn next_deadline(&self) -> Option<MonoMs> {
        let mut best: Option<MonoMs> = None;
        let mut consider = |candidate: Option<MonoMs>| {
            if let Some(candidate) = candidate
                && best.is_none_or(|current| candidate.0 < current.0)
            {
                best = Some(candidate);
            }
        };
        consider(match &self.lifecycle {
            ConnLifecycle::Connecting { deadline, .. } => Some(*deadline),
            ConnLifecycle::Reconnecting { retry_at, .. } => Some(*retry_at),
            _ => None,
        });
        consider(match &self.hardware {
            HardwareAudioState::Opening { deadline, .. }
            | HardwareAudioState::Closing { deadline, .. } => Some(*deadline),
            _ => None,
        });
        consider(match &self.pairing {
            PairingClientState::Idle => None,
            PairingClientState::Connecting { deadline, .. }
            | PairingClientState::AwaitingNonce { deadline, .. }
            | PairingClientState::AwaitingApproval { deadline, .. }
            | PairingClientState::Confirming { deadline, .. }
            | PairingClientState::AwaitingFinal { deadline, .. } => Some(*deadline),
        });
        for rpc in self.in_flight.values() {
            consider(Some(rpc.deadline));
        }
        best
    }

    fn sweep(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        // RPC deadlines: drop the tracking entry; a late reply is folded
        // monotonically by the reply handler instead of corrupting state.
        let expired: Vec<(ReqId, InFlightKind)> = self
            .in_flight
            .iter()
            .filter(|(_, rpc)| now.0 >= rpc.deadline.0)
            .map(|(req, rpc)| (*req, rpc.kind))
            .collect();
        if !expired.is_empty() {
            for (req, kind) in &expired {
                self.in_flight.remove(req);
                // Unwedge the stage/markers a timed-out RPC was driving.
                match kind {
                    InFlightKind::GetState | InFlightKind::GetOwnership => {
                        if self.stage == IntentStage::Handshaking {
                            self.stage = IntentStage::Synced;
                        }
                    }
                    InFlightKind::Acquire => {
                        if self.stage == IntentStage::Acquiring {
                            self.stage = IntentStage::Synced;
                        }
                    }
                    InFlightKind::StartMic => self.mic_sent_epoch = None,
                    InFlightKind::StartPlayback => self.playback_sent_epoch = None,
                    _ => {}
                }
            }
            self.error = Some(Failure::ControlTimeout);
        }
        // Hardware open/close deadlines: a lost callback must not wedge.
        let opening_expired = matches!(&self.hardware, HardwareAudioState::Opening { deadline, .. } if now.0 >= deadline.0);
        if opening_expired {
            self.hardware = HardwareAudioState::Closed;
            self.error = Some(Failure::AudioUnavailable);
        }
        let closing_expired = matches!(&self.hardware, HardwareAudioState::Closing { deadline, .. } if now.0 >= deadline.0);
        if closing_expired {
            self.hardware = HardwareAudioState::Closed;
        }
        // Pairing deadlines (every phase, including Confirming).
        let pairing_conn = self.pairing_conn();
        let pairing_expired = match &self.pairing {
            PairingClientState::Idle => false,
            PairingClientState::Connecting { deadline, .. }
            | PairingClientState::AwaitingNonce { deadline, .. }
            | PairingClientState::AwaitingApproval { deadline, .. }
            | PairingClientState::Confirming { deadline, .. }
            | PairingClientState::AwaitingFinal { deadline, .. } => now.0 >= deadline.0,
        };
        if pairing_expired {
            self.pairing = PairingClientState::Idle;
            self.error = Some(Failure::PairingTimedOut);
            if let Some(conn) = pairing_conn {
                fx.push(PhoneEffect::CloseConnection { conn });
            }
        }
        // Connection deadline.
        let connecting_expired = matches!(&self.lifecycle, ConnLifecycle::Connecting { deadline, .. } if now.0 >= deadline.0);
        if connecting_expired {
            self.lifecycle = if self.intent.is_active() {
                let attempt = self.current_attempt().saturating_add(1);
                ConnLifecycle::Reconnecting {
                    attempt,
                    retry_at: MonoMs(
                        now.0
                            .saturating_add(reconnect_delay(attempt, self.jitter_sample).0),
                    ),
                }
            } else {
                ConnLifecycle::Idle
            };
            self.error = Some(Failure::ConnectTimeout);
        }
        // Reconnect retry.
        let retry_due = matches!(&self.lifecycle, ConnLifecycle::Reconnecting { retry_at, .. } if now.0 >= retry_at.0);
        if retry_due && self.intent.is_active() {
            let attempt = self.current_attempt();
            self.start_connecting(now, attempt, fx);
        }
    }

    fn start_connecting(&mut self, now: MonoMs, attempt: u32, fx: &mut Vec<PhoneEffect>) {
        let Some(selected) = self.registry.selected_desktop().cloned() else {
            self.lifecycle = ConnLifecycle::NoDesktop;
            self.error = Some(Failure::NoDesktopSelected);
            return;
        };
        let op = self.next_op();
        // Try the freshest unauthenticated discovery candidate first
        // (falling back to the verified endpoint); the candidate is only
        // persisted after an exact-DER-pinned Connected succeeds.
        let endpoint = self
            .discovery
            .get(&selected.fingerprint())
            .and_then(|candidates| candidates.last())
            .copied()
            .unwrap_or_else(|| selected.verified_endpoint());
        self.lifecycle = ConnLifecycle::Connecting {
            op,
            endpoint,
            deadline: MonoMs(now.0.saturating_add(CONNECT_DEADLINE_MS)),
            attempt,
        };
        fx.push(PhoneEffect::OpenConnection { op, endpoint });
    }

    fn user_start(&mut self, intent: AudioIntent, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        self.intent = intent;
        self.error = None;
        match &self.lifecycle {
            ConnLifecycle::Connected(active) => {
                let conn = active.conn;
                match self.stage {
                    IntentStage::Synced => self.begin_apply(now, conn, fx),
                    IntentStage::StartingStreams => self.ensure_streams_started(now, fx),
                    IntentStage::Handshaking | IntentStage::Acquiring => {
                        self.ensure_streams_started(now, fx)
                    }
                }
            }
            ConnLifecycle::Connecting { .. } => {}
            ConnLifecycle::Reconnecting { .. } | ConnLifecycle::Idle => {
                self.start_connecting(now, 0, fx);
            }
            ConnLifecycle::NoDesktop => self.error = Some(Failure::NoDesktopSelected),
            ConnLifecycle::Revoked => self.error = Some(Failure::Revoked),
        }
    }

    fn user_stop(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        self.intent = AudioIntent::Stopped;
        self.stage = IntentStage::Synced;
        self.session_gen = self.session_gen.saturating_add(1);
        match &mut self.lifecycle {
            ConnLifecycle::Connecting { .. } | ConnLifecycle::Reconnecting { .. } => {
                self.lifecycle = if self.registry.selected().is_some() {
                    ConnLifecycle::Idle
                } else {
                    ConnLifecycle::NoDesktop
                };
            }
            _ => {}
        }
        if let Some(conn) = self.active_conn() {
            if self.running.mic.is_some() || self.mic_sent_epoch.is_some() {
                self.send(
                    now,
                    conn,
                    InFlightKind::StopMic,
                    ClientMessage::Stop {
                        stream: Stream::Mic,
                    },
                    fx,
                );
            }
            if self.running.playback.is_some() || self.playback_sent_epoch.is_some() {
                self.send(
                    now,
                    conn,
                    InFlightKind::StopPlayback,
                    ClientMessage::Stop {
                        stream: Stream::Playback,
                    },
                    fx,
                );
            }
            self.mic_sent_epoch = None;
            self.playback_sent_epoch = None;
            if self.owned_by_self() {
                self.send(
                    now,
                    conn,
                    InFlightKind::Release,
                    ClientMessage::Release {},
                    fx,
                );
            }
        }
        match &self.hardware {
            HardwareAudioState::Open { .. } | HardwareAudioState::Opening { .. } => {
                let op = self.next_op();
                self.hardware = HardwareAudioState::Closing {
                    op,
                    deadline: MonoMs(now.0.saturating_add(AUDIO_OPEN_TIMEOUT_MS)),
                };
                fx.push(PhoneEffect::CloseAudio { op });
            }
            _ => {}
        }
    }

    fn user_select(&mut self, now: MonoMs, fingerprint: Fingerprint, fx: &mut Vec<PhoneEffect>) {
        if self.registry.select(&fingerprint).is_err() {
            self.error = Some(Failure::DesktopUnavailable);
            return;
        }
        self.persist_registry(fx);
        self.session_gen = self.session_gen.saturating_add(1);
        self.reset_desktop_scoped();
        let previous = match &self.lifecycle {
            ConnLifecycle::Connected(active) if active.fingerprint != fingerprint => {
                Some(active.conn)
            }
            _ => None,
        };
        if let Some(old_conn) = previous {
            fx.push(PhoneEffect::CloseConnection { conn: old_conn });
        }
        let same_conn = match &self.lifecycle {
            ConnLifecycle::Connected(active) if active.fingerprint == fingerprint => {
                Some(active.conn)
            }
            _ => None,
        };
        match &self.lifecycle {
            ConnLifecycle::Revoked => self.lifecycle = ConnLifecycle::Idle,
            ConnLifecycle::Connected(_) if same_conn.is_some() => {
                // Staying on the same connection, but the scoped reset
                // dropped the handshake stage: re-drive the apply flow
                // so hardware/intent reconciliation still runs.
                if self.intent.is_active()
                    && let Some(conn) = same_conn
                {
                    self.begin_apply(now, conn, fx);
                }
            }
            ConnLifecycle::Connected(_)
            | ConnLifecycle::Connecting { .. }
            | ConnLifecycle::Reconnecting { .. } => {
                if self.intent.is_active() {
                    let attempt = self.current_attempt();
                    self.start_connecting(now, attempt, fx);
                } else {
                    self.lifecycle = ConnLifecycle::Idle;
                }
            }
            ConnLifecycle::Idle | ConnLifecycle::NoDesktop => {}
        }
    }

    fn user_forget(&mut self, fingerprint: Fingerprint, fx: &mut Vec<PhoneEffect>) {
        self.pairing_forgotten.insert(fingerprint);
        let was_selected = self.registry.selected() == Some(fingerprint);
        self.registry.forget(&fingerprint);
        self.discovery.remove(&fingerprint);
        self.persist_registry(fx);
        self.session_gen = self.session_gen.saturating_add(1);
        if was_selected {
            if let ConnLifecycle::Connected(active) = &self.lifecycle
                && active.fingerprint == fingerprint
            {
                let conn = active.conn;
                fx.push(PhoneEffect::CloseConnection { conn });
            }
            self.lifecycle = ConnLifecycle::NoDesktop;
            self.reset_desktop_scoped();
        }
    }

    fn reset_desktop_scoped(&mut self) {
        self.ownership = None;
        self.running = RunningStreams::default();
        self.desktop_routes = None;
        self.revision = Revision(0);
        self.mic_sent_epoch = None;
        self.playback_sent_epoch = None;
        self.stage = IntentStage::Synced;
        self.in_flight.retain(|_, rpc| rpc.kind.is_pairing());
    }

    fn begin_apply(&mut self, now: MonoMs, conn: ConnId, fx: &mut Vec<PhoneEffect>) {
        self.stage = IntentStage::Handshaking;
        self.send(
            now,
            conn,
            InFlightKind::GetState,
            ClientMessage::GetState {},
            fx,
        );
        self.send(
            now,
            conn,
            InFlightKind::GetOwnership,
            ClientMessage::GetOwnership {},
            fx,
        );
    }

    fn advance_apply(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        if self.stage != IntentStage::Handshaking {
            return;
        }
        if self.has_inflight(InFlightKind::GetState)
            || self.has_inflight(InFlightKind::GetOwnership)
        {
            return;
        }
        if !self.intent.is_active() {
            self.stage = IntentStage::Synced;
            return;
        }
        let takeover = match &self.intent {
            AudioIntent::Active { takeover, .. } => *takeover,
            AudioIntent::Stopped => None,
        };
        if self.owned_by_self() {
            self.stage = IntentStage::StartingStreams;
            self.ensure_streams_started(now, fx);
        } else if !self.intent.mic_effective() && !self.intent.playback_effective() {
            // Nothing effectively wanted: never steal the lease, not even
            // with an explicit takeover generation.
            self.stage = IntentStage::Synced;
        } else if let Some(conn) = self.active_conn() {
            self.stage = IntentStage::Acquiring;
            self.send(
                now,
                conn,
                InFlightKind::Acquire,
                ClientMessage::Acquire {
                    expected_generation: takeover,
                },
                fx,
            );
        }
    }

    /// Single authoritative reconciliation at the exit of every handler:
    /// closes hardware holding/opening directions that are no longer
    /// effectively wanted (or any direction while not connected+owned),
    /// then drives streams toward intent when connected and owned.
    fn reconcile(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        let fault_clears = match &self.error {
            Some(Failure::AudioFault {
                stream: Stream::Mic,
            }) => !self.intent.mic_effective(),
            Some(Failure::AudioFault {
                stream: Stream::Playback,
            }) => !self.intent.playback_effective(),
            _ => false,
        };
        if fault_clears {
            self.error = None;
        }
        let connected_owned = self.active_conn().is_some() && self.owned_by_self();
        let want_mic = self.intent.mic_effective();
        let want_playback = self.intent.playback_effective();
        let should_close = match &self.hardware {
            HardwareAudioState::Open {
                has_mic,
                has_playback,
            } => !connected_owned || (!want_mic && *has_mic) || (!want_playback && *has_playback),
            HardwareAudioState::Opening {
                want_mic: opening_mic,
                want_playback: opening_playback,
                ..
            } => {
                !connected_owned
                    || (!want_mic && *opening_mic)
                    || (!want_playback && *opening_playback)
            }
            _ => false,
        };
        if should_close {
            self.close_hardware(now, fx);
            return;
        }
        if connected_owned && self.intent.is_active() {
            self.ensure_streams_started(now, fx);
        }
    }
    fn ensure_streams_started(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        if !self.intent.is_active() {
            return;
        }
        let Some(conn) = self.active_conn() else {
            return;
        };
        let want_mic = self.intent.mic_effective();
        let want_playback = self.intent.playback_effective();
        if !want_mic
            && (self.running.mic.is_some() || self.mic_sent_epoch.is_some())
            && !self.has_inflight(InFlightKind::StopMic)
        {
            self.mic_sent_epoch = None;
            self.send(
                now,
                conn,
                InFlightKind::StopMic,
                ClientMessage::Stop {
                    stream: Stream::Mic,
                },
                fx,
            );
        }
        if !want_playback
            && (self.running.playback.is_some() || self.playback_sent_epoch.is_some())
            && !self.has_inflight(InFlightKind::StopPlayback)
        {
            self.playback_sent_epoch = None;
            self.send(
                now,
                conn,
                InFlightKind::StopPlayback,
                ClientMessage::Stop {
                    stream: Stream::Playback,
                },
                fx,
            );
        }
        let config = match &self.intent {
            AudioIntent::Active { config, .. } => Some(*config),
            AudioIntent::Stopped => None,
        };
        match &self.hardware {
            HardwareAudioState::Closed => {
                if (want_mic || want_playback)
                    && self.owned_by_self()
                    && let Some(config) = config
                {
                    let op = self.next_op();
                    self.hardware = HardwareAudioState::Opening {
                        op,
                        want_mic,
                        want_playback,
                        deadline: MonoMs(now.0.saturating_add(AUDIO_OPEN_TIMEOUT_MS)),
                    };
                    fx.push(PhoneEffect::OpenAudio {
                        op,
                        want_mic,
                        want_playback,
                        config,
                    });
                }
            }
            HardwareAudioState::Open {
                has_mic,
                has_playback,
            } => {
                let unwanted = (!want_mic && *has_mic) || (!want_playback && *has_playback);
                if unwanted {
                    let op = self.next_op();
                    self.hardware = HardwareAudioState::Closing {
                        op,
                        deadline: MonoMs(now.0.saturating_add(AUDIO_OPEN_TIMEOUT_MS)),
                    };
                    fx.push(PhoneEffect::CloseAudio { op });
                } else {
                    self.send_starts(now, conn, fx);
                }
            }
            HardwareAudioState::Opening { .. } | HardwareAudioState::Closing { .. } => {}
        }
    }

    /// Epoch space exhausted: fail loudly, close, and reconnect into a
    /// fresh per-connection epoch space instead of wrapping to 1 and
    /// deadlocking against the desktop's monotonic validation.
    fn epoch_exhausted(&mut self, now: MonoMs, conn: ConnId, fx: &mut Vec<PhoneEffect>, mic: bool) {
        self.error = Some(Failure::EpochExhausted);
        if mic {
            self.mic_epoch = 0;
            self.mic_sent_epoch = None;
        } else {
            self.playback_epoch = 0;
            self.playback_sent_epoch = None;
        }
        self.close_hardware(now, fx);
        fx.push(PhoneEffect::CloseConnection { conn });
        let attempt = self.current_attempt().saturating_add(1);
        self.lifecycle = if self.registry.selected().is_some() {
            ConnLifecycle::Reconnecting {
                attempt,
                retry_at: MonoMs(
                    now.0
                        .saturating_add(reconnect_delay(attempt, self.jitter_sample).0),
                ),
            }
        } else {
            ConnLifecycle::NoDesktop
        };
        self.stage = IntentStage::Synced;
    }

    fn send_starts(&mut self, now: MonoMs, conn: ConnId, fx: &mut Vec<PhoneEffect>) {
        if !self.intent.is_active() || !self.owned_by_self() {
            return;
        }
        let HardwareAudioState::Open {
            has_mic,
            has_playback,
        } = self.hardware
        else {
            return;
        };
        if self.intent.mic_effective() && has_mic && self.mic_sent_epoch.is_none() {
            match self.mic_epoch.checked_add(1) {
                Some(next) => {
                    self.mic_epoch = next;
                    let epoch = Epoch::new(next).unwrap_or(Epoch::MIN);
                    self.mic_sent_epoch = Some(epoch);
                    self.send(
                        now,
                        conn,
                        InFlightKind::StartMic,
                        ClientMessage::Start {
                            stream: Stream::Mic,
                            epoch,
                        },
                        fx,
                    );
                }
                None => {
                    self.epoch_exhausted(now, conn, fx, true);
                    return;
                }
            }
        }
        if self.intent.playback_effective() && has_playback && self.playback_sent_epoch.is_none() {
            match self.playback_epoch.checked_add(1) {
                Some(next) => {
                    self.playback_epoch = next;
                    let epoch = Epoch::new(next).unwrap_or(Epoch::MIN);
                    self.playback_sent_epoch = Some(epoch);
                    self.send(
                        now,
                        conn,
                        InFlightKind::StartPlayback,
                        ClientMessage::Start {
                            stream: Stream::Playback,
                            epoch,
                        },
                        fx,
                    );
                }
                None => self.epoch_exhausted(now, conn, fx, false),
            }
        }
    }

    fn on_audio_opened(
        &mut self,
        now: MonoMs,
        op: OpId,
        has_mic: bool,
        has_playback: bool,
        fx: &mut Vec<PhoneEffect>,
    ) {
        let (want_mic, want_playback) = match &self.hardware {
            HardwareAudioState::Opening {
                op: opening,
                want_mic,
                want_playback,
                ..
            } if *opening == op => (*want_mic, *want_playback),
            _ => return, // stale: a stop already superseded this opening
        };
        // Partial open: surface the refused direction, keep the other.
        if want_mic && !has_mic {
            self.error = Some(Failure::AudioFault {
                stream: Stream::Mic,
            });
        } else if want_playback && !has_playback {
            self.error = Some(Failure::AudioFault {
                stream: Stream::Playback,
            });
        } else if matches!(self.error, Some(Failure::AudioFault { .. })) {
            self.error = None;
        }
        self.hardware = HardwareAudioState::Open {
            has_mic,
            has_playback,
        };
        if self.intent.is_active() {
            self.ensure_streams_started(now, fx);
        } else {
            let close_op = self.next_op();
            self.hardware = HardwareAudioState::Closing {
                op: close_op,
                deadline: MonoMs(now.0.saturating_add(AUDIO_OPEN_TIMEOUT_MS)),
            };
            fx.push(PhoneEffect::CloseAudio { op: close_op });
        }
    }

    fn connect_failed(&mut self, now: MonoMs, op: OpId, failure: Failure) {
        if matches!(&self.lifecycle, ConnLifecycle::Connecting { op: connecting, .. } if *connecting == op)
        {
            self.lifecycle = if self.intent.is_active() {
                let attempt = self.current_attempt().saturating_add(1);
                ConnLifecycle::Reconnecting {
                    attempt,
                    retry_at: MonoMs(
                        now.0
                            .saturating_add(reconnect_delay(attempt, self.jitter_sample).0),
                    ),
                }
            } else {
                ConnLifecycle::Idle
            };
            self.error = Some(failure);
        } else if matches!(&self.pairing, PairingClientState::Connecting { op: pairing_op, .. } if *pairing_op == op)
        {
            self.pairing = PairingClientState::Idle;
            self.error = Some(failure);
        }
    }

    fn close_hardware(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        if matches!(
            self.hardware,
            HardwareAudioState::Open { .. } | HardwareAudioState::Opening { .. }
        ) {
            let op = self.next_op();
            self.hardware = HardwareAudioState::Closing {
                op,
                deadline: MonoMs(now.0.saturating_add(AUDIO_OPEN_TIMEOUT_MS)),
            };
            fx.push(PhoneEffect::CloseAudio { op });
        }
    }
    fn on_connected(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        op: OpId,
        verified_cert: CertDer,
        endpoint: SocketAddr,
        fx: &mut Vec<PhoneEffect>,
    ) {
        if matches!(&self.pairing, PairingClientState::Connecting { op: pairing_op, .. } if *pairing_op == op)
        {
            self.pairing_connected(now, conn, verified_cert, endpoint, fx);
            return;
        }
        let connecting_op = match &self.lifecycle {
            ConnLifecycle::Connecting { op: connecting, .. } => Some(*connecting),
            _ => None,
        };
        if connecting_op != Some(op) {
            fx.push(PhoneEffect::CloseConnection { conn });
            return;
        }
        let Some(selected) = self.registry.selected_desktop().cloned() else {
            fx.push(PhoneEffect::CloseConnection { conn });
            self.lifecycle = ConnLifecycle::NoDesktop;
            return;
        };
        if selected.certificate() != &verified_cert {
            fx.push(PhoneEffect::CloseConnection { conn });
            self.lifecycle = ConnLifecycle::Idle;
            self.error = Some(Failure::IdentityChanged);
            self.session_gen = self.session_gen.saturating_add(1);
            return;
        }
        let fingerprint = selected.fingerprint();
        if let Ok(true) = self
            .registry
            .record_verified_endpoint(&fingerprint, endpoint)
        {
            self.persist_registry(fx);
        }
        self.lifecycle = ConnLifecycle::Connected(ActiveConn {
            conn,
            endpoint,
            fingerprint,
        });
        self.session_gen = self.session_gen.saturating_add(1);
        // Every fresh connection starts with clean desktop-scoped state, so
        // a restarted desktop at a lower revision can never wedge this
        // phone in a permanent RevisionConflict.
        self.reset_desktop_scoped();
        self.begin_apply(now, conn, fx);
    }

    fn on_disconnected(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        code: crate::types::CloseCode,
        fx: &mut Vec<PhoneEffect>,
    ) {
        if matches!(self.pairing, PairingClientState::Connecting { .. })
            || (self.pairing_conn() == Some(conn)
                && !matches!(self.pairing, PairingClientState::Idle))
        {
            self.pairing = PairingClientState::Idle;
            self.error = Some(Failure::PairingFailed {
                outcome: crate::wire::PairFinalOutcome::Cancelled,
            });
        }
        let was_active =
            matches!(&self.lifecycle, ConnLifecycle::Connected(active) if active.conn == conn);
        let previous_ownership = self.ownership.clone();
        // Any disconnect closes the hardware: a stale disconnect for a
        // previous connection must not strand an open mic either.
        self.close_hardware(now, fx);
        if was_active {
            self.session_gen = self.session_gen.saturating_add(1);
            self.ownership = None;
            self.running = RunningStreams::default();
            self.mic_sent_epoch = None;
            self.playback_sent_epoch = None;
            self.stage = IntentStage::Synced;
            self.in_flight.retain(|_, rpc| rpc.kind.is_pairing());
            match code {
                crate::types::CloseCode::Forgotten => {
                    self.lifecycle = ConnLifecycle::Revoked;
                    self.error = Some(Failure::Revoked);
                }
                crate::types::CloseCode::Storage => {
                    self.lifecycle = if self.registry.selected().is_some() {
                        ConnLifecycle::Idle
                    } else {
                        ConnLifecycle::NoDesktop
                    };
                    self.error = Some(Failure::DesktopStorageFailed);
                }
                crate::types::CloseCode::Moved => {
                    self.lifecycle = if self.registry.selected().is_some() {
                        ConnLifecycle::Idle
                    } else {
                        ConnLifecycle::NoDesktop
                    };
                    self.error = Some(Failure::InUse {
                        owner: None,
                        generation: Generation(
                            previous_ownership
                                .map(|ownership| ownership.generation.0.saturating_add(1))
                                .unwrap_or(0),
                        ),
                    });
                }
                crate::types::CloseCode::Failed => {
                    // Non-retryable: same manual-recovery stop as
                    // Forgotten/Storage, never an auto-reconnect loop.
                    self.lifecycle = if self.registry.selected().is_some() {
                        ConnLifecycle::Idle
                    } else {
                        ConnLifecycle::NoDesktop
                    };
                    self.error = Some(Failure::DesktopUnavailable);
                }
                crate::types::CloseCode::Ended => {
                    if self.intent.is_active() && self.registry.selected().is_some() {
                        let attempt = self.current_attempt().saturating_add(1);
                        self.lifecycle = ConnLifecycle::Reconnecting {
                            attempt,
                            retry_at: MonoMs(
                                now.0
                                    .saturating_add(reconnect_delay(attempt, self.jitter_sample).0),
                            ),
                        };
                    } else {
                        self.lifecycle = if self.registry.selected().is_some() {
                            ConnLifecycle::Idle
                        } else {
                            ConnLifecycle::NoDesktop
                        };
                    }
                }
            }
        }
    }
    fn pairing_conn(&self) -> Option<ConnId> {
        match &self.pairing {
            PairingClientState::Idle | PairingClientState::Connecting { .. } => None,
            PairingClientState::AwaitingNonce { conn, .. }
            | PairingClientState::AwaitingApproval { conn, .. }
            | PairingClientState::Confirming { conn, .. }
            | PairingClientState::AwaitingFinal { conn, .. } => Some(*conn),
        }
    }

    fn pairing_connected(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        verified_cert: CertDer,
        endpoint: SocketAddr,
        fx: &mut Vec<PhoneEffect>,
    ) {
        let PairingClientState::Connecting {
            id,
            name,
            expected,
            trust,
            phone_nonce,
            ..
        } = std::mem::replace(&mut self.pairing, PairingClientState::Idle)
        else {
            return;
        };
        if verified_cert.fingerprint() != expected {
            // MITM or wrong desktop: never send PairRequest, never leak the
            // commitment (or a QR token) to an unverified peer.
            self.error = Some(Failure::IdentityChanged);
            fx.push(PhoneEffect::CloseConnection { conn });
            return;
        }
        let commitment = sas::commitment(&phone_nonce);
        let token = match trust {
            PairTrust::CameraQr { token } => PairToken::new(token.to_string()),
            PairTrust::RequireUserConfirm | PairTrust::UserTrustedMode => None,
        };
        let req = self.send(
            now,
            conn,
            InFlightKind::PairRequest,
            ClientMessage::PairRequest {
                id,
                name: name.clone(),
                commitment,
                token,
            },
            fx,
        );
        self.pairing = PairingClientState::AwaitingNonce {
            conn,
            req,
            id,
            commitment,
            phone_nonce,
            trust,
            name,
            endpoint,
            desktop_cert: verified_cert,
            deadline: MonoMs(now.0.saturating_add(PAIR_NONCE_TIMEOUT_MS)),
        };
    }

    fn user_pair_confirm(&mut self, now: MonoMs, accepted: bool, fx: &mut Vec<PhoneEffect>) {
        if !matches!(self.pairing, PairingClientState::Confirming { .. }) {
            return;
        }
        let PairingClientState::Confirming {
            conn,
            id,
            desktop_cert,
            name,
            endpoint,
            ..
        } = std::mem::replace(&mut self.pairing, PairingClientState::Idle)
        else {
            return;
        };
        let req = self.send(
            now,
            conn,
            InFlightKind::PairConfirm,
            ClientMessage::PairConfirm { id, accepted },
            fx,
        );
        self.pairing = PairingClientState::AwaitingFinal {
            conn,
            req,
            id,
            desktop_cert,
            name,
            endpoint,
            deadline: MonoMs(now.0.saturating_add(crate::wire::APPROVAL_WINDOW_MS)),
        };
    }

    fn on_rpc_reply(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        record: ServerRecord,
        fx: &mut Vec<PhoneEffect>,
    ) {
        if self.pairing_conn() == Some(conn) {
            match record {
                ServerRecord::Reply { id, message } => {
                    self.in_flight.remove(&id);
                    self.pairing_reply(now, conn, id, message, fx);
                }
                ServerRecord::Push { message } => self.on_push(message),
            }
            return;
        }
        if !matches!(&self.lifecycle, ConnLifecycle::Connected(active) if active.conn == conn) {
            return;
        }
        match record {
            ServerRecord::Push { message } => self.on_push(message),
            ServerRecord::Reply { id, message } => {
                let rpc = self.in_flight.remove(&id);
                match rpc {
                    None => self.fold_reply(&message, true),
                    Some(rpc) => self.reply_for_kind(now, rpc.kind, message, fx),
                }
            }
        }
    }

    fn fold_reply(&mut self, message: &ServerReply, strict_late: bool) {
        match message {
            ServerReply::Status { revision, running } => {
                self.adopt_status(*revision, *running, strict_late)
            }
            ServerReply::Ownership(ownership) => {
                self.adopt_ownership(ownership.clone(), strict_late)
            }
            ServerReply::Capabilities {
                desktop: Some(routes),
            } => {
                self.desktop_routes = Some(routes.clone());
                if routes.mic_available == Some(false) {
                    // No microphone: the desktop cannot be running the mic,
                    // so any folded running epoch is stale.
                    self.running.mic = None;
                }
                if routes.mic_available == Some(true)
                    && matches!(
                        self.error,
                        Some(Failure::ComputerRefused {
                            code: Code::RouteConflict
                        })
                    )
                {
                    self.mic_sent_epoch = None;
                }
                if routes.revision.0 > self.revision.0 {
                    self.revision = routes.revision;
                }
            }
            _ => {}
        }
    }

    fn adopt_status(&mut self, revision: Revision, running: RunningStreams, strict: bool) {
        if revision.0 > self.revision.0 || (!strict && revision.0 == self.revision.0) {
            self.revision = revision;
            self.running = running;
        }
    }

    fn adopt_ownership(&mut self, ownership: Ownership, strict: bool) {
        let newer = match &self.ownership {
            None => true,
            Some(current) => {
                ownership.generation.0 > current.generation.0
                    || (!strict && ownership.generation.0 == current.generation.0)
            }
        };
        if newer {
            let owned = ownership.owned_by_self();
            self.ownership = Some(ownership);
            if !owned {
                // Running streams belong to the current owner's session,
                // not ours; a folded epoch from a previous owner must not
                // survive losing (or never having) ownership.
                self.running = RunningStreams::default();
                self.mic_sent_epoch = None;
                self.playback_sent_epoch = None;
            }
        }
    }

    fn on_push(&mut self, message: ServerPush) {
        match message {
            ServerPush::DesktopRoutes(routes) => {
                if routes.mic_available == Some(false) {
                    self.running.mic = None;
                }
                if routes.mic_available == Some(true)
                    && matches!(
                        self.error,
                        Some(Failure::ComputerRefused {
                            code: Code::RouteConflict
                        })
                    )
                {
                    self.mic_sent_epoch = None;
                }
                if routes.revision.0 > self.revision.0 {
                    self.revision = routes.revision;
                }
                self.desktop_routes = Some(routes);
            }
            ServerPush::Ownership(ownership) => self.adopt_ownership(ownership, false),
            ServerPush::Status { revision, running } => self.adopt_status(revision, running, false),
            ServerPush::Error { code } => {
                self.error = Some(Failure::ComputerRefused { code });
            }
            ServerPush::PairFinal { outcome, .. } => {
                if !matches!(self.pairing, PairingClientState::Idle) {
                    self.pairing = PairingClientState::Idle;
                }
                if outcome != PairFinalOutcome::Committed {
                    self.error = Some(Failure::PairingFailed { outcome });
                }
            }
        }
    }

    fn reply_for_kind(
        &mut self,
        now: MonoMs,
        kind: InFlightKind,
        message: ServerReply,
        fx: &mut Vec<PhoneEffect>,
    ) {
        self.fold_reply(&message, false);
        match kind {
            InFlightKind::GetState => match &message {
                ServerReply::Status { .. } => self.advance_apply(now, fx),
                ServerReply::Error {
                    code: Code::Unauthorized,
                } => {
                    self.lifecycle = ConnLifecycle::Revoked;
                    self.error = Some(Failure::Revoked);
                    self.ownership = None;
                    self.stage = IntentStage::Synced;
                }
                ServerReply::Error { code } => {
                    self.error = Some(Failure::ComputerRefused { code: *code });
                    self.stage = IntentStage::Synced;
                }
                _ => self.advance_apply(now, fx),
            },
            InFlightKind::GetOwnership => self.advance_apply(now, fx),
            InFlightKind::Acquire => match &message {
                ServerReply::Ownership(ownership) if ownership.owned_by_self() => {
                    self.stage = IntentStage::StartingStreams;
                    self.ensure_streams_started(now, fx);
                }
                ServerReply::Ownership(ownership) => {
                    // Strict CAS: surface InUse and stop. Never auto-retry.
                    self.error = Some(Failure::InUse {
                        owner: ownership.owner_name().cloned(),
                        generation: ownership.generation,
                    });
                    self.stage = IntentStage::Synced;
                }
                ServerReply::Error { code } => {
                    self.error = Some(Failure::ComputerRefused { code: *code });
                    self.stage = IntentStage::Synced;
                }
                _ => {}
            },
            InFlightKind::StartMic => match message {
                ServerReply::Error { code } if code == Code::RouteConflict => {
                    // No microphone on the desktop: keep the sent marker so
                    // reconcile does not resend Start in a tight loop. A
                    // routes push reporting the mic back clears it.
                    self.error = Some(Failure::ComputerRefused { code });
                }
                ServerReply::Error { code } => {
                    self.error = Some(Failure::ComputerRefused { code });
                    self.mic_sent_epoch = None;
                }
                _ => {
                    if matches!(
                        self.error,
                        Some(Failure::ComputerRefused {
                            code: Code::RouteConflict
                        })
                    ) {
                        self.error = None;
                    }
                }
            },
            InFlightKind::StartPlayback => {
                if let ServerReply::Error { code } = message {
                    self.error = Some(Failure::ComputerRefused { code });
                    self.playback_sent_epoch = None;
                }
            }
            InFlightKind::ApplyRoute | InFlightKind::ApplyVoice => {
                if let ServerReply::Error { code } = message {
                    self.error = Some(Failure::ComputerRefused { code });
                }
            }
            InFlightKind::StopMic
            | InFlightKind::StopPlayback
            | InFlightKind::Release
            | InFlightKind::Capabilities => {
                if let ServerReply::Error { code } = message {
                    self.error = Some(Failure::ComputerRefused { code });
                }
            }
            InFlightKind::PairRequest | InFlightKind::PairReveal | InFlightKind::PairConfirm => {}
        }
    }

    fn pairing_committed(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        desktop_cert: CertDer,
        name: DisplayName,
        endpoint: SocketAddr,
        fx: &mut Vec<PhoneEffect>,
    ) {
        let fingerprint = desktop_cert.fingerprint();
        if self.pairing_forgotten.contains(&fingerprint) {
            self.error = Some(Failure::PairingFailed {
                outcome: crate::wire::PairFinalOutcome::Cancelled,
            });
            return;
        }
        let Some(desktop) = SavedDesktop::new(name, desktop_cert.clone(), endpoint) else {
            self.error = Some(Failure::DesktopUnavailable);
            return;
        };
        if self.registry.remember(desktop).is_err() {
            self.error = Some(Failure::DesktopUnavailable);
            return;
        }
        if let ConnLifecycle::Connected(active) = &self.lifecycle
            && active.conn != conn
        {
            let old = active.conn;
            fx.push(PhoneEffect::CloseConnection { conn: old });
        }
        self.close_hardware(now, fx);
        self.session_gen = self.session_gen.saturating_add(1);
        self.reset_desktop_scoped();
        self.persist_registry(fx);
        self.lifecycle = ConnLifecycle::Connected(ActiveConn {
            conn,
            endpoint,
            fingerprint,
        });
        self.stage = IntentStage::Synced;
        self.error = None;
    }
    fn pairing_reply(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        req: ReqId,
        message: ServerReply,
        fx: &mut Vec<PhoneEffect>,
    ) {
        // Every pairing reply is verified against the exact ReqId the
        // current phase is awaiting; stale ids are ignored.
        let expected_req = match (&self.pairing, &message) {
            (PairingClientState::AwaitingNonce { req, .. }, ServerReply::PairNonce { .. }) => {
                Some(*req)
            }
            (
                PairingClientState::AwaitingApproval { req, .. },
                ServerReply::PairAwaitingConfirm { .. },
            ) => Some(*req),
            (PairingClientState::AwaitingFinal { req, .. }, ServerReply::PairFinal { .. }) => {
                Some(*req)
            }
            (PairingClientState::AwaitingNonce { req, .. }, ServerReply::PairFinal { .. }) => {
                Some(*req)
            }
            (PairingClientState::AwaitingApproval { req, .. }, ServerReply::PairFinal { .. }) => {
                Some(*req)
            }
            (PairingClientState::AwaitingNonce { req, .. }, ServerReply::Error { .. })
            | (PairingClientState::AwaitingApproval { req, .. }, ServerReply::Error { .. })
            | (PairingClientState::AwaitingFinal { req, .. }, ServerReply::Error { .. }) => {
                Some(*req)
            }
            _ => None,
        };
        // PairFinal is terminal: accept it in any waiting phase even if
        // the phone has since advanced to a newer ReqId (the abort was
        // addressed to the request pending at abort time). The DeviceId
        // is still verified in the arm below.
        let is_pair_final = matches!(message, ServerReply::PairFinal { .. });
        if is_pair_final {
            let waiting = matches!(
                self.pairing,
                PairingClientState::AwaitingNonce { .. }
                    | PairingClientState::AwaitingApproval { .. }
                    | PairingClientState::AwaitingFinal { .. }
            );
            if !waiting {
                return;
            }
        } else if expected_req != Some(req) {
            return;
        }
        match message {
            ServerReply::PairNonce { nonce } => {
                let PairingClientState::AwaitingNonce {
                    id,
                    phone_nonce,
                    trust,
                    name,
                    endpoint,
                    desktop_cert,
                    ..
                } = std::mem::replace(&mut self.pairing, PairingClientState::Idle)
                else {
                    return;
                };
                // (req matched by the caller removing this req's tracking;
                // the state checks below verify it is still the awaited req.)
                let code = sas::verification_code(
                    self.registry.certificate().as_bytes(),
                    desktop_cert.as_bytes(),
                    &phone_nonce,
                    &nonce,
                );
                let reveal_req = self.send(
                    now,
                    conn,
                    InFlightKind::PairReveal,
                    ClientMessage::PairReveal { nonce: phone_nonce },
                    fx,
                );
                self.pairing = PairingClientState::AwaitingApproval {
                    conn,
                    req: reveal_req,
                    id,
                    code,
                    trusted_qr: matches!(
                        trust,
                        PairTrust::CameraQr { .. } | PairTrust::UserTrustedMode
                    ),
                    desktop_cert,
                    name,
                    endpoint,
                    deadline: MonoMs(now.0.saturating_add(crate::wire::APPROVAL_WINDOW_MS)),
                };
            }
            ServerReply::PairAwaitingConfirm { id: confirmed_id } => {
                match std::mem::replace(&mut self.pairing, PairingClientState::Idle.clone()) {
                    PairingClientState::AwaitingApproval {
                        id,
                        code,
                        trusted_qr,
                        desktop_cert,
                        name,
                        endpoint,
                        ..
                    } if id == confirmed_id => {
                        if trusted_qr {
                            let confirm_req = self.send(
                                now,
                                conn,
                                InFlightKind::PairConfirm,
                                ClientMessage::PairConfirm { id, accepted: true },
                                fx,
                            );
                            self.pairing = PairingClientState::AwaitingFinal {
                                conn,
                                req: confirm_req,
                                id,
                                desktop_cert,
                                name,
                                endpoint,
                                deadline: MonoMs(
                                    now.0.saturating_add(crate::wire::APPROVAL_WINDOW_MS),
                                ),
                            };
                        } else {
                            self.pairing = PairingClientState::Confirming {
                                conn,
                                id,
                                code,
                                trusted_qr,
                                desktop_cert,
                                name,
                                endpoint,
                                deadline: MonoMs(
                                    now.0.saturating_add(crate::wire::APPROVAL_WINDOW_MS),
                                ),
                            };
                        }
                    }
                    other => {
                        self.pairing = other;
                    }
                }
            }
            ServerReply::PairFinal {
                id: final_id,
                outcome,
            } => {
                let state_id = match &self.pairing {
                    PairingClientState::AwaitingNonce { id, .. }
                    | PairingClientState::AwaitingApproval { id, .. }
                    | PairingClientState::AwaitingFinal { id, .. } => Some(*id),
                    _ => None,
                };
                if state_id != Some(final_id) {
                    return;
                }
                let committed_fields = match &self.pairing {
                    PairingClientState::AwaitingFinal {
                        desktop_cert,
                        name,
                        endpoint,
                        ..
                    } => Some((desktop_cert.clone(), name.clone(), *endpoint)),
                    _ => None,
                };
                self.pairing = PairingClientState::Idle;
                if outcome == PairFinalOutcome::Committed
                    && let Some((desktop_cert, name, endpoint)) = committed_fields
                {
                    self.pairing_committed(now, conn, desktop_cert, name, endpoint, fx);
                } else {
                    self.error = Some(Failure::PairingFailed { outcome });
                }
            }
            ServerReply::Error { code } => {
                self.pairing = PairingClientState::Idle;
                self.error = Some(Failure::ComputerRefused { code });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::SavedDesktop;
    use crate::wire::OwnershipState;
    use std::net::SocketAddr;

    fn cert(byte: u8) -> CertDer {
        CertDer::new(vec![byte]).unwrap()
    }
    fn addr(text: &str) -> SocketAddr {
        text.parse().unwrap()
    }
    fn core_with_saved() -> PhoneCore {
        let mut registry = PhoneRegistry::new(cert(200), vec![9]).unwrap();
        registry
            .remember(
                SavedDesktop::new(
                    DisplayName::new("Studio").unwrap(),
                    cert(7),
                    addr("192.0.2.1:47165"),
                )
                .unwrap(),
            )
            .unwrap();
        PhoneCore::new(0, registry, 0)
    }
    fn connect(core: &mut PhoneCore, now: MonoMs) -> ConnId {
        core.handle(
            now,
            PhoneEvent::UserStart {
                takeover: None,
                mic: true,
                muted: false,
                playback: false,
                config: AudioRouteConfig {
                    voice: VoiceSettings::default(),
                    gain: GainDb::default(),
                },
            },
        );
        let conn = ConnId(1);
        core.handle(
            now,
            PhoneEvent::Connected {
                conn,
                op: OpId(1),
                verified_cert: cert(7),
                endpoint: addr("192.0.2.1:47165"),
            },
        );
        conn
    }

    #[test]
    fn late_reply_folds_without_a_tracking_entry() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        // Drain handshake replies by simulating desktop answers.
        let handshake: Vec<ReqId> = core.in_flight.keys().copied().collect();
        for req in &handshake {
            let kind = core.in_flight[req].kind;
            let message = match kind {
                InFlightKind::GetOwnership => ServerReply::Ownership(Ownership {
                    generation: Generation(3),
                    state: OwnershipState::OwnedBySelf,
                }),
                _ => ServerReply::Status {
                    revision: Revision(5),
                    running: RunningStreams::default(),
                },
            };
            core.handle(
                MonoMs(1),
                PhoneEvent::RpcReply {
                    conn,
                    record: ServerRecord::Reply { id: *req, message },
                },
            );
        }
        // A reply for a req that already timed out folds monotonically.
        let unknown = ReqId::new(999).unwrap();
        core.handle(
            MonoMs(2),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: unknown,
                    message: ServerReply::Status {
                        revision: Revision(9),
                        running: RunningStreams {
                            mic: Some(Epoch::MIN),
                            playback: None,
                        },
                    },
                },
            },
        );
        assert_eq!(core.revision, Revision(9));
        assert_eq!(core.running.mic, Some(Epoch::MIN));
        // An older revision does not rewind state.
        core.handle(
            MonoMs(3),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: unknown,
                    message: ServerReply::Status {
                        revision: Revision(4),
                        running: RunningStreams::default(),
                    },
                },
            },
        );
        assert_eq!(core.revision, Revision(9));
    }

    #[test]
    fn acquire_mismatch_never_auto_retries() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        // Answer GetState; answer GetOwnership as owned-by-other so the
        // Acquire goes out once with takeover=None.
        let replies: Vec<(ReqId, InFlightKind)> = core
            .in_flight
            .iter()
            .map(|(req, rpc)| (*req, rpc.kind))
            .collect();
        for (req, kind) in replies {
            let message = match kind {
                InFlightKind::GetOwnership => ServerReply::Ownership(Ownership {
                    generation: Generation(7),
                    state: OwnershipState::OwnedByOther {
                        owner: DisplayName::new("Other").unwrap(),
                    },
                }),
                _ => ServerReply::Status {
                    revision: Revision(1),
                    running: RunningStreams::default(),
                },
            };
            core.handle(
                MonoMs(1),
                PhoneEvent::RpcReply {
                    conn,
                    record: ServerRecord::Reply { id: req, message },
                },
            );
        }
        let acquire_reqs: Vec<ReqId> = core
            .in_flight
            .iter()
            .filter(|(_, rpc)| rpc.kind == InFlightKind::Acquire)
            .map(|(req, _)| *req)
            .collect();
        assert_eq!(acquire_reqs.len(), 1, "exactly one Acquire is sent");
        core.handle(
            MonoMs(2),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: acquire_reqs[0],
                    message: ServerReply::Ownership(Ownership {
                        generation: Generation(8),
                        state: OwnershipState::OwnedByOther {
                            owner: DisplayName::new("Other").unwrap(),
                        },
                    }),
                },
            },
        );
        assert!(
            core.in_flight
                .values()
                .all(|rpc| rpc.kind != InFlightKind::Acquire)
        );
        match core.snapshot().error {
            Some(Failure::InUse { generation, .. }) => assert_eq!(generation, Generation(8)),
            other => panic!("expected InUse, got {other:?}"),
        }
    }

    #[test]
    fn epoch_max_exhaustion_does_not_deadlock() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        core.mic_epoch = u32::MAX;
        // Complete the handshake as owner, then open the hardware: the
        // first StartMic would need epoch MAX+1.
        let handshake: Vec<ReqId> = core.in_flight.keys().copied().collect();
        let mut open_op = None;
        for req in &handshake {
            let kind = core.in_flight[req].kind;
            let message = match kind {
                InFlightKind::GetOwnership => ServerReply::Ownership(Ownership {
                    generation: Generation(1),
                    state: OwnershipState::OwnedBySelf,
                }),
                _ => ServerReply::Status {
                    revision: Revision(1),
                    running: RunningStreams::default(),
                },
            };
            let fx = core.handle(
                MonoMs(1),
                PhoneEvent::RpcReply {
                    conn,
                    record: ServerRecord::Reply { id: *req, message },
                },
            );
            for effect in fx {
                if let PhoneEffect::OpenAudio { op, .. } = effect {
                    open_op = Some(op);
                }
            }
        }
        let open_op = open_op.expect("hardware opens after ownership");
        let fx = core.handle(
            MonoMs(2),
            PhoneEvent::AudioOpened {
                op: open_op,
                has_mic: true,
                has_playback: false,
            },
        );
        assert_eq!(core.snapshot().error, Some(Failure::EpochExhausted));
        assert_eq!(
            core.mic_epoch, 0,
            "epoch space resets for the fresh session"
        );
        assert!(
            matches!(&core.lifecycle, ConnLifecycle::Reconnecting { .. }),
            "exhaustion must close and schedule a clean reconnect"
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::CloseConnection { .. })),
            "exhaustion must close the connection, got {fx:?}"
        );
        assert!(
            !fx.iter().any(|effect| matches!(
                effect,
                PhoneEffect::SendWire {
                    record: ClientRecord {
                        message: ClientMessage::Start { .. },
                        ..
                    },
                    ..
                }
            )),
            "no wrapped Start may be sent after exhaustion, got {fx:?}"
        );
        // The core is not wedged: a fresh deadline tick is handled cleanly.
        let _ = core.handle(MonoMs(3), PhoneEvent::DeadlineReached);
    }
}
