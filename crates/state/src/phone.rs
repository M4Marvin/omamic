use crate::registry::{PhoneRegistry, SavedDesktop};
use crate::sas;
use crate::types::{
    CertDer, Code, ConnId, DesktopRoutes, DeviceId, DisplayName, Epoch, Failure, Fingerprint,
    Generation, MonoMs, OpId, PairToken, ReqId, Revision, Route, Stream, VoiceSettings,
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
pub const RECONNECT_CAP_MS: u64 = 15_000;
pub const START_RETRY_CAP_MS: u64 = 2_000;
pub const DISCOVERY_REDIAL_COOLDOWN_MS: u64 = 2_000;

fn reconnect_delay(attempt: u32, jitter_sample: u64) -> MonoMs {
    let base = (500u64 << attempt.min(5)).min(RECONNECT_CAP_MS);
    MonoMs(base + jitter_sample % 250)
}

fn start_retry_delay(attempt: u32) -> MonoMs {
    MonoMs((250u64 << attempt.min(3)).min(START_RETRY_CAP_MS))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioPathPrefs {
    pub input: i32,
    pub source: i32,
    pub output: i32,
    pub raw_supported: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioRouteConfig {
    pub path: AudioPathPrefs,
}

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
    pub fn mic_wanted(&self) -> bool {
        matches!(
            self,
            AudioIntent::Active {
                directions: ActiveDirections::MicOnly { .. } | ActiveDirections::Duplex { .. },
                ..
            }
        )
    }
    pub fn is_active(&self) -> bool {
        matches!(self, AudioIntent::Active { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairTrust {
    RequireUserConfirm {
        expected: Option<Fingerprint>,
    },
    CameraQr {
        expected: Fingerprint,
        token: crate::pairing_uri::PairingToken,
    },
    UserTrustedMode {
        expected: Fingerprint,
    },
}
impl PairTrust {
    pub fn expected(self) -> Option<Fingerprint> {
        match self {
            PairTrust::RequireUserConfirm { expected } => expected,
            PairTrust::CameraQr { expected, .. } | PairTrust::UserTrustedMode { expected } => {
                Some(expected)
            }
        }
    }
    fn auto_confirms(self) -> bool {
        matches!(
            self,
            PairTrust::CameraQr { .. } | PairTrust::UserTrustedMode { .. }
        )
    }
    fn token(self) -> Option<PairToken> {
        match self {
            PairTrust::CameraQr { token, .. } => PairToken::new(token.to_string()),
            PairTrust::RequireUserConfirm { .. } | PairTrust::UserTrustedMode { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectTls {
    Pinned { cert: CertDer },
    Provisional,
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
        path: AudioPathPrefs,
        deadline: MonoMs,
    },
    Open {
        has_mic: bool,
        has_playback: bool,
        path: AudioPathPrefs,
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
    pub conn: ConnId,
    pub session_gen: u64,
    pub deadline: MonoMs,
}

#[derive(Clone, PartialEq, Eq)]
pub enum PairingClientState {
    Idle,
    Connecting {
        op: OpId,
        endpoint: SocketAddr,
        deadline: MonoMs,
        id: DeviceId,
        phone_name: DisplayName,
        desktop_name: DisplayName,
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
        desktop_name: DisplayName,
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
        desktop_name: DisplayName,
        endpoint: SocketAddr,
        deadline: MonoMs,
    },
    Confirming {
        conn: ConnId,
        id: DeviceId,
        code: String,
        trusted_qr: bool,
        desktop_cert: CertDer,
        desktop_name: DisplayName,
        endpoint: SocketAddr,
        deadline: MonoMs,
    },
    AwaitingFinal {
        conn: ConnId,
        req: ReqId,
        id: DeviceId,
        desktop_cert: CertDer,
        desktop_name: DisplayName,
        endpoint: SocketAddr,
        deadline: MonoMs,
    },
}

impl std::fmt::Debug for PairingClientState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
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
    UserSetMuted {
        muted: bool,
    },
    UserConnect,
    UserDisconnect,
    UserCancelPair,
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
        phone_name: DisplayName,
        desktop_name: DisplayName,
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
    RegistryPersisted {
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
        tls: ConnectTls,
    },
    CloseConnection {
        conn: ConnId,
    },
    CancelDial {
        op: OpId,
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
            PhoneEffect::OpenConnection { op, endpoint, tls } => f
                .debug_struct("OpenConnection")
                .field("op", op)
                .field("endpoint", endpoint)
                .field(
                    "tls",
                    &match tls {
                        ConnectTls::Pinned { .. } => "pinned",
                        ConnectTls::Provisional => "provisional",
                    },
                )
                .finish(),
            PhoneEffect::CloseConnection { conn } => f
                .debug_struct("CloseConnection")
                .field("conn", conn)
                .finish(),
            PhoneEffect::CancelDial { op } => f.debug_struct("CancelDial").field("op", op).finish(),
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AudioFailures {
    mic: bool,
    playback: bool,
}
impl AudioFailures {
    fn mark_stream(&mut self, stream: Stream) {
        match stream {
            Stream::Mic => self.mic = true,
            Stream::Playback => self.playback = true,
        }
    }
    fn blocks(self, mic: bool, playback: bool) -> bool {
        (mic && self.mic) || (playback && self.playback)
    }
    fn contains(&self, stream: Stream) -> bool {
        match stream {
            Stream::Mic => self.mic,
            Stream::Playback => self.playback,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum StreamSignalState {
    #[default]
    Idle,
    Starting {
        req: ReqId,
        epoch: Epoch,
    },
    Running {
        epoch: Epoch,
    },
    BlockedRoute,
    Backoff {
        retry_at: MonoMs,
        attempt: u32,
    },
    LatchedError,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct StreamTrack {
    epoch: u32,
    state: StreamSignalState,
    busy_attempts: u32,
}

impl StreamTrack {
    fn running_epoch(&self) -> Option<Epoch> {
        match self.state {
            StreamSignalState::Running { epoch } => Some(epoch),
            _ => None,
        }
    }

    fn is_starting(&self) -> bool {
        matches!(self.state, StreamSignalState::Starting { .. })
    }

    fn is_active_or_starting(&self) -> bool {
        matches!(
            self.state,
            StreamSignalState::Starting { .. } | StreamSignalState::Running { .. }
        )
    }

    fn can_start(&self) -> bool {
        matches!(self.state, StreamSignalState::Idle)
    }

    fn clear_on_disconnect(&mut self) {
        self.epoch = 0;
        self.state = StreamSignalState::Idle;
        self.busy_attempts = 0;
    }

    fn reset_desktop_state(&mut self) {
        self.state = StreamSignalState::Idle;
        self.busy_attempts = 0;
    }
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
    min_ownership_gen: Generation,
    revision: Revision,
    error: Option<Failure>,
    stage: IntentStage,
    next_req: u32,
    next_op: u64,
    persist_seq: u64,
    session_gen: u64,
    snapshot_version: u64,
    mic: StreamTrack,
    playback: StreamTrack,
    reconnect_attempt: u32,
    auto_reconnect: bool,
    last_dial_started: Option<MonoMs>,
    jitter_sample: u64,
    pairing_forgotten: std::collections::BTreeSet<Fingerprint>,
    failed_candidates: std::collections::BTreeSet<SocketAddr>,
    audio_failures: AudioFailures,
}

impl PhoneCore {
    pub fn new(incarnation: u32, registry: PhoneRegistry, reconnect_jitter_sample: u64) -> Self {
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
            min_ownership_gen: Generation(0),
            revision: Revision(0),
            error: None,
            stage: IntentStage::Synced,
            next_req: 1,
            next_op: 0,
            persist_seq: 0,
            session_gen: 0,
            snapshot_version: u64::from(incarnation) << 32,
            mic: StreamTrack::default(),
            playback: StreamTrack::default(),
            reconnect_attempt: 0,
            auto_reconnect: false,
            last_dial_started: None,
            jitter_sample: reconnect_jitter_sample,
            pairing_forgotten: std::collections::BTreeSet::new(),
            failed_candidates: std::collections::BTreeSet::new(),
            audio_failures: AudioFailures::default(),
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
                if !mic && !playback {
                    self.user_stop(now, &mut fx);
                } else {
                    let directions = match (mic, playback) {
                        (true, true) => ActiveDirections::Duplex { muted },
                        (true, false) => ActiveDirections::MicOnly { muted },
                        (false, true) => ActiveDirections::PlaybackOnly,
                        (false, false) => unreachable!("handled above"),
                    };
                    self.user_start(
                        AudioIntent::Active {
                            directions,
                            config,
                            takeover,
                        },
                        now,
                        &mut fx,
                    );
                }
            }
            PhoneEvent::UserStop => self.user_stop(now, &mut fx),
            PhoneEvent::UserSetMuted { muted } => self.user_set_muted(now, muted, &mut fx),
            PhoneEvent::UserConnect => self.user_connect(now, &mut fx),
            PhoneEvent::UserDisconnect => self.user_disconnect(now, &mut fx),
            PhoneEvent::UserCancelPair => self.user_cancel_pair(&mut fx),
            PhoneEvent::UserSelectDesktop { fingerprint } => {
                self.user_select(now, fingerprint, &mut fx)
            }
            PhoneEvent::UserForgetDesktop { fingerprint } => {
                self.user_forget(now, fingerprint, &mut fx)
            }
            PhoneEvent::UserApplyRoute { route } => {
                if let Some(conn) = self.active_conn() {
                    let revision = self.revision;
                    self.send_session(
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
                    self.send_session(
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
                    self.send_session(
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
                phone_name,
                desktop_name,
                trust,
                phone_nonce,
            } => {
                if phone_nonce == [0u8; 32] {
                    self.error = Some(Failure::PairingFailed {
                        outcome: crate::wire::PairFinalOutcome::Cancelled,
                    });
                } else if matches!(self.pairing, PairingClientState::Idle) {
                    self.pairing_forgotten.clear();
                    let op = self.next_op();
                    self.pairing = PairingClientState::Connecting {
                        op,
                        endpoint,
                        deadline: MonoMs(now.0.saturating_add(CONNECT_DEADLINE_MS)),
                        id,
                        phone_name,
                        desktop_name,
                        trust,
                        phone_nonce,
                    };
                    fx.push(PhoneEffect::OpenConnection {
                        op,
                        endpoint,
                        tls: ConnectTls::Provisional,
                    });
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
                if self.registry.selected() == Some(fingerprint)
                    && matches!(self.lifecycle, ConnLifecycle::Reconnecting { .. })
                    && self
                        .last_dial_started
                        .is_none_or(|t| now.0.saturating_sub(t.0) >= DISCOVERY_REDIAL_COOLDOWN_MS)
                {
                    let attempt = self.reconnect_attempt;
                    self.start_connecting(now, attempt, &mut fx);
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
            | PhoneEvent::HandoffFailed { op, failure } => {
                self.connect_failed(now, op, failure, &mut fx)
            }
            PhoneEvent::RpcReply { conn, record } => self.on_rpc_reply(now, conn, record, &mut fx),
            PhoneEvent::AudioOpened {
                op,
                has_mic,
                has_playback,
            } => self.on_audio_opened(now, op, has_mic, has_playback, &mut fx),
            PhoneEvent::AudioOpenFailed { op, failure } => {
                if let HardwareAudioState::Opening {
                    op: opening,
                    want_mic,
                    want_playback,
                    ..
                } = &self.hardware
                    && *opening == op
                {
                    let (want_mic, want_playback) = (*want_mic, *want_playback);
                    self.fail_audio_open(want_mic, want_playback, failure);
                }
            }
            PhoneEvent::AudioClosed { op } => {
                if matches!(&self.hardware, HardwareAudioState::Closing { op: closing, .. } if *closing == op)
                {
                    self.hardware = HardwareAudioState::Closed;
                }
            }
            PhoneEvent::AudioFault { direction } => {
                match direction {
                    Stream::Mic => self.mic.state = StreamSignalState::Idle,
                    Stream::Playback => self.playback.state = StreamSignalState::Idle,
                }
                self.audio_failures.mark_stream(direction);
                self.error = Some(Failure::AudioFault { stream: direction });
                self.close_hardware(now, &mut fx);
            }
            PhoneEvent::AudioDeviceChanged => {
                self.audio_failures = AudioFailures::default();
                if matches!(
                    self.error,
                    Some(Failure::AudioUnavailable | Failure::AudioFault { .. })
                ) {
                    self.error = None;
                }
                self.close_hardware(now, &mut fx);
            }
            PhoneEvent::RegistryPersistFailed { seq } => {
                if seq == self.persist_seq {
                    self.error = Some(Failure::LocalStorageFailed);
                }
            }
            PhoneEvent::RegistryPersisted { seq } => {
                if seq == self.persist_seq
                    && matches!(self.error, Some(Failure::LocalStorageFailed))
                {
                    self.error = None;
                }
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

    pub fn running_streams(&self) -> RunningStreams {
        RunningStreams {
            mic: self.mic.running_epoch(),
            playback: self.playback.running_epoch(),
        }
    }

    pub fn client_identity(&self) -> (&CertDer, &[u8]) {
        (self.registry.certificate(), self.registry.private_key())
    }

    fn direction_view(&self, stream: Stream) -> DirectionView {
        let wanted = match stream {
            Stream::Mic => self.intent.mic_wanted(),
            Stream::Playback => self.intent.playback_effective(),
        };
        if !wanted {
            return DirectionView::Stopped;
        }
        let effective = match stream {
            Stream::Mic => self.intent.mic_effective(),
            Stream::Playback => self.intent.playback_effective(),
        };
        if matches!(&self.error, Some(Failure::AudioFault { stream: fault }) if *fault == stream) {
            return DirectionView::Error(Failure::AudioFault { stream });
        }
        if self.audio_failures.contains(stream) {
            let err = match &self.error {
                Some(Failure::AudioUnavailable) => Failure::AudioUnavailable,
                _ => Failure::AudioFault { stream },
            };
            return DirectionView::Error(err);
        }
        if !effective {
            return DirectionView::Stopped;
        }
        let connected = matches!(self.lifecycle, ConnLifecycle::Connected(_));
        let hw_open = match (stream, &self.hardware) {
            (Stream::Mic, HardwareAudioState::Open { has_mic, .. }) => *has_mic,
            (Stream::Playback, HardwareAudioState::Open { has_playback, .. }) => *has_playback,
            _ => false,
        };
        let track = match stream {
            Stream::Mic => &self.mic,
            Stream::Playback => &self.playback,
        };
        if connected && hw_open && track.running_epoch().is_some() {
            return DirectionView::Running;
        }
        let opening = match (stream, &self.hardware) {
            (Stream::Mic, HardwareAudioState::Opening { want_mic, .. }) => *want_mic,
            (Stream::Playback, HardwareAudioState::Opening { want_playback, .. }) => *want_playback,
            _ => false,
        };
        if opening || track.is_starting() {
            return DirectionView::Starting;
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
        let id = ReqId::new(self.next_req).unwrap_or(ReqId::MIN);
        self.next_req = self.next_req.saturating_add(1).max(1);
        id
    }

    fn send_session(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        kind: InFlightKind,
        message: ClientMessage,
        fx: &mut Vec<PhoneEffect>,
    ) -> ReqId {
        debug_assert!(!kind.is_pairing());
        let id = self.alloc_req();
        self.in_flight.insert(
            id,
            InFlightRpc {
                kind,
                conn,
                session_gen: self.session_gen,
                deadline: MonoMs(now.0.saturating_add(RPC_TIMEOUT_MS)),
            },
        );
        fx.push(PhoneEffect::SendWire {
            conn,
            record: ClientRecord::new(id, message),
        });
        id
    }

    fn send_pairing(
        &mut self,
        conn: ConnId,
        message: ClientMessage,
        fx: &mut Vec<PhoneEffect>,
    ) -> ReqId {
        let id = self.alloc_req();
        fx.push(PhoneEffect::SendWire {
            conn,
            record: ClientRecord::new(id, message),
        });
        id
    }

    fn has_inflight(&self, kind: InFlightKind) -> bool {
        self.in_flight
            .values()
            .any(|rpc| rpc.kind == kind && rpc.session_gen == self.session_gen)
    }

    pub fn active_conn(&self) -> Option<ConnId> {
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
                self.error = Some(Failure::LocalStorageFailed);
            }
        }
    }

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
        for track in [&self.mic, &self.playback] {
            if let StreamSignalState::Backoff { retry_at, .. } = track.state {
                consider(Some(retry_at));
            }
        }
        best
    }

    fn sweep(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        let expired: Vec<(ReqId, InFlightRpc)> = self
            .in_flight
            .iter()
            .filter(|(_, rpc)| now.0 >= rpc.deadline.0)
            .map(|(req, rpc)| (*req, *rpc))
            .collect();
        if !expired.is_empty() {
            let mut active_timeout = false;
            for (req, rpc) in &expired {
                self.in_flight.remove(req);
                if rpc.session_gen != self.session_gen {
                    continue;
                }
                active_timeout = true;
                match rpc.kind {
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
                    InFlightKind::StartMic => {
                        if matches!(self.mic.state, StreamSignalState::Starting { req: r, .. } if r == *req)
                        {
                            self.mic.state = StreamSignalState::Idle;
                        }
                    }
                    InFlightKind::StartPlayback => {
                        if matches!(self.playback.state, StreamSignalState::Starting { req: r, .. } if r == *req)
                        {
                            self.playback.state = StreamSignalState::Idle;
                        }
                    }
                    _ => {}
                }
            }
            if active_timeout {
                self.error = Some(Failure::ControlTimeout);
            }
        }

        if matches!(self.mic.state, StreamSignalState::Backoff { retry_at, .. } if now.0 >= retry_at.0)
        {
            self.mic.state = StreamSignalState::Idle;
        }
        if matches!(self.playback.state, StreamSignalState::Backoff { retry_at, .. } if now.0 >= retry_at.0)
        {
            self.playback.state = StreamSignalState::Idle;
        }

        let opening_expired = match &self.hardware {
            HardwareAudioState::Opening {
                want_mic,
                want_playback,
                deadline,
                ..
            } if now.0 >= deadline.0 => Some((*want_mic, *want_playback)),
            _ => None,
        };
        if let Some((want_mic, want_playback)) = opening_expired {
            if want_mic {
                self.audio_failures.mark_stream(Stream::Mic);
            }
            if want_playback {
                self.audio_failures.mark_stream(Stream::Playback);
            }
            self.error = Some(Failure::AudioUnavailable);
            self.close_hardware(now, fx);
        }

        let closing_expired = matches!(
            &self.hardware,
            HardwareAudioState::Closing { deadline, .. } if now.0 >= deadline.0
        );
        if closing_expired {
            self.hardware = HardwareAudioState::Closed;
        }

        let pairing_expired = match &self.pairing {
            PairingClientState::Idle => false,
            PairingClientState::Connecting { deadline, .. }
            | PairingClientState::AwaitingNonce { deadline, .. }
            | PairingClientState::AwaitingApproval { deadline, .. }
            | PairingClientState::Confirming { deadline, .. }
            | PairingClientState::AwaitingFinal { deadline, .. } => now.0 >= deadline.0,
        };
        if pairing_expired {
            self.abort_pairing(fx, Some(Failure::PairingTimedOut));
        }

        let connecting_expired = match &self.lifecycle {
            ConnLifecycle::Connecting {
                endpoint, deadline, ..
            } if now.0 >= deadline.0 => Some(*endpoint),
            _ => None,
        };
        if let Some(failed_endpoint) = connecting_expired {
            self.failed_candidates.insert(failed_endpoint);
            self.schedule_reconnect(now, fx);
            self.error = Some(Failure::ConnectTimeout);
        }

        let retry_due = matches!(
            &self.lifecycle,
            ConnLifecycle::Reconnecting { retry_at, .. } if now.0 >= retry_at.0
        );
        if retry_due && self.registry.selected().is_some() {
            let attempt = self.reconnect_attempt;
            self.start_connecting(now, attempt, fx);
        }
    }

    fn start_connecting(&mut self, now: MonoMs, attempt: u32, fx: &mut Vec<PhoneEffect>) {
        let Some(selected) = self.registry.selected_desktop().cloned() else {
            self.set_lifecycle(ConnLifecycle::NoDesktop, fx);
            self.error = Some(Failure::NoDesktopSelected);
            return;
        };
        if matches!(
            self.error,
            Some(Failure::ConnectTimeout | Failure::DesktopUnavailable)
        ) {
            self.error = None;
        }
        self.last_dial_started = Some(now);
        let op = self.next_op();
        let verified = selected.verified_endpoint();
        let mut candidates: Vec<SocketAddr> = Vec::new();
        if let Some(list) = self.discovery.get(&selected.fingerprint()) {
            for candidate in list.iter().rev() {
                if !candidates.contains(candidate) {
                    candidates.push(*candidate);
                }
            }
        }
        if !candidates.contains(&verified) {
            candidates.push(verified);
        }
        let endpoint = if let Some(found) = candidates
            .iter()
            .find(|candidate| !self.failed_candidates.contains(candidate))
        {
            *found
        } else {
            self.failed_candidates.clear();
            candidates[0]
        };
        self.set_lifecycle(
            ConnLifecycle::Connecting {
                op,
                endpoint,
                deadline: MonoMs(now.0.saturating_add(CONNECT_DEADLINE_MS)),
                attempt,
            },
            fx,
        );
        fx.push(PhoneEffect::OpenConnection {
            op,
            endpoint,
            tls: ConnectTls::Pinned {
                cert: selected.certificate().clone(),
            },
        });
    }

    fn user_start(&mut self, intent: AudioIntent, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        self.auto_reconnect = true;
        self.intent = intent;
        self.error = None;
        self.audio_failures = AudioFailures::default();
        self.failed_candidates.clear();
        self.mic.busy_attempts = 0;
        self.playback.busy_attempts = 0;
        if matches!(
            self.mic.state,
            StreamSignalState::BlockedRoute
                | StreamSignalState::Backoff { .. }
                | StreamSignalState::LatchedError
        ) {
            self.mic.state = StreamSignalState::Idle;
        }
        if matches!(
            self.playback.state,
            StreamSignalState::BlockedRoute
                | StreamSignalState::Backoff { .. }
                | StreamSignalState::LatchedError
        ) {
            self.playback.state = StreamSignalState::Idle;
        }
        match &self.lifecycle {
            ConnLifecycle::Connected(active) => {
                let conn = active.conn;
                match self.stage {
                    IntentStage::Synced => self.begin_apply(now, conn, fx),
                    IntentStage::StartingStreams => self.ensure_streams_started(now, fx),
                    IntentStage::Handshaking | IntentStage::Acquiring => {}
                }
            }
            ConnLifecycle::Connecting { .. } => {}
            ConnLifecycle::Reconnecting { .. } | ConnLifecycle::Idle => {
                self.reconnect_attempt = 0;
                self.start_connecting(now, 0, fx);
            }
            ConnLifecycle::NoDesktop => self.error = Some(Failure::NoDesktopSelected),
            ConnLifecycle::Revoked => self.error = Some(Failure::Revoked),
        }
    }

    fn stop_active_streams(&mut self, now: MonoMs, was_acquiring: bool, fx: &mut Vec<PhoneEffect>) {
        let Some(conn) = self.active_conn() else {
            return;
        };
        if self.mic.is_active_or_starting() && !self.has_inflight(InFlightKind::StopMic) {
            self.send_session(
                now,
                conn,
                InFlightKind::StopMic,
                ClientMessage::Stop {
                    stream: Stream::Mic,
                },
                fx,
            );
        }
        if self.playback.is_active_or_starting() && !self.has_inflight(InFlightKind::StopPlayback) {
            self.send_session(
                now,
                conn,
                InFlightKind::StopPlayback,
                ClientMessage::Stop {
                    stream: Stream::Playback,
                },
                fx,
            );
        }
        self.mic.state = StreamSignalState::Idle;
        self.playback.state = StreamSignalState::Idle;
        if (self.owned_by_self() || was_acquiring) && !self.has_inflight(InFlightKind::Release) {
            if let Some(current) = self.ownership.take() {
                self.min_ownership_gen = Generation(current.generation.0.saturating_add(1));
            }
            self.send_session(
                now,
                conn,
                InFlightKind::Release,
                ClientMessage::Release {},
                fx,
            );
        }
    }

    fn user_stop(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        let was_acquiring =
            self.stage == IntentStage::Acquiring || self.has_inflight(InFlightKind::Acquire);
        self.intent = AudioIntent::Stopped;
        self.stage = IntentStage::Synced;
        self.reconnect_attempt = 0;
        self.failed_candidates.clear();
        self.session_gen = self.session_gen.saturating_add(1);
        self.in_flight.retain(|_, rpc| {
            matches!(
                rpc.kind,
                InFlightKind::StopMic | InFlightKind::StopPlayback | InFlightKind::Release
            )
        });
        for rpc in self.in_flight.values_mut() {
            rpc.session_gen = self.session_gen;
        }
        match &mut self.lifecycle {
            ConnLifecycle::Connecting { .. } | ConnLifecycle::Reconnecting { .. } => {
                let next = if self.registry.selected().is_some() {
                    ConnLifecycle::Idle
                } else {
                    ConnLifecycle::NoDesktop
                };
                self.set_lifecycle(next, fx);
            }
            _ => {}
        }
        self.stop_active_streams(now, was_acquiring, fx);
        self.close_hardware(now, fx);
    }

    fn user_set_muted(&mut self, now: MonoMs, muted: bool, fx: &mut Vec<PhoneEffect>) {
        let unmuted_active = match &mut self.intent {
            AudioIntent::Stopped => return,
            AudioIntent::Active { directions, .. } => match directions {
                ActiveDirections::MicOnly { muted: current }
                | ActiveDirections::Duplex { muted: current } => {
                    *current = muted;
                    !muted
                }
                ActiveDirections::PlaybackOnly => return,
            },
        };
        if unmuted_active {
            self.mic.busy_attempts = 0;
            if matches!(
                self.mic.state,
                StreamSignalState::Backoff { .. } | StreamSignalState::LatchedError
            ) {
                self.mic.state = StreamSignalState::Idle;
            }
        }
        if unmuted_active
            && self.stage == IntentStage::Synced
            && let Some(conn) = self.active_conn()
        {
            self.begin_apply(now, conn, fx);
        }
    }

    fn user_connect(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        if self.registry.selected().is_none() {
            return;
        }
        self.auto_reconnect = true;
        self.error = None;
        match &self.lifecycle {
            ConnLifecycle::Idle => {
                self.reconnect_attempt = 0;
                self.start_connecting(now, 0, fx);
            }
            ConnLifecycle::Reconnecting { attempt, .. } => {
                let attempt = *attempt;
                self.reconnect_attempt = attempt;
                self.start_connecting(now, attempt, fx);
            }
            _ => {}
        }
    }

    fn user_disconnect(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        self.auto_reconnect = false;
        self.reconnect_attempt = 0;
        if matches!(
            self.error,
            Some(Failure::ConnectTimeout | Failure::DesktopUnavailable)
        ) {
            self.error = None;
        }
        self.intent = AudioIntent::Stopped;
        self.failed_candidates.clear();
        self.session_gen = self.session_gen.saturating_add(1);
        if let Some(conn) = self.active_conn() {
            self.stop_active_streams(now, false, fx);
            fx.push(PhoneEffect::CloseConnection { conn });
        }
        self.mic.clear_on_disconnect();
        self.playback.clear_on_disconnect();
        self.reset_desktop_scoped();
        let next = if self.registry.selected().is_some() {
            ConnLifecycle::Idle
        } else {
            ConnLifecycle::NoDesktop
        };
        self.set_lifecycle(next, fx);
        self.close_hardware(now, fx);
    }

    fn user_cancel_pair(&mut self, fx: &mut Vec<PhoneEffect>) {
        if matches!(self.pairing, PairingClientState::Idle) {
            return;
        }
        self.abort_pairing(fx, None);
    }

    fn user_select(&mut self, now: MonoMs, fingerprint: Fingerprint, fx: &mut Vec<PhoneEffect>) {
        if self.registry.select(&fingerprint).is_err() {
            self.error = Some(Failure::DesktopUnavailable);
            return;
        }
        self.persist_registry(fx);
        self.session_gen = self.session_gen.saturating_add(1);
        self.failed_candidates.clear();
        self.reconnect_attempt = 0;
        let previous = self.active_conn();
        self.mic.clear_on_disconnect();
        self.playback.clear_on_disconnect();
        self.reset_desktop_scoped();
        self.error = None;
        if let Some(conn) = previous {
            fx.push(PhoneEffect::CloseConnection { conn });
        }
        if self.auto_reconnect || self.intent.is_active() {
            self.start_connecting(now, 0, fx);
        } else {
            let next = if self.registry.selected().is_some() {
                ConnLifecycle::Idle
            } else {
                ConnLifecycle::NoDesktop
            };
            self.set_lifecycle(next, fx);
        }
    }

    fn user_forget(&mut self, now: MonoMs, fingerprint: Fingerprint, fx: &mut Vec<PhoneEffect>) {
        self.pairing_forgotten.insert(fingerprint);
        self.failed_candidates.clear();
        let was_selected = self.registry.selected() == Some(fingerprint);
        self.registry.forget(&fingerprint);
        self.discovery.remove(&fingerprint);
        self.persist_registry(fx);
        if was_selected {
            self.auto_reconnect = false;
            self.reconnect_attempt = 0;
            self.intent = AudioIntent::Stopped;
            self.stage = IntentStage::Synced;
            self.session_gen = self.session_gen.saturating_add(1);
            let previous = self.active_conn();
            self.stop_active_streams(now, false, fx);
            if let Some(conn) = previous {
                fx.push(PhoneEffect::CloseConnection { conn });
            }
            self.close_hardware(now, fx);
            self.mic.clear_on_disconnect();
            self.playback.clear_on_disconnect();
            self.reset_desktop_scoped();
            self.error = None;
            let next = if self.registry.selected().is_some() {
                ConnLifecycle::Idle
            } else {
                ConnLifecycle::NoDesktop
            };
            self.set_lifecycle(next, fx);
        }
    }

    fn reset_desktop_scoped(&mut self) {
        self.ownership = None;
        self.min_ownership_gen = Generation(0);
        self.desktop_routes = None;
        self.revision = Revision(0);
        self.mic.reset_desktop_state();
        self.playback.reset_desktop_state();
        self.audio_failures = AudioFailures::default();
        self.stage = IntentStage::Synced;
        self.in_flight.clear();
    }

    fn begin_apply(&mut self, now: MonoMs, conn: ConnId, fx: &mut Vec<PhoneEffect>) {
        self.stage = IntentStage::Handshaking;
        self.send_session(
            now,
            conn,
            InFlightKind::GetState,
            ClientMessage::GetState {},
            fx,
        );
        self.send_session(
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
        self.failed_candidates.clear();
        if self.has_inflight(InFlightKind::GetState)
            || self.has_inflight(InFlightKind::GetOwnership)
        {
            return;
        }
        self.reconnect_attempt = 0;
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
        } else if !self.intent.mic_wanted() && !self.intent.playback_effective() {
            self.stage = IntentStage::Synced;
        } else if let Some(conn) = self.active_conn() {
            self.stage = IntentStage::Acquiring;
            self.send_session(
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

    fn reconcile(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        if !self.intent.is_active()
            && self.owned_by_self()
            && !self.has_inflight(InFlightKind::Release)
        {
            self.stop_active_streams(now, false, fx);
        }
        if !self.intent.mic_wanted() {
            self.audio_failures.mic = false;
            if matches!(
                self.error,
                Some(Failure::AudioFault {
                    stream: Stream::Mic
                })
            ) {
                self.error = None;
            }
        }
        if !self.intent.playback_effective() {
            self.audio_failures.playback = false;
            if matches!(
                self.error,
                Some(Failure::AudioFault {
                    stream: Stream::Playback
                })
            ) {
                self.error = None;
            }
        }
        let connected_owned = self.active_conn().is_some() && self.owned_by_self();
        let want_mic = self.intent.mic_wanted();
        let want_playback = self.intent.playback_effective();
        let desired_path = match &self.intent {
            AudioIntent::Active { config, .. } => Some(config.path),
            AudioIntent::Stopped => None,
        };
        let should_close = match &self.hardware {
            HardwareAudioState::Open {
                has_mic,
                has_playback,
                path,
            } => {
                let excess = (*has_mic && !want_mic) || (*has_playback && !want_playback);
                let missing = (want_mic && !*has_mic && !self.audio_failures.contains(Stream::Mic))
                    || (want_playback
                        && !*has_playback
                        && !self.audio_failures.contains(Stream::Playback));
                let path_changed = desired_path.is_some_and(|next_path| next_path != *path);
                !connected_owned || excess || missing || path_changed
            }
            HardwareAudioState::Opening {
                want_mic: opening_mic,
                want_playback: opening_playback,
                path,
                ..
            } => {
                let path_changed = desired_path.is_some_and(|next_path| next_path != *path);
                !connected_owned
                    || (*opening_mic && !want_mic)
                    || (*opening_playback && !want_playback)
                    || path_changed
            }
            _ => false,
        };
        if should_close {
            self.close_hardware(now, fx);
            return;
        }
        if connected_owned && self.intent.is_active() && self.stage == IntentStage::StartingStreams
        {
            self.ensure_streams_started(now, fx);
        }
    }

    fn ensure_streams_started(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        if !self.intent.is_active() || self.stage != IntentStage::StartingStreams {
            return;
        }
        let Some(conn) = self.active_conn() else {
            return;
        };
        let want_mic = self.intent.mic_wanted();
        let want_playback = self.intent.playback_effective();
        let stream_mic = self.intent.mic_effective();
        if !stream_mic
            && self.mic.is_active_or_starting()
            && !self.has_inflight(InFlightKind::StopMic)
        {
            self.mic.state = StreamSignalState::Idle;
            self.send_session(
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
            && self.playback.is_active_or_starting()
            && !self.has_inflight(InFlightKind::StopPlayback)
        {
            self.playback.state = StreamSignalState::Idle;
            self.send_session(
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
                    && !self.audio_failures.blocks(want_mic, want_playback)
                    && self.owned_by_self()
                    && let Some(config) = config
                {
                    let op = self.next_op();
                    self.hardware = HardwareAudioState::Opening {
                        op,
                        want_mic,
                        want_playback,
                        path: config.path,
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
                path,
            } => {
                let excess = (*has_mic && !want_mic) || (*has_playback && !want_playback);
                let missing = (want_mic && !*has_mic && !self.audio_failures.contains(Stream::Mic))
                    || (want_playback
                        && !*has_playback
                        && !self.audio_failures.contains(Stream::Playback));
                let path_changed = config.is_some_and(|cfg| cfg.path != *path);
                if excess || missing || path_changed {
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

    fn epoch_exhausted(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        fx: &mut Vec<PhoneEffect>,
        _mic: bool,
    ) {
        self.error = Some(Failure::EpochExhausted);
        self.mic.clear_on_disconnect();
        self.playback.clear_on_disconnect();
        self.session_gen = self.session_gen.saturating_add(1);
        self.close_hardware(now, fx);
        self.reset_desktop_scoped();
        fx.push(PhoneEffect::CloseConnection { conn });
        self.reconnect_attempt = self.reconnect_attempt.saturating_add(1);
        let attempt = self.reconnect_attempt;
        let next = if self.registry.selected().is_some() {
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
        self.set_lifecycle(next, fx);
    }

    fn send_starts(&mut self, now: MonoMs, conn: ConnId, fx: &mut Vec<PhoneEffect>) {
        if !self.intent.is_active() || !self.owned_by_self() {
            return;
        }
        let HardwareAudioState::Open {
            has_mic,
            has_playback,
            ..
        } = self.hardware
        else {
            return;
        };
        if self.intent.mic_effective() && has_mic && self.mic.can_start() {
            match self.mic.epoch.checked_add(1) {
                Some(next) => {
                    self.mic.epoch = next;
                    let epoch = Epoch::new(next).unwrap_or(Epoch::MIN);
                    let req = self.send_session(
                        now,
                        conn,
                        InFlightKind::StartMic,
                        ClientMessage::Start {
                            stream: Stream::Mic,
                            epoch,
                        },
                        fx,
                    );
                    self.mic.state = StreamSignalState::Starting { req, epoch };
                }
                None => {
                    self.epoch_exhausted(now, conn, fx, true);
                    return;
                }
            }
        }
        if self.intent.playback_effective() && has_playback && self.playback.can_start() {
            match self.playback.epoch.checked_add(1) {
                Some(next) => {
                    self.playback.epoch = next;
                    let epoch = Epoch::new(next).unwrap_or(Epoch::MIN);
                    let req = self.send_session(
                        now,
                        conn,
                        InFlightKind::StartPlayback,
                        ClientMessage::Start {
                            stream: Stream::Playback,
                            epoch,
                        },
                        fx,
                    );
                    self.playback.state = StreamSignalState::Starting { req, epoch };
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
        let (want_mic, want_playback, path) = match &self.hardware {
            HardwareAudioState::Opening {
                op: opening,
                want_mic,
                want_playback,
                path,
                ..
            } if *opening == op => (*want_mic, *want_playback, *path),
            _ => {
                if matches!(self.hardware, HardwareAudioState::Closed) && (has_mic || has_playback)
                {
                    let close_op = self.next_op();
                    self.hardware = HardwareAudioState::Closing {
                        op: close_op,
                        deadline: MonoMs(now.0.saturating_add(AUDIO_OPEN_TIMEOUT_MS)),
                    };
                    fx.push(PhoneEffect::CloseAudio { op: close_op });
                }
                return;
            }
        };
        let mic_failed = want_mic && !has_mic;
        let playback_failed = want_playback && !has_playback;
        if mic_failed {
            self.audio_failures.mark_stream(Stream::Mic);
        }
        if playback_failed {
            self.audio_failures.mark_stream(Stream::Playback);
        }
        if mic_failed && playback_failed {
            self.error = Some(Failure::AudioUnavailable);
        } else if mic_failed {
            self.error = Some(Failure::AudioFault {
                stream: Stream::Mic,
            });
        } else if playback_failed {
            self.error = Some(Failure::AudioFault {
                stream: Stream::Playback,
            });
        } else if matches!(
            self.error,
            Some(Failure::AudioUnavailable | Failure::AudioFault { .. })
        ) {
            self.error = None;
        }
        if !has_mic && !has_playback {
            self.hardware = HardwareAudioState::Closed;
            return;
        }
        self.hardware = HardwareAudioState::Open {
            has_mic,
            has_playback,
            path,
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

    fn connect_failed(
        &mut self,
        now: MonoMs,
        op: OpId,
        failure: Failure,
        fx: &mut Vec<PhoneEffect>,
    ) {
        let failed_endpoint = match &self.lifecycle {
            ConnLifecycle::Connecting {
                op: connecting,
                endpoint,
                ..
            } if *connecting == op => Some(*endpoint),
            _ => None,
        };
        if let Some(failed_endpoint) = failed_endpoint {
            self.failed_candidates.insert(failed_endpoint);
            let terminal = matches!(
                failure,
                Failure::IdentityChanged
                    | Failure::Revoked
                    | Failure::ProtocolMismatch
                    | Failure::Cancelled
            );
            if terminal || self.registry.selected().is_none() {
                self.reconnect_attempt = 0;
                if terminal {
                    self.auto_reconnect = false;
                }
                if matches!(
                    failure,
                    Failure::IdentityChanged | Failure::Revoked | Failure::ProtocolMismatch
                ) {
                    self.intent = AudioIntent::Stopped;
                }
                let next = if matches!(failure, Failure::Revoked) {
                    ConnLifecycle::Revoked
                } else if self.registry.selected().is_none() {
                    ConnLifecycle::NoDesktop
                } else {
                    ConnLifecycle::Idle
                };
                self.set_lifecycle(next, fx);
            } else {
                self.schedule_reconnect(now, fx);
            }
            self.error = Some(failure);
        } else if matches!(&self.pairing, PairingClientState::Connecting { op: pairing_op, .. } if *pairing_op == op)
        {
            self.abort_pairing(fx, Some(failure));
        }
    }

    fn schedule_reconnect(&mut self, now: MonoMs, fx: &mut Vec<PhoneEffect>) {
        if self.registry.selected().is_none() {
            self.reconnect_attempt = 0;
            self.set_lifecycle(ConnLifecycle::NoDesktop, fx);
            return;
        }
        let attempt = self.reconnect_attempt;
        self.reconnect_attempt = attempt.saturating_add(1);
        let next = ConnLifecycle::Reconnecting {
            attempt,
            retry_at: MonoMs(
                now.0
                    .saturating_add(reconnect_delay(attempt, self.jitter_sample).0),
            ),
        };
        self.set_lifecycle(next, fx);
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
            self.set_lifecycle(ConnLifecycle::NoDesktop, fx);
            return;
        };
        if selected.certificate() != &verified_cert {
            fx.push(PhoneEffect::CloseConnection { conn });
            self.set_lifecycle(ConnLifecycle::Idle, fx);
            self.error = Some(Failure::IdentityChanged);
            self.intent = AudioIntent::Stopped;
            self.reconnect_attempt = 0;
            self.auto_reconnect = false;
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
        self.error = None;
        self.reconnect_attempt = 0;
        self.promote_connected(
            ActiveConn {
                conn,
                endpoint,
                fingerprint,
            },
            fx,
        );
        self.session_gen = self.session_gen.saturating_add(1);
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
        if self.pairing_conn() == Some(conn) && !matches!(self.pairing, PairingClientState::Idle) {
            self.pairing = PairingClientState::Idle;
            self.pairing_forgotten.clear();
            self.error = Some(Failure::PairingFailed {
                outcome: crate::wire::PairFinalOutcome::Cancelled,
            });
        }
        let was_active =
            matches!(&self.lifecycle, ConnLifecycle::Connected(active) if active.conn == conn);
        if was_active {
            let previous_ownership = self.ownership.clone();
            self.session_gen = self.session_gen.saturating_add(1);
            self.close_hardware(now, fx);
            self.mic.clear_on_disconnect();
            self.playback.clear_on_disconnect();
            self.reset_desktop_scoped();
            let idle = if self.registry.selected().is_some() {
                ConnLifecycle::Idle
            } else {
                ConnLifecycle::NoDesktop
            };
            match code {
                crate::types::CloseCode::Forgotten => {
                    self.auto_reconnect = false;
                    self.intent = AudioIntent::Stopped;
                    self.reconnect_attempt = 0;
                    self.set_lifecycle(ConnLifecycle::Revoked, fx);
                    self.error = Some(Failure::Revoked);
                }
                crate::types::CloseCode::Storage => {
                    self.auto_reconnect = false;
                    self.intent = AudioIntent::Stopped;
                    self.reconnect_attempt = 0;
                    self.set_lifecycle(idle, fx);
                    self.error = Some(Failure::DesktopStorageFailed);
                }
                crate::types::CloseCode::Moved => {
                    self.auto_reconnect = false;
                    self.intent = AudioIntent::Stopped;
                    self.reconnect_attempt = 0;
                    self.set_lifecycle(idle, fx);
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
                    self.auto_reconnect = false;
                    self.intent = AudioIntent::Stopped;
                    self.reconnect_attempt = 0;
                    self.set_lifecycle(idle, fx);
                    self.error = Some(Failure::DesktopUnavailable);
                }
                crate::types::CloseCode::Ended => {
                    if (self.auto_reconnect || self.intent.is_active())
                        && self.registry.selected().is_some()
                    {
                        self.schedule_reconnect(now, fx);
                    } else {
                        self.reconnect_attempt = 0;
                        self.set_lifecycle(idle, fx);
                    }
                }
            }
        }
    }
    fn set_lifecycle(&mut self, next: ConnLifecycle, fx: &mut Vec<PhoneEffect>) {
        self.transition_lifecycle(next, false, fx);
    }

    fn promote_connected(&mut self, active: ActiveConn, fx: &mut Vec<PhoneEffect>) {
        self.transition_lifecycle(ConnLifecycle::Connected(active), true, fx);
    }

    fn transition_lifecycle(
        &mut self,
        next: ConnLifecycle,
        connected_success: bool,
        fx: &mut Vec<PhoneEffect>,
    ) {
        let old = std::mem::replace(&mut self.lifecycle, next);
        if let ConnLifecycle::Connecting { op, .. } = old {
            let retained = match &self.lifecycle {
                ConnLifecycle::Connecting { op: next_op, .. } => *next_op == op,
                ConnLifecycle::Connected(_) => connected_success,
                _ => false,
            };
            if !retained {
                fx.push(PhoneEffect::CancelDial { op });
            }
        }
    }

    fn pairing_session_id(&self) -> Option<DeviceId> {
        match &self.pairing {
            PairingClientState::Idle => None,
            PairingClientState::Connecting { id, .. }
            | PairingClientState::AwaitingNonce { id, .. }
            | PairingClientState::AwaitingApproval { id, .. }
            | PairingClientState::Confirming { id, .. }
            | PairingClientState::AwaitingFinal { id, .. } => Some(*id),
        }
    }

    fn abort_pairing(&mut self, fx: &mut Vec<PhoneEffect>, failure: Option<Failure>) {
        let pairing = std::mem::replace(&mut self.pairing, PairingClientState::Idle);
        self.pairing_forgotten.clear();
        let (dial, conn) = match pairing {
            PairingClientState::Idle => (None, None),
            PairingClientState::Connecting { op, .. } => (Some(op), None),
            PairingClientState::AwaitingNonce { conn, .. }
            | PairingClientState::AwaitingApproval { conn, .. }
            | PairingClientState::Confirming { conn, .. }
            | PairingClientState::AwaitingFinal { conn, .. } => (None, Some(conn)),
        };
        if let Some(op) = dial {
            fx.push(PhoneEffect::CancelDial { op });
        }
        if let Some(conn) = conn
            && self.active_conn() != Some(conn)
        {
            fx.push(PhoneEffect::CloseConnection { conn });
        }
        if failure.is_some() {
            self.error = failure;
        }
    }

    fn fail_audio_open(&mut self, want_mic: bool, want_playback: bool, failure: Failure) {
        if want_mic {
            self.audio_failures.mark_stream(Stream::Mic);
        }
        if want_playback {
            self.audio_failures.mark_stream(Stream::Playback);
        }
        self.error = Some(failure);
        self.hardware = HardwareAudioState::Closed;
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
            phone_name,
            desktop_name,
            trust,
            phone_nonce,
            ..
        } = self.pairing.clone()
        else {
            return;
        };
        if let Some(expected) = trust.expected()
            && verified_cert.fingerprint() != expected
        {
            self.abort_pairing(fx, Some(Failure::IdentityChanged));
            fx.push(PhoneEffect::CloseConnection { conn });
            return;
        }
        let commitment = sas::commitment(&phone_nonce);
        let token = trust.token();
        let req = self.send_pairing(
            conn,
            ClientMessage::PairRequest {
                id,
                name: phone_name,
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
            desktop_name,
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
            desktop_name,
            endpoint,
            ..
        } = std::mem::replace(&mut self.pairing, PairingClientState::Idle)
        else {
            return;
        };
        let req = self.send_pairing(conn, ClientMessage::PairConfirm { id, accepted }, fx);
        self.pairing = PairingClientState::AwaitingFinal {
            conn,
            req,
            id,
            desktop_cert,
            desktop_name,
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
                    self.pairing_reply(now, conn, id, message, fx);
                }
                ServerRecord::Push { message } => self.on_pairing_push(now, conn, message, fx),
            }
            return;
        }
        if !matches!(&self.lifecycle, ConnLifecycle::Connected(active) if active.conn == conn) {
            return;
        }
        match record {
            ServerRecord::Push { message } => self.on_session_push(message),
            ServerRecord::Reply { id, message } => {
                let rpc = if self.in_flight.get(&id).is_some_and(|rpc| rpc.conn == conn) {
                    self.in_flight.remove(&id)
                } else {
                    None
                };
                match rpc {
                    Some(rpc) if rpc.session_gen == self.session_gen => {
                        self.reply_for_kind(now, id, rpc.kind, message, fx);
                    }
                    _ => self.fold_untracked_reply(&message),
                }
            }
        }
    }

    fn on_pairing_push(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        message: ServerPush,
        fx: &mut Vec<PhoneEffect>,
    ) {
        if let ServerPush::PairFinal { id, outcome } = message {
            if self.pairing_session_id() != Some(id) {
                return;
            }
            if outcome == PairFinalOutcome::Committed
                && let PairingClientState::AwaitingFinal {
                    desktop_cert,
                    desktop_name,
                    endpoint,
                    ..
                } = self.pairing.clone()
            {
                self.pairing_committed(now, conn, desktop_cert, desktop_name, endpoint, fx);
            } else {
                self.abort_pairing(fx, Some(Failure::PairingFailed { outcome }));
            }
        }
    }

    fn on_session_push(&mut self, message: ServerPush) {
        match message {
            ServerPush::DesktopRoutes(routes) => self.apply_desktop_routes(routes),
            ServerPush::Ownership(ownership) => self.adopt_ownership(ownership, false),
            ServerPush::Status { revision, running } => self.adopt_status(revision, running, false),
            ServerPush::Error { code } => {
                self.error = Some(Failure::ComputerRefused { code });
            }
            ServerPush::PairFinal { .. } => {}
        }
    }

    fn fold_untracked_reply(&mut self, message: &ServerReply) {
        match message {
            ServerReply::Status { revision, running } => {
                self.adopt_status(*revision, *running, true);
            }
            ServerReply::Capabilities {
                desktop: Some(routes),
            } => {
                self.apply_desktop_routes(routes.clone());
            }
            _ => {}
        }
    }

    fn apply_desktop_routes(&mut self, routes: DesktopRoutes) {
        if routes.mic_available == Some(false) {
            self.mic.state = StreamSignalState::BlockedRoute;
        } else if routes.mic_available == Some(true) {
            if self.mic.state == StreamSignalState::BlockedRoute {
                self.mic.state = StreamSignalState::Idle;
            }
            if matches!(
                self.error,
                Some(Failure::ComputerRefused {
                    code: Code::RouteConflict
                })
            ) {
                self.error = None;
            }
        }
        if routes.revision.0 > self.revision.0 {
            self.revision = routes.revision;
        }
        self.desktop_routes = Some(routes);
    }

    fn adopt_status(&mut self, revision: Revision, running: RunningStreams, strict: bool) {
        if revision.0 > self.revision.0 || (!strict && revision.0 == self.revision.0) {
            let rev_advanced = revision.0 > self.revision.0;
            self.revision = revision;
            match running.mic {
                Some(epoch) => {
                    self.mic.state = StreamSignalState::Running { epoch };
                    self.mic.busy_attempts = 0;
                }
                None if !self.mic.is_starting()
                    && self.mic.state != StreamSignalState::BlockedRoute =>
                {
                    match self.mic.state {
                        StreamSignalState::LatchedError => {}
                        StreamSignalState::Backoff { .. } if !rev_advanced => {}
                        _ => self.mic.state = StreamSignalState::Idle,
                    }
                }
                None => {}
            }
            match running.playback {
                Some(epoch) => {
                    self.playback.state = StreamSignalState::Running { epoch };
                    self.playback.busy_attempts = 0;
                }
                None if !self.playback.is_starting()
                    && self.playback.state != StreamSignalState::BlockedRoute =>
                {
                    match self.playback.state {
                        StreamSignalState::LatchedError => {}
                        StreamSignalState::Backoff { .. } if !rev_advanced => {}
                        _ => self.playback.state = StreamSignalState::Idle,
                    }
                }
                None => {}
            }
        }
    }

    fn adopt_ownership(&mut self, ownership: Ownership, strict: bool) {
        if ownership.generation.0 < self.min_ownership_gen.0 {
            return;
        }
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
                self.mic.reset_desktop_state();
                self.playback.reset_desktop_state();
                if self.stage == IntentStage::StartingStreams {
                    self.stage = IntentStage::Synced;
                }
            }
        }
    }

    fn reply_for_kind(
        &mut self,
        now: MonoMs,
        req: ReqId,
        kind: InFlightKind,
        message: ServerReply,
        fx: &mut Vec<PhoneEffect>,
    ) {
        match &message {
            ServerReply::Ownership(ownership) => self.adopt_ownership(ownership.clone(), false),
            ServerReply::Status { revision, running } => {
                self.adopt_status(*revision, *running, false);
            }
            ServerReply::Capabilities {
                desktop: Some(routes),
            } => self.apply_desktop_routes(routes.clone()),
            _ => {}
        }
        match kind {
            InFlightKind::GetState => match &message {
                ServerReply::Status { .. } => self.advance_apply(now, fx),
                ServerReply::Error {
                    code: Code::Unauthorized,
                } => {
                    self.auto_reconnect = false;
                    self.intent = AudioIntent::Stopped;
                    self.reconnect_attempt = 0;
                    self.set_lifecycle(ConnLifecycle::Revoked, fx);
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
                ServerReply::Error { code } => {
                    self.error = Some(Failure::ComputerRefused { code });
                    if matches!(self.mic.state, StreamSignalState::Starting { req: r, .. } if r == req)
                    {
                        self.mic.state = match code {
                            Code::RouteConflict => StreamSignalState::BlockedRoute,
                            Code::Busy => {
                                let attempt = self.mic.busy_attempts;
                                self.mic.busy_attempts = attempt.saturating_add(1);
                                StreamSignalState::Backoff {
                                    attempt,
                                    retry_at: MonoMs(
                                        now.0.saturating_add(start_retry_delay(attempt).0),
                                    ),
                                }
                            }
                            _ => StreamSignalState::LatchedError,
                        };
                    }
                }
                _ => {
                    if matches!(
                        self.mic.state,
                        StreamSignalState::Starting { req: r, .. } if r == req
                    ) {
                        self.mic.state = StreamSignalState::Idle;
                    }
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
            InFlightKind::StartPlayback => match message {
                ServerReply::Error { code } => {
                    self.error = Some(Failure::ComputerRefused { code });
                    if matches!(self.playback.state, StreamSignalState::Starting { req: r, .. } if r == req)
                    {
                        self.playback.state = match code {
                            Code::Busy => {
                                let attempt = self.playback.busy_attempts;
                                self.playback.busy_attempts = attempt.saturating_add(1);
                                StreamSignalState::Backoff {
                                    attempt,
                                    retry_at: MonoMs(
                                        now.0.saturating_add(start_retry_delay(attempt).0),
                                    ),
                                }
                            }
                            _ => StreamSignalState::LatchedError,
                        };
                    }
                }
                _ => {
                    if matches!(
                        self.playback.state,
                        StreamSignalState::Starting { req: r, .. } if r == req
                    ) {
                        self.playback.state = StreamSignalState::Idle;
                    }
                }
            },
            InFlightKind::ApplyRoute
            | InFlightKind::ApplyVoice
            | InFlightKind::StopMic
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
        desktop_name: DisplayName,
        endpoint: SocketAddr,
        fx: &mut Vec<PhoneEffect>,
    ) {
        let fingerprint = desktop_cert.fingerprint();
        if self.pairing_forgotten.contains(&fingerprint) {
            self.abort_pairing(
                fx,
                Some(Failure::PairingFailed {
                    outcome: crate::wire::PairFinalOutcome::Cancelled,
                }),
            );
            return;
        }
        let Some(desktop) = SavedDesktop::new(desktop_name, desktop_cert.clone(), endpoint) else {
            self.abort_pairing(fx, Some(Failure::DesktopUnavailable));
            return;
        };
        if self.registry.remember(desktop).is_err() {
            self.abort_pairing(fx, Some(Failure::DesktopUnavailable));
            return;
        }
        self.pairing = PairingClientState::Idle;
        self.pairing_forgotten.clear();
        if let ConnLifecycle::Connected(active) = &self.lifecycle
            && active.conn != conn
        {
            let old = active.conn;
            fx.push(PhoneEffect::CloseConnection { conn: old });
        }
        self.intent = AudioIntent::Stopped;
        self.auto_reconnect = true;
        self.close_hardware(now, fx);
        self.session_gen = self.session_gen.saturating_add(1);
        self.reconnect_attempt = 0;
        self.mic.clear_on_disconnect();
        self.playback.clear_on_disconnect();
        self.reset_desktop_scoped();
        self.persist_registry(fx);
        self.set_lifecycle(
            ConnLifecycle::Connected(ActiveConn {
                conn,
                endpoint,
                fingerprint,
            }),
            fx,
        );
        self.stage = IntentStage::Synced;
        self.error = None;
        self.begin_apply(now, conn, fx);
        self.send_session(
            now,
            conn,
            InFlightKind::Capabilities,
            ClientMessage::Capabilities {},
            fx,
        );
    }
    fn pairing_reply(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        req: ReqId,
        message: ServerReply,
        fx: &mut Vec<PhoneEffect>,
    ) {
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
                    desktop_name,
                    endpoint,
                    desktop_cert,
                    ..
                } = std::mem::replace(&mut self.pairing, PairingClientState::Idle)
                else {
                    return;
                };
                let code = sas::verification_code(
                    self.registry.certificate().as_bytes(),
                    desktop_cert.as_bytes(),
                    &phone_nonce,
                    &nonce,
                );
                let reveal_req =
                    self.send_pairing(conn, ClientMessage::PairReveal { nonce: phone_nonce }, fx);
                self.pairing = PairingClientState::AwaitingApproval {
                    conn,
                    req: reveal_req,
                    id,
                    code,
                    trusted_qr: trust.auto_confirms(),
                    desktop_cert,
                    desktop_name,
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
                        desktop_name,
                        endpoint,
                        ..
                    } if id == confirmed_id => {
                        if trusted_qr {
                            let confirm_req = self.send_pairing(
                                conn,
                                ClientMessage::PairConfirm { id, accepted: true },
                                fx,
                            );
                            self.pairing = PairingClientState::AwaitingFinal {
                                conn,
                                req: confirm_req,
                                id,
                                desktop_cert,
                                desktop_name,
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
                                desktop_name,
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
                let (PairingClientState::AwaitingNonce { id, .. }
                | PairingClientState::AwaitingApproval { id, .. }
                | PairingClientState::AwaitingFinal { id, .. }) = &self.pairing
                else {
                    return;
                };
                if *id != final_id {
                    return;
                }
                if outcome == PairFinalOutcome::Committed
                    && let PairingClientState::AwaitingFinal {
                        desktop_cert,
                        desktop_name,
                        endpoint,
                        ..
                    } = self.pairing.clone()
                {
                    self.pairing_committed(now, conn, desktop_cert, desktop_name, endpoint, fx);
                } else {
                    self.abort_pairing(fx, Some(Failure::PairingFailed { outcome }));
                }
            }
            ServerReply::Error { code } => {
                self.abort_pairing(fx, Some(Failure::ComputerRefused { code }));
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
                    path: AudioPathPrefs::default(),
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

    fn complete_handshake_owned(core: &mut PhoneCore, conn: ConnId, now: MonoMs) -> OpId {
        let handshake: Vec<ReqId> = core
            .in_flight
            .iter()
            .filter(|(_, rpc)| {
                matches!(
                    rpc.kind,
                    InFlightKind::GetState | InFlightKind::GetOwnership
                )
            })
            .map(|(req, _)| *req)
            .collect();
        let mut open_op = None;
        for req in handshake {
            let kind = core.in_flight[&req].kind;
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
                now,
                PhoneEvent::RpcReply {
                    conn,
                    record: ServerRecord::Reply { id: req, message },
                },
            );
            for effect in fx {
                if let PhoneEffect::OpenAudio { op, .. } = effect {
                    open_op = Some(op);
                }
            }
        }
        open_op.expect("hardware opens after ownership")
    }

    fn start_mic_running(core: &mut PhoneCore, conn: ConnId, open_op: OpId, now: MonoMs) -> ReqId {
        let fx = core.handle(
            now,
            PhoneEvent::AudioOpened {
                op: open_op,
                has_mic: true,
                has_playback: false,
            },
        );
        let start_req = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::SendWire { record, .. } => match record.message {
                    ClientMessage::Start {
                        stream: Stream::Mic,
                        ..
                    } => Some(record.id),
                    _ => None,
                },
                _ => None,
            })
            .expect("mic start sent");
        core.handle(
            now,
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: start_req,
                    message: ServerReply::Status {
                        revision: Revision(1),
                        running: RunningStreams {
                            mic: Some(Epoch::MIN),
                            playback: None,
                        },
                    },
                },
            },
        );
        start_req
    }

    #[test]
    fn late_reply_folds_without_a_tracking_entry() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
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
        assert_eq!(core.mic.running_epoch(), Some(Epoch::MIN));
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
        core.mic.epoch = u32::MAX;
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
            core.mic.epoch, 0,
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
        let _ = core.handle(MonoMs(3), PhoneEvent::DeadlineReached);
    }

    #[test]
    fn reconnect_delay_jitter_bounds_cap_and_high_attempt_saturation() {
        assert_eq!(reconnect_delay(0, 0), MonoMs(500));
        assert_eq!(reconnect_delay(0, 249), MonoMs(749));
        assert_eq!(reconnect_delay(0, 250), MonoMs(500));
        for attempt in 0..=10 {
            let base = (500u64 << attempt.min(5)).min(RECONNECT_CAP_MS);
            for sample in [0, 1, 249, 250, 251, u64::MAX] {
                let delay = reconnect_delay(attempt, sample).0;
                assert!(
                    delay >= base && delay < base + 250,
                    "attempt={attempt} sample={sample} delay={delay} base={base}"
                );
            }
        }
        assert_eq!(reconnect_delay(5, 0), MonoMs(RECONNECT_CAP_MS));
        assert_eq!(reconnect_delay(32, 0), MonoMs(RECONNECT_CAP_MS));
        assert_eq!(reconnect_delay(u32::MAX, 0), MonoMs(RECONNECT_CAP_MS));
        assert_eq!(
            reconnect_delay(u32::MAX, u64::MAX),
            MonoMs(RECONNECT_CAP_MS + (u64::MAX % 250))
        );
    }

    #[test]
    fn audio_open_timeout_close_and_late_opened_closes_again() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        let open_op = complete_handshake_owned(&mut core, conn, MonoMs(1));
        let fx = core.handle(
            MonoMs(1 + AUDIO_OPEN_TIMEOUT_MS),
            PhoneEvent::DeadlineReached,
        );
        let close_op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::CloseAudio { op } => Some(*op),
                _ => None,
            })
            .expect("opening timeout must emit CloseAudio");
        assert!(matches!(
            core.hardware,
            HardwareAudioState::Closing { op, .. } if op == close_op
        ));
        core.handle(
            MonoMs(1 + AUDIO_OPEN_TIMEOUT_MS),
            PhoneEvent::AudioClosed { op: close_op },
        );
        assert_eq!(core.hardware, HardwareAudioState::Closed);
        let fx = core.handle(
            MonoMs(1 + AUDIO_OPEN_TIMEOUT_MS),
            PhoneEvent::AudioOpened {
                op: open_op,
                has_mic: true,
                has_playback: false,
            },
        );
        let closes = fx
            .iter()
            .filter(|effect| matches!(effect, PhoneEffect::CloseAudio { .. }))
            .count();
        assert_eq!(
            closes, 1,
            "late AudioOpened must emit a second CloseAudio: {fx:?}"
        );
    }

    #[test]
    fn pairing_connection_cannot_mutate_session_state_or_in_flight() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        let open_op = complete_handshake_owned(&mut core, conn, MonoMs(1));
        start_mic_running(&mut core, conn, open_op, MonoMs(2));
        assert!(core.owned_by_self());
        assert_eq!(core.mic.running_epoch(), Some(Epoch::MIN));

        let fx = core.handle(
            MonoMs(3),
            PhoneEvent::UserPair {
                endpoint: addr("192.0.2.2:47165"),
                id: DeviceId([3; 16]),
                phone_name: DisplayName::new("Phone").unwrap(),
                desktop_name: DisplayName::new("Studio").unwrap(),
                trust: PairTrust::RequireUserConfirm { expected: None },
                phone_nonce: [7; 32],
            },
        );
        let dial_op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, .. } => Some(*op),
                _ => None,
            })
            .expect("pairing dials");
        let pairing_conn = ConnId(2);
        let fx = core.handle(
            MonoMs(4),
            PhoneEvent::Connected {
                conn: pairing_conn,
                op: dial_op,
                verified_cert: cert(9),
                endpoint: addr("192.0.2.2:47165"),
            },
        );
        let pair_req = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::SendWire { record, .. } => match record.message {
                    ClientMessage::PairRequest { .. } => Some(record.id),
                    _ => None,
                },
                _ => None,
            })
            .expect("pair request sent");
        assert!(
            !core.in_flight.contains_key(&pair_req),
            "pairing RPCs never enter in_flight"
        );

        let fx = core.handle(MonoMs(5), PhoneEvent::UserRefreshRoutes);
        let cap_req = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::SendWire { record, .. } => match record.message {
                    ClientMessage::Capabilities {} => Some(record.id),
                    _ => None,
                },
                _ => None,
            })
            .expect("session capability request sent");
        assert!(core.in_flight.contains_key(&cap_req));
        let ownership_before = core.ownership.clone();
        let running_before = core.running_streams();
        let session_gen_before = core.session_gen;

        let injected_running = RunningStreams {
            mic: Some(Epoch::new(7).unwrap()),
            playback: Some(Epoch::new(8).unwrap()),
        };
        let _ = core.handle(
            MonoMs(6),
            PhoneEvent::RpcReply {
                conn: pairing_conn,
                record: ServerRecord::Push {
                    message: ServerPush::Status {
                        revision: Revision(99),
                        running: injected_running,
                    },
                },
            },
        );
        let _ = core.handle(
            MonoMs(7),
            PhoneEvent::RpcReply {
                conn: pairing_conn,
                record: ServerRecord::Reply {
                    id: cap_req,
                    message: ServerReply::Status {
                        revision: Revision(100),
                        running: injected_running,
                    },
                },
            },
        );
        assert_eq!(core.ownership, ownership_before);
        assert_eq!(core.running_streams(), running_before);
        assert_eq!(core.session_gen, session_gen_before);
        assert!(
            core.in_flight.contains_key(&cap_req),
            "pairing reply cannot remove session in_flight entries"
        );
    }

    #[test]
    fn status_none_restarts_and_busy_enters_backoff_without_spin() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        let open_op = complete_handshake_owned(&mut core, conn, MonoMs(1));
        start_mic_running(&mut core, conn, open_op, MonoMs(2));
        assert_eq!(core.mic.running_epoch(), Some(Epoch::MIN));

        let fx = core.handle(
            MonoMs(10),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Push {
                    message: ServerPush::Status {
                        revision: Revision(2),
                        running: RunningStreams::default(),
                    },
                },
            },
        );
        let restarted_req = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::SendWire { record, .. } => match record.message {
                    ClientMessage::Start {
                        stream: Stream::Mic,
                        epoch,
                    } => Some((record.id, epoch)),
                    _ => None,
                },
                _ => None,
            })
            .map(|(req, epoch)| {
                assert_eq!(epoch, Epoch::new(2).unwrap());
                req
            })
            .expect("authoritative running None allows a restart");
        assert!(core.mic.is_starting());

        let fx = core.handle(
            MonoMs(11),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: restarted_req,
                    message: ServerReply::Error { code: Code::Busy },
                },
            },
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
            "Busy must not spin a synchronous Start loop: {fx:?}"
        );
        match core.mic.state {
            StreamSignalState::Backoff { attempt, retry_at } => {
                assert_eq!(attempt, 0);
                assert_eq!(retry_at, MonoMs(11 + 250));
            }
            other => panic!("expected Backoff, got {other:?}"),
        }
        assert_eq!(core.next_deadline(), Some(MonoMs(11 + 250)));

        let fx = core.handle(MonoMs(11 + 250), PhoneEvent::DeadlineReached);
        assert!(fx.iter().any(|effect| matches!(
            effect,
            PhoneEffect::SendWire {
                record: ClientRecord {
                    message: ClientMessage::Start {
                        stream: Stream::Mic,
                        epoch,
                    },
                    ..
                },
                ..
            } if *epoch == Epoch::new(3).unwrap()
        )));
    }

    #[test]
    fn user_stop_invalidates_stale_ownership_replies() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        let ownership_req = core
            .in_flight
            .iter()
            .find_map(|(req, rpc)| (rpc.kind == InFlightKind::GetOwnership).then_some(*req))
            .expect("GetOwnership sent");
        core.handle(
            MonoMs(1),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: ownership_req,
                    message: ServerReply::Ownership(Ownership {
                        generation: Generation(5),
                        state: OwnershipState::OwnedBySelf,
                    }),
                },
            },
        );
        assert!(core.owned_by_self());
        assert_eq!(core.stage, IntentStage::Handshaking);
        let gen_before = core.session_gen;
        let fx = core.handle(MonoMs(2), PhoneEvent::UserStop);
        assert_eq!(core.session_gen, gen_before + 1);
        assert_eq!(core.min_ownership_gen, Generation(6));
        assert!(core.ownership.is_none());
        assert!(fx.iter().any(|effect| matches!(
            effect,
            PhoneEffect::SendWire {
                record: ClientRecord {
                    message: ClientMessage::Release {},
                    ..
                },
                ..
            }
        )));
        core.handle(
            MonoMs(3),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Push {
                    message: ServerPush::Ownership(Ownership {
                        generation: Generation(5),
                        state: OwnershipState::OwnedBySelf,
                    }),
                },
            },
        );
        assert!(
            core.ownership.is_none(),
            "ownership below min_ownership_gen must be ignored"
        );

        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        let replies: Vec<(ReqId, InFlightKind)> = core
            .in_flight
            .iter()
            .map(|(req, rpc)| (*req, rpc.kind))
            .collect();
        let mut acquire_req = None;
        for (req, kind) in replies {
            let message = match kind {
                InFlightKind::GetOwnership => ServerReply::Ownership(Ownership {
                    generation: Generation(1),
                    state: OwnershipState::OwnedByOther {
                        owner: DisplayName::new("Other").unwrap(),
                    },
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
                    record: ServerRecord::Reply { id: req, message },
                },
            );
            for effect in fx {
                if let PhoneEffect::SendWire { record, .. } = effect
                    && matches!(record.message, ClientMessage::Acquire { .. })
                {
                    acquire_req = Some(record.id);
                }
            }
        }
        let acquire_req = acquire_req.expect("Acquire sent");
        assert_eq!(core.stage, IntentStage::Acquiring);
        let gen_before = core.session_gen;
        core.handle(MonoMs(2), PhoneEvent::UserStop);
        assert_eq!(core.session_gen, gen_before + 1);
        assert!(!core.in_flight.contains_key(&acquire_req));
        assert!(!core.owned_by_self());
        core.handle(
            MonoMs(3),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: acquire_req,
                    message: ServerReply::Ownership(Ownership {
                        generation: Generation(2),
                        state: OwnershipState::OwnedBySelf,
                    }),
                },
            },
        );
        assert!(
            !core.owned_by_self(),
            "stale Acquire reply must not adopt OwnedBySelf"
        );
    }

    #[test]
    fn max_incarnation_version_still_advances() {
        let registry = PhoneRegistry::new(cert(200), vec![9]).unwrap();
        let mut core = PhoneCore::new(u32::MAX, registry, 0);
        let before = core.snapshot().version;
        assert_eq!(before, u64::from(u32::MAX) << 32);
        core.handle(MonoMs(1), PhoneEvent::DeadlineReached);
        let after = core.snapshot().version;
        assert!(
            after > before,
            "incarnation u32::MAX must still strictly advance versions: {before} -> {after}"
        );
    }

    fn start_request(fx: &[PhoneEffect], stream: Stream) -> Option<(ReqId, Epoch)> {
        fx.iter().find_map(|effect| match effect {
            PhoneEffect::SendWire { record, .. } => match record.message {
                ClientMessage::Start { stream: s, epoch } if s == stream => {
                    Some((record.id, epoch))
                }
                _ => None,
            },
            _ => None,
        })
    }

    fn reply_busy(core: &mut PhoneCore, conn: ConnId, req: ReqId, now: MonoMs) {
        core.handle(
            now,
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: req,
                    message: ServerReply::Error { code: Code::Busy },
                },
            },
        );
    }

    #[test]
    fn busy_backoff_escalates_250_500_1000_2000_and_resets_on_running() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        let open_op = complete_handshake_owned(&mut core, conn, MonoMs(1));
        let fx = core.handle(
            MonoMs(2),
            PhoneEvent::AudioOpened {
                op: open_op,
                has_mic: true,
                has_playback: false,
            },
        );
        let (mut req, _) = start_request(&fx, Stream::Mic).expect("initial start");
        let mut now = 2u64;
        let mut expected = [(0u32, 250u64), (1, 500), (2, 1000), (3, 2000)];
        for (attempt, delay) in expected.iter_mut() {
            reply_busy(&mut core, conn, req, MonoMs(now));
            match core.mic.state {
                StreamSignalState::Backoff {
                    attempt: actual,
                    retry_at,
                } => {
                    assert_eq!(actual, *attempt);
                    assert_eq!(retry_at, MonoMs(now + *delay));
                }
                other => panic!("expected Backoff({attempt}), got {other:?}"),
            }
            now += *delay;
            let fx = core.handle(MonoMs(now), PhoneEvent::DeadlineReached);
            req = start_request(&fx, Stream::Mic)
                .map(|(req, _)| req)
                .expect("backoff expiry sends a fresh Start");
        }
        let _fx = core.handle(
            MonoMs(now),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: req,
                    message: ServerReply::Status {
                        revision: Revision(2),
                        running: RunningStreams {
                            mic: Some(Epoch::new(6).unwrap()),
                            playback: None,
                        },
                    },
                },
            },
        );
        assert_eq!(core.mic.busy_attempts, 0);
        assert!(matches!(core.mic.state, StreamSignalState::Running { .. }));
        let fx = core.handle(
            MonoMs(now),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Push {
                    message: ServerPush::Status {
                        revision: Revision(3),
                        running: RunningStreams::default(),
                    },
                },
            },
        );
        let (req, _) = start_request(&fx, Stream::Mic).expect("restart after running None");
        reply_busy(&mut core, conn, req, MonoMs(now));
        match core.mic.state {
            StreamSignalState::Backoff { attempt, retry_at } => {
                assert_eq!(attempt, 0);
                assert_eq!(retry_at, MonoMs(now + 250));
            }
            other => panic!("expected reset Backoff(0), got {other:?}"),
        }
    }

    #[test]
    fn latched_error_survives_revision_bump_until_user_start() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        let open_op = complete_handshake_owned(&mut core, conn, MonoMs(1));
        let fx = core.handle(
            MonoMs(2),
            PhoneEvent::AudioOpened {
                op: open_op,
                has_mic: true,
                has_playback: false,
            },
        );
        let (req, _) = start_request(&fx, Stream::Mic).expect("initial start");
        core.handle(
            MonoMs(3),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: req,
                    message: ServerReply::Error {
                        code: Code::Unsupported,
                    },
                },
            },
        );
        assert_eq!(core.mic.state, StreamSignalState::LatchedError);
        core.handle(
            MonoMs(4),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Push {
                    message: ServerPush::Status {
                        revision: Revision(2),
                        running: RunningStreams::default(),
                    },
                },
            },
        );
        assert_eq!(core.mic.state, StreamSignalState::LatchedError);
        core.handle(
            MonoMs(5),
            PhoneEvent::UserStart {
                takeover: None,
                mic: true,
                muted: false,
                playback: false,
                config: AudioRouteConfig::default(),
            },
        );
        assert_ne!(core.mic.state, StreamSignalState::LatchedError);
    }

    #[test]
    fn ownership_loss_resets_stage_so_takeover_succeeds() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        let open_op = complete_handshake_owned(&mut core, conn, MonoMs(1));
        core.handle(
            MonoMs(2),
            PhoneEvent::AudioOpened {
                op: open_op,
                has_mic: true,
                has_playback: false,
            },
        );
        assert_eq!(core.stage, IntentStage::StartingStreams);
        core.handle(
            MonoMs(3),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Push {
                    message: ServerPush::Ownership(Ownership {
                        generation: Generation(2),
                        state: OwnershipState::OwnedByOther {
                            owner: DisplayName::new("Other").unwrap(),
                        },
                    }),
                },
            },
        );
        assert_eq!(
            core.stage,
            IntentStage::Synced,
            "ownership loss must reset StartingStreams"
        );
        core.handle(
            MonoMs(4),
            PhoneEvent::UserStart {
                takeover: Some(Generation(2)),
                mic: true,
                muted: false,
                playback: false,
                config: AudioRouteConfig::default(),
            },
        );
        let handshake: Vec<(ReqId, InFlightKind)> = core
            .in_flight
            .iter()
            .map(|(req, rpc)| (*req, rpc.kind))
            .collect();
        assert!(
            handshake.iter().any(|(_, kind)| matches!(
                kind,
                InFlightKind::GetState | InFlightKind::GetOwnership
            )),
            "takeover start must re-run handshake, got {handshake:?}"
        );
        let mut saw_takeover_acquire = false;
        for (req, kind) in handshake {
            let message = match kind {
                InFlightKind::GetOwnership => ServerReply::Ownership(Ownership {
                    generation: Generation(3),
                    state: OwnershipState::OwnedByOther {
                        owner: DisplayName::new("Other").unwrap(),
                    },
                }),
                _ => ServerReply::Status {
                    revision: Revision(1),
                    running: RunningStreams::default(),
                },
            };
            let fx = core.handle(
                MonoMs(5),
                PhoneEvent::RpcReply {
                    conn,
                    record: ServerRecord::Reply { id: req, message },
                },
            );
            for effect in fx {
                if let PhoneEffect::SendWire { record, .. } = effect
                    && matches!(
                        record.message,
                        ClientMessage::Acquire {
                            expected_generation: Some(Generation(2))
                        }
                    )
                {
                    saw_takeover_acquire = true;
                }
            }
        }
        assert!(saw_takeover_acquire, "takeover Acquire must be sent");
    }

    #[test]
    fn user_stop_during_in_flight_acquire_emits_release() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        let replies: Vec<(ReqId, InFlightKind)> = core
            .in_flight
            .iter()
            .map(|(req, rpc)| (*req, rpc.kind))
            .collect();
        for (req, kind) in replies {
            let message = match kind {
                InFlightKind::GetOwnership => ServerReply::Ownership(Ownership {
                    generation: Generation(1),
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
        assert_eq!(core.stage, IntentStage::Acquiring);
        assert!(core.has_inflight(InFlightKind::Acquire));
        let fx = core.handle(MonoMs(2), PhoneEvent::UserStop);
        let releases = fx
            .iter()
            .filter(|effect| {
                matches!(
                    effect,
                    PhoneEffect::SendWire {
                        record: ClientRecord {
                            message: ClientMessage::Release {},
                            ..
                        },
                        ..
                    }
                )
            })
            .count();
        assert_eq!(
            releases, 1,
            "UserStop during Acquire must emit Release: {fx:?}"
        );
        assert!(core.has_inflight(InFlightKind::Release));
        assert_eq!(
            core.in_flight
                .values()
                .filter(|rpc| rpc.kind == InFlightKind::Release)
                .count(),
            1
        );
        for rpc in core.in_flight.values() {
            assert_eq!(rpc.session_gen, core.session_gen);
        }
        let fx = core.handle(MonoMs(3), PhoneEvent::UserStop);
        assert!(
            !fx.iter().any(|effect| matches!(
                effect,
                PhoneEffect::SendWire {
                    record: ClientRecord {
                        message: ClientMessage::Release {},
                        ..
                    },
                    ..
                }
            )),
            "repeated UserStop must not duplicate Release: {fx:?}"
        );
    }

    #[test]
    fn muted_partial_open_exposes_audio_fault_in_direction_view_and_dual_fail_closes_hw() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        let open_op = complete_handshake_owned(&mut core, conn, MonoMs(1));
        core.handle(MonoMs(2), PhoneEvent::UserSetMuted { muted: true });
        core.handle(
            MonoMs(3),
            PhoneEvent::AudioOpened {
                op: open_op,
                has_mic: false,
                has_playback: false,
            },
        );
        assert_eq!(core.hardware, HardwareAudioState::Closed);
        assert_eq!(
            core.snapshot().mic,
            DirectionView::Error(Failure::AudioFault {
                stream: Stream::Mic
            })
        );

        let mut core = core_with_saved();
        core.handle(
            MonoMs(0),
            PhoneEvent::UserStart {
                takeover: None,
                mic: true,
                muted: false,
                playback: true,
                config: AudioRouteConfig::default(),
            },
        );
        let conn = ConnId(1);
        core.handle(
            MonoMs(0),
            PhoneEvent::Connected {
                conn,
                op: OpId(1),
                verified_cert: cert(7),
                endpoint: addr("192.0.2.1:47165"),
            },
        );
        let open_op = complete_handshake_owned(&mut core, conn, MonoMs(1));
        core.handle(
            MonoMs(2),
            PhoneEvent::AudioOpened {
                op: open_op,
                has_mic: false,
                has_playback: false,
            },
        );
        assert_eq!(core.hardware, HardwareAudioState::Closed);
        assert_eq!(core.error, Some(Failure::AudioUnavailable));
        let snapshot = core.snapshot();
        assert_eq!(
            snapshot.mic,
            DirectionView::Error(Failure::AudioUnavailable)
        );
        assert_eq!(
            snapshot.playback,
            DirectionView::Error(Failure::AudioUnavailable)
        );
    }

    #[test]
    fn reconnect_rotates_candidates_and_backs_off_on_flapping_ended() {
        let mut core = core_with_saved();
        let fp = core.registry.selected().unwrap();
        let candidate_a = addr("192.0.2.10:47165");
        let candidate_b = addr("192.0.2.11:47165");
        let verified = addr("192.0.2.1:47165");
        core.handle(
            MonoMs(0),
            PhoneEvent::DiscoveryAdvert {
                fingerprint: fp,
                endpoint: candidate_a,
            },
        );
        core.handle(
            MonoMs(0),
            PhoneEvent::DiscoveryAdvert {
                fingerprint: fp,
                endpoint: candidate_b,
            },
        );
        let start = PhoneEvent::UserStart {
            takeover: None,
            mic: true,
            muted: false,
            playback: false,
            config: AudioRouteConfig::default(),
        };
        let fx = core.handle(MonoMs(0), start.clone());
        let first = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, endpoint, .. } => Some((*op, *endpoint)),
                _ => None,
            })
            .expect("dial");
        assert_eq!(first.1, candidate_b, "newest discovery candidate first");
        let _fx = core.handle(
            MonoMs(1),
            PhoneEvent::ConnectionFailed {
                op: first.0,
                failure: Failure::ConnectTimeout,
            },
        );
        assert!(matches!(core.lifecycle, ConnLifecycle::Reconnecting { .. }));
        let retry_at = match &core.lifecycle {
            ConnLifecycle::Reconnecting { retry_at, .. } => *retry_at,
            _ => unreachable!(),
        };
        let fx = core.handle(retry_at, PhoneEvent::DeadlineReached);
        let second = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, endpoint, .. } => Some((*op, *endpoint)),
                _ => None,
            })
            .expect("second dial");
        assert_eq!(second.1, candidate_a, "rotates to next candidate");
        let fx = core.handle(
            MonoMs(retry_at.0 + 1),
            PhoneEvent::ConnectionFailed {
                op: second.0,
                failure: Failure::ConnectTimeout,
            },
        );
        let _ = fx;
        let retry_at = match &core.lifecycle {
            ConnLifecycle::Reconnecting { retry_at, .. } => *retry_at,
            _ => unreachable!(),
        };
        let fx = core.handle(retry_at, PhoneEvent::DeadlineReached);
        let third = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, endpoint, .. } => Some((*op, *endpoint)),
                _ => None,
            })
            .expect("third dial");
        assert_eq!(third.1, verified, "rotates to verified endpoint");
        core.handle(
            MonoMs(retry_at.0 + 1),
            PhoneEvent::ConnectionFailed {
                op: third.0,
                failure: Failure::ConnectTimeout,
            },
        );
        let retry_at = match &core.lifecycle {
            ConnLifecycle::Reconnecting { retry_at, .. } => *retry_at,
            _ => unreachable!(),
        };
        let fx = core.handle(retry_at, PhoneEvent::DeadlineReached);
        let fourth = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, endpoint, .. } => Some((*op, *endpoint)),
                _ => None,
            })
            .expect("fourth dial");
        assert_eq!(
            fourth.1, candidate_b,
            "cycle restarts from newest candidate"
        );

        let conn = ConnId(1);
        core.handle(
            retry_at,
            PhoneEvent::Connected {
                conn,
                op: fourth.0,
                verified_cert: cert(7),
                endpoint: fourth.1,
            },
        );
        let _ = complete_handshake_owned(&mut core, conn, MonoMs(retry_at.0 + 1));
        let ended_at = MonoMs(retry_at.0 + 10);
        let fx = core.handle(
            ended_at,
            PhoneEvent::Disconnected {
                conn,
                code: crate::types::CloseCode::Ended,
            },
        );
        let _ = fx;
        match core.lifecycle {
            ConnLifecycle::Reconnecting { attempt, retry_at } => {
                assert_eq!(attempt, 0);
                assert_eq!(retry_at, MonoMs(ended_at.0 + reconnect_delay(0, 0).0));
            }
            other => panic!("expected Reconnecting attempt 0, got {other:?}"),
        }
        let retry_at = match &core.lifecycle {
            ConnLifecycle::Reconnecting { retry_at, .. } => *retry_at,
            _ => unreachable!(),
        };
        let fx = core.handle(retry_at, PhoneEvent::DeadlineReached);
        let dial = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, endpoint, .. } => Some((*op, *endpoint)),
                _ => None,
            })
            .expect("reconnect dial");
        let conn2 = ConnId(2);
        core.handle(
            retry_at,
            PhoneEvent::Connected {
                conn: conn2,
                op: dial.0,
                verified_cert: cert(7),
                endpoint: dial.1,
            },
        );
        let flap_at = MonoMs(retry_at.0 + 1);
        core.handle(
            flap_at,
            PhoneEvent::Disconnected {
                conn: conn2,
                code: crate::types::CloseCode::Ended,
            },
        );
        match core.lifecycle {
            ConnLifecycle::Reconnecting { attempt, retry_at } => {
                assert_eq!(attempt, 0);
                assert_eq!(retry_at, MonoMs(flap_at.0 + reconnect_delay(0, 0).0));
            }
            other => panic!("expected Reconnecting attempt 0, got {other:?}"),
        }
    }

    #[test]
    fn status_none_reply_to_start_unwedges_starting_state() {
        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        let open_op = complete_handshake_owned(&mut core, conn, MonoMs(1));
        let fx = core.handle(
            MonoMs(2),
            PhoneEvent::AudioOpened {
                op: open_op,
                has_mic: true,
                has_playback: false,
            },
        );
        let (old_req, _) = start_request(&fx, Stream::Mic).expect("initial start");
        let fx = core.handle(
            MonoMs(3),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: old_req,
                    message: ServerReply::Status {
                        revision: Revision(2),
                        running: RunningStreams::default(),
                    },
                },
            },
        );
        let (new_req, new_epoch) =
            start_request(&fx, Stream::Mic).expect("unwedged Starting must send a fresh Start");
        assert_ne!(new_req, old_req);
        assert_eq!(new_epoch, Epoch::new(2).unwrap());
        assert!(
            matches!(
                core.mic.state,
                StreamSignalState::Starting { req, .. } if req == new_req
            ),
            "track must be Starting on the fresh request, got {:?}",
            core.mic.state
        );
    }

    #[test]
    fn cold_launch_transient_connect_failure_schedules_auto_reconnect() {
        let mut core = core_with_saved();
        let fx = core.handle(MonoMs(0), PhoneEvent::UserConnect);
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, .. } => Some(*op),
                _ => None,
            })
            .expect("cold launch dials the saved computer");
        core.handle(
            MonoMs(0),
            PhoneEvent::ConnectionFailed {
                op,
                failure: Failure::DesktopUnavailable,
            },
        );
        let retry_at = match core.lifecycle {
            ConnLifecycle::Reconnecting { retry_at, .. } => retry_at,
            ref other => panic!("expected Reconnecting after transient failure, got {other:?}"),
        };
        assert!(core.next_deadline().is_some());
        let fx = core.handle(retry_at, PhoneEvent::DeadlineReached);
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::OpenConnection { .. })),
            "backoff expiry must retry automatically: {fx:?}"
        );
    }

    #[test]
    fn mdns_discovery_of_paired_peer_while_offline_triggers_immediate_reconnect() {
        let mut core = core_with_saved();
        let fingerprint = core.registry.selected().expect("saved selected desktop");
        let fx = core.handle(MonoMs(0), PhoneEvent::UserConnect);
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, .. } => Some(*op),
                _ => None,
            })
            .expect("cold launch dials");
        core.handle(
            MonoMs(0),
            PhoneEvent::ConnectionFailed {
                op,
                failure: Failure::ConnectTimeout,
            },
        );
        assert!(matches!(core.lifecycle, ConnLifecycle::Reconnecting { .. }));
        let discovered = addr("192.0.2.44:47165");
        let fx = core.handle(
            MonoMs(1),
            PhoneEvent::DiscoveryAdvert {
                fingerprint,
                endpoint: discovered,
            },
        );
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::OpenConnection { .. })),
            "discovery advert within cooldown must not bypass backoff: {fx:?}"
        );
        core.lifecycle = ConnLifecycle::Reconnecting {
            attempt: 0,
            retry_at: MonoMs(10_000),
        };
        core.last_dial_started = Some(MonoMs(0));
        let fx = core.handle(
            MonoMs(DISCOVERY_REDIAL_COOLDOWN_MS),
            PhoneEvent::DiscoveryAdvert {
                fingerprint,
                endpoint: discovered,
            },
        );
        let dial = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { endpoint, .. } => Some(*endpoint),
                _ => None,
            })
            .expect("discovery while waiting to reconnect dials immediately");
        assert_eq!(dial, discovered);
    }

    #[test]
    fn auth_or_identity_failure_does_not_auto_reconnect() {
        let mut core = core_with_saved();
        let fx = core.handle(MonoMs(0), PhoneEvent::UserConnect);
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, .. } => Some(*op),
                _ => None,
            })
            .expect("cold launch dials");
        core.handle(
            MonoMs(0),
            PhoneEvent::ConnectionFailed {
                op,
                failure: Failure::IdentityChanged,
            },
        );
        assert!(matches!(core.lifecycle, ConnLifecycle::Idle));
        assert_eq!(core.error, Some(Failure::IdentityChanged));
        assert_eq!(core.next_deadline(), None);
        let fx = core.handle(MonoMs(60_000), PhoneEvent::DeadlineReached);
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::OpenConnection { .. })),
            "identity failure must not retry: {fx:?}"
        );

        let mut core = core_with_saved();
        let conn = connect(&mut core, MonoMs(0));
        core.handle(
            MonoMs(1),
            PhoneEvent::Disconnected {
                conn,
                code: crate::types::CloseCode::Forgotten,
            },
        );
        assert!(matches!(core.lifecycle, ConnLifecycle::Revoked));
        assert_eq!(core.next_deadline(), None);
        let fx = core.handle(MonoMs(60_000), PhoneEvent::DeadlineReached);
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::OpenConnection { .. })),
            "unpaired desktop must not retry: {fx:?}"
        );
    }

    #[test]
    fn idle_connected_session_closed_with_ended_schedules_auto_reconnect() {
        let mut core = core_with_saved();
        let fingerprint = core.registry.selected().expect("saved selected desktop");
        let fx = core.handle(MonoMs(0), PhoneEvent::UserConnect);
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, .. } => Some(*op),
                _ => None,
            })
            .expect("cold launch dials");
        let conn = ConnId(1);
        core.handle(
            MonoMs(0),
            PhoneEvent::Connected {
                conn,
                op,
                verified_cert: cert(7),
                endpoint: addr("192.0.2.1:47165"),
            },
        );
        assert_eq!(core.intent, AudioIntent::Stopped);
        let ended_at = MonoMs(5_000);
        let fx = core.handle(
            ended_at,
            PhoneEvent::Disconnected {
                conn,
                code: crate::types::CloseCode::Ended,
            },
        );
        let _ = fx;
        assert!(
            matches!(core.lifecycle, ConnLifecycle::Reconnecting { .. }),
            "UserConnect must keep auto reconnect enabled after Ended"
        );
        let discovered = addr("192.0.2.44:47165");
        let fx = core.handle(
            MonoMs(ended_at.0 + 1),
            PhoneEvent::DiscoveryAdvert {
                fingerprint,
                endpoint: discovered,
            },
        );
        let dial = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { endpoint, .. } => Some(*endpoint),
                _ => None,
            })
            .expect("discovery after cooldown dials immediately");
        assert_eq!(dial, discovered);
    }

    #[test]
    fn discovery_advert_burst_in_reconnecting_respects_cooldown_and_same_tick_sweep() {
        let mut core = core_with_saved();
        let fingerprint = core.registry.selected().expect("saved selected desktop");
        let fx = core.handle(MonoMs(0), PhoneEvent::UserConnect);
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, .. } => Some(*op),
                _ => None,
            })
            .expect("cold launch dials");
        core.handle(
            MonoMs(0),
            PhoneEvent::ConnectionFailed {
                op,
                failure: Failure::ConnectTimeout,
            },
        );
        assert!(matches!(core.lifecycle, ConnLifecycle::Reconnecting { .. }));
        core.lifecycle = ConnLifecycle::Reconnecting {
            attempt: 0,
            retry_at: MonoMs(10_000),
        };
        for now in [1, 500, 1_000, 1_999] {
            let fx = core.handle(
                MonoMs(now),
                PhoneEvent::DiscoveryAdvert {
                    fingerprint,
                    endpoint: addr("192.0.2.44:47165"),
                },
            );
            assert!(
                !fx.iter()
                    .any(|effect| matches!(effect, PhoneEffect::OpenConnection { .. })),
                "discovery burst at {now}ms must respect cooldown: {fx:?}"
            );
            assert!(matches!(core.lifecycle, ConnLifecycle::Reconnecting { .. }));
        }
        core.lifecycle = ConnLifecycle::Reconnecting {
            attempt: 0,
            retry_at: MonoMs(2_000),
        };
        let fx = core.handle(MonoMs(2_000), PhoneEvent::DeadlineReached);
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, .. } => Some(*op),
                _ => None,
            })
            .expect("backoff expiry dials");
        core.handle(
            MonoMs(2_000),
            PhoneEvent::ConnectionFailed {
                op,
                failure: Failure::ConnectTimeout,
            },
        );
        assert!(matches!(core.lifecycle, ConnLifecycle::Reconnecting { .. }));
        let fx = core.handle(
            MonoMs(2_000),
            PhoneEvent::DiscoveryAdvert {
                fingerprint,
                endpoint: addr("192.0.2.44:47165"),
            },
        );
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::OpenConnection { .. })),
            "same-tick advert after a dial must not dial again: {fx:?}"
        );
        core.lifecycle = ConnLifecycle::Reconnecting {
            attempt: 0,
            retry_at: MonoMs(100_000),
        };
        core.last_dial_started = Some(MonoMs(0));
        let fx = core.handle(
            MonoMs(DISCOVERY_REDIAL_COOLDOWN_MS),
            PhoneEvent::DiscoveryAdvert {
                fingerprint,
                endpoint: addr("192.0.2.44:47165"),
            },
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::OpenConnection { .. })),
            "advert at the cooldown boundary must dial immediately: {fx:?}"
        );
    }

    #[test]
    fn user_disconnect_and_select_reset_backoff_and_clear_auto_reconnect() {
        let mut core = core_with_saved();
        let fingerprint = core.registry.selected().expect("saved selected desktop");
        let fx = core.handle(MonoMs(0), PhoneEvent::UserConnect);
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, .. } => Some(*op),
                _ => None,
            })
            .expect("cold launch dials");
        core.handle(
            MonoMs(0),
            PhoneEvent::ConnectionFailed {
                op,
                failure: Failure::DesktopUnavailable,
            },
        );
        assert!(core.auto_reconnect);
        assert!(core.reconnect_attempt > 0);
        let fx = core.handle(MonoMs(1), PhoneEvent::UserDisconnect);
        let _ = fx;
        assert!(
            !core.auto_reconnect,
            "UserDisconnect disables auto reconnect"
        );
        assert_eq!(core.reconnect_attempt, 0);
        assert_eq!(core.error, None, "transient connection error is cleared");
        assert!(matches!(core.lifecycle, ConnLifecycle::Idle));
        let fx = core.handle(
            MonoMs(DISCOVERY_REDIAL_COOLDOWN_MS * 4),
            PhoneEvent::DiscoveryAdvert {
                fingerprint,
                endpoint: addr("192.0.2.44:47165"),
            },
        );
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::OpenConnection { .. })),
            "discovery must not dial after UserDisconnect: {fx:?}"
        );
        assert!(matches!(core.lifecycle, ConnLifecycle::Idle));

        let mut core = core_with_saved();
        let fingerprint = core.registry.selected().expect("saved selected desktop");
        let fx = core.handle(MonoMs(0), PhoneEvent::UserConnect);
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, .. } => Some(*op),
                _ => None,
            })
            .expect("cold launch dials");
        core.handle(
            MonoMs(0),
            PhoneEvent::ConnectionFailed {
                op,
                failure: Failure::DesktopUnavailable,
            },
        );
        let fx = core.handle(MonoMs(1), PhoneEvent::UserSelectDesktop { fingerprint });
        assert_eq!(core.reconnect_attempt, 0);
        assert_eq!(core.error, None);
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::OpenConnection { .. })),
            "selecting with auto reconnect dials immediately: {fx:?}"
        );
    }

    #[test]
    fn freshly_paired_idle_session_closed_with_ended_schedules_auto_reconnect() {
        let mut core = PhoneCore::new(1, PhoneRegistry::new(cert(200), vec![9]).unwrap(), 0);
        let desktop = cert(7);
        let endpoint = addr("192.0.2.1:47165");
        let id = DeviceId([7; 16]);
        let wire_req = |effects: &[PhoneEffect]| {
            effects
                .iter()
                .find_map(|effect| match effect {
                    PhoneEffect::SendWire { record, .. } => Some(record.id),
                    _ => None,
                })
                .expect("pairing wire request")
        };
        let fx = core.handle(
            MonoMs(0),
            PhoneEvent::UserPair {
                endpoint,
                id,
                phone_name: DisplayName::new("Phone").expect("phone name"),
                desktop_name: DisplayName::new("Studio").expect("desktop name"),
                trust: PairTrust::UserTrustedMode {
                    expected: desktop.fingerprint(),
                },
                phone_nonce: [5; 32],
            },
        );
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, .. } => Some(*op),
                _ => None,
            })
            .expect("pairing dials");
        let conn = ConnId(1);
        let fx = core.handle(
            MonoMs(0),
            PhoneEvent::Connected {
                conn,
                op,
                verified_cert: desktop.clone(),
                endpoint,
            },
        );
        let req = wire_req(&fx);
        let fx = core.handle(
            MonoMs(0),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: req,
                    message: ServerReply::PairNonce { nonce: [8; 32] },
                },
            },
        );
        let req = wire_req(&fx);
        let fx = core.handle(
            MonoMs(0),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: req,
                    message: ServerReply::PairAwaitingConfirm { id },
                },
            },
        );
        let req = wire_req(&fx);
        let fx = core.handle(
            MonoMs(0),
            PhoneEvent::RpcReply {
                conn,
                record: ServerRecord::Reply {
                    id: req,
                    message: ServerReply::PairFinal {
                        id,
                        outcome: PairFinalOutcome::Committed,
                    },
                },
            },
        );
        let _ = fx;
        assert!(matches!(core.lifecycle, ConnLifecycle::Connected(_)));
        assert_eq!(core.intent, AudioIntent::Stopped);
        assert!(core.auto_reconnect);
        let ended_at = MonoMs(5_000);
        let fx = core.handle(
            ended_at,
            PhoneEvent::Disconnected {
                conn,
                code: crate::types::CloseCode::Ended,
            },
        );
        let _ = fx;
        assert!(
            matches!(core.lifecycle, ConnLifecycle::Reconnecting { .. }),
            "freshly paired idle session must auto reconnect on Ended"
        );
        core.lifecycle = ConnLifecycle::Reconnecting {
            attempt: 0,
            retry_at: MonoMs(100_000),
        };
        core.last_dial_started = Some(ended_at);
        let fingerprint = desktop.fingerprint();
        let discovered = addr("192.0.2.44:47165");
        let fx = core.handle(
            MonoMs(ended_at.0 + 1),
            PhoneEvent::DiscoveryAdvert {
                fingerprint,
                endpoint: discovered,
            },
        );
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::OpenConnection { .. })),
            "discovery advert within cooldown must not dial: {fx:?}"
        );
        let fx = core.handle(
            MonoMs(ended_at.0 + DISCOVERY_REDIAL_COOLDOWN_MS),
            PhoneEvent::DiscoveryAdvert {
                fingerprint,
                endpoint: discovered,
            },
        );
        let dial = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { endpoint, .. } => Some(*endpoint),
                _ => None,
            })
            .expect("discovery advert after cooldown dials");
        assert_eq!(dial, discovered);
    }
}
