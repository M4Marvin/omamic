use crate::sas;
use crate::session::StreamSession;
use crate::trust::TrustStore;
use crate::types::{
    CertDer, CloseCode, Code, ConnId, DesktopRoutes, DeviceId, DisplayName, EndpointText, Epoch,
    Fingerprint, Generation, MonoMs, OpId, PairToken, PersistedSettings, PlatformText, ReqId,
    Revision, Stream, UnixSecs, VoiceRuntime, VoiceSettings,
};
use crate::wire::{
    ClientMessage, ClientRecord, Ownership, OwnershipState, PairFinalOutcome, RunningStreams,
    ServerPush, ServerRecord, ServerReply,
};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PeerSourceId(pub u64);

pub const MAX_CONNECTIONS: usize = 16;
pub const PAIRING_GLOBAL_LIMIT: usize = 5;
pub const PAIRING_GLOBAL_WINDOW_MS: u64 = 30_000;
pub const PAIRING_SOURCE_LIMIT: usize = 3;
pub const PAIRING_SOURCE_WINDOW_MS: u64 = 60_000;
pub const MAX_RATE_SOURCES: usize = 256;
pub const REVEAL_WINDOW_MS: u64 = 10_000;
pub const HANDOVER_TIMEOUT_MS: u64 = 3_000;
pub const PERSIST_TIMEOUT_MS: u64 = 5_000;
pub const WORKER_START_TIMEOUT_MS: u64 = 15_000;
pub const STREAM_START_TIMEOUT_MS: u64 = 5_000;
pub const SETTINGS_OP_TIMEOUT_MS: u64 = 10_000;

#[derive(Clone)]
pub struct DesktopConfig {
    pub desktop_cert: CertDer,
    pub trusted_mode: bool,
    pub mic_available: bool,
    pub voice_runtime: VoiceRuntime,
    pub platform: PlatformText,
    pub name: EndpointText,
    pub endpoints: crate::types::EndpointList,
    pub suppression_algorithms: crate::types::SuppressionList,
    pub persisted: PersistedSettings,
}

impl std::fmt::Debug for DesktopConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopConfig")
            .field("desktop_cert", &self.desktop_cert)
            .field("trusted_mode", &self.trusted_mode)
            .field("mic_available", &self.mic_available)
            .field("voice_runtime", &self.voice_runtime)
            .field("platform", &self.platform)
            .field("name", &self.name)
            .field("endpoints", &self.endpoints)
            .field("suppression_algorithms", &self.suppression_algorithms)
            .field("persisted", &self.persisted)
            .finish()
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectedPhone {
    pub fingerprint: Fingerprint,
    pub name: DisplayName,
    pub rtt_ms: u32,
}

#[derive(Clone, Debug)]
pub struct PendingGrant {
    pub conn: ConnId,
    pub req: ReqId,
    pub cert: CertDer,
    pub fingerprint: Fingerprint,
    pub name: DisplayName,
}

#[derive(Clone, Debug)]
pub enum MicSessionState {
    Stopped,
    StartingWorker {
        op: OpId,
        req: ReqId,
        epoch: Epoch,
        voice_snapshot: VoiceSettings,
        deadline: MonoMs,
    },
    StartingStream {
        op: OpId,
        worker_op: OpId,
        req: ReqId,
        epoch: Epoch,
        deadline: MonoMs,
    },
    Running {
        epoch: Epoch,
    },
}
#[derive(Clone, Debug)]
pub enum PlaybackSessionState {
    Stopped,
    Reopening {
        op: OpId,
        pending_start: Option<(ReqId, Epoch)>,
    },
    Starting {
        op: OpId,
        req: ReqId,
        epoch: Epoch,
        deadline: MonoMs,
    },
    Running {
        epoch: Epoch,
    },
}
#[derive(Clone, Debug)]
pub enum PendingSettingsOp {
    PreparingVoice {
        op: OpId,
        req: ReqId,
        expected: Revision,
        voice: VoiceSettings,
        deadline: MonoMs,
    },
    PersistingVoice {
        op: OpId,
        req: ReqId,
        expected: Revision,
        voice: VoiceSettings,
        next_rev: Revision,
        needs_worker_swap: bool,
        deadline: MonoMs,
    },
    ApplyingRoute {
        op: OpId,
        req: ReqId,
        expected: Revision,
        route: crate::types::Route,
        next_rev: Revision,
        deadline: MonoMs,
    },
    OpeningRoute {
        op: OpId,
        req: ReqId,
        route: crate::types::Route,
        next_rev: Revision,
        deadline: MonoMs,
    },
    RollingBackRoute {
        op: OpId,
        req: ReqId,
        deadline: MonoMs,
    },
}

#[derive(Clone, Debug)]
pub struct ActiveSession {
    pub conn: ConnId,
    pub cert: CertDer,
    pub fingerprint: Fingerprint,
    pub name: DisplayName,
    pub session_op: OpId,
    pub session: StreamSession,
    pub mic: MicSessionState,
    pub mic_worker: Option<OpId>,
    pub playback: PlaybackSessionState,
    pub settings_op: Option<PendingSettingsOp>,
}

#[derive(Clone, Debug)]
pub enum LeaseState {
    Free,
    Owned(ActiveSession),
    HandingOver {
        departing: ConnId,
        departing_op: OpId,
        departing_name: Option<DisplayName>,
        pending_grant: Option<PendingGrant>,
        deadline: MonoMs,
    },
    Resetting {
        departing_op: OpId,
    },
}

#[derive(Clone, Debug)]
pub struct PairingPending {
    pub conn: ConnId,
    pub id: DeviceId,
    pub name: DisplayName,
    pub cert: CertDer,
    pub commitment: [u8; 32],
    pub server_nonce: [u8; 32],
    pub deadline: MonoMs,
    pub op: OpId,
}

#[derive(Clone, Debug)]
struct PendingTouch {
    op: OpId,
    fingerprint: Fingerprint,
    unix_secs: UnixSecs,
    trust_gen: u64,
}

#[derive(Clone, Debug)]
struct PendingTrustCommit {
    op: OpId,
    next_trust: TrustStore,
    trust_gen: u64,
    deadline: MonoMs,
    reply_target: Option<(ConnId, ReqId, DeviceId, CertDer, DisplayName)>,
}

#[derive(Clone, Debug)]
pub enum PairingSlot {
    Idle,
    AwaitingNonceGeneration {
        pending: PairingPending,
        req: ReqId,
    },
    AwaitingReveal {
        pending: PairingPending,
        req: ReqId,
    },
    AwaitingApproval {
        pending: PairingPending,
        code: String,
        reveal_req: ReqId,
    },
    AwaitingConfirm {
        pending: PairingPending,
        code: String,
        reveal_req: ReqId,
    },
    AwaitingConfirmHuman {
        pending: PairingPending,
        code: String,
        reveal_req: ReqId,
    },
}

#[derive(Clone, Debug)]
pub struct QrSession {
    pub token: PairToken,
    pub expires_at: MonoMs,
    pub bound_to: Option<ConnId>,
}

#[derive(Clone, Debug)]
pub enum DesktopEvent {
    ConnectionOpened {
        conn: ConnId,
        cert: CertDer,
        source: PeerSourceId,
    },
    ConnectionAuthenticated {
        conn: ConnId,
    },
    WireIn {
        conn: ConnId,
        record: ClientRecord,
    },
    Disconnected {
        conn: ConnId,
    },
    AudioHardwareReleased {
        session_op: OpId,
    },
    MicWorkerReady {
        op: OpId,
    },
    MicWorkerFailed {
        op: OpId,
    },
    SettingsPersisted {
        op: OpId,
        result: Result<(), Code>,
    },
    RouteOpened {
        op: OpId,
        result: Result<(), Code>,
    },
    TrustPersisted {
        op: OpId,
        result: Result<(), Code>,
    },
    TrustTouchPersisted {
        op: OpId,
        fingerprint: Fingerprint,
        unix_secs: UnixSecs,
    },
    ServerNonceGenerated {
        op: OpId,
        nonce: [u8; 32],
    },
    OutputsChanged {
        endpoints: crate::types::EndpointList,
        resolved: Option<EndpointText>,
    },
    MicAvailabilityChanged(bool),
    VoiceRuntimeChanged {
        session_op: OpId,
        worker_op: Option<OpId>,
        runtime: VoiceRuntime,
    },
    MicStreamStarted {
        op: OpId,
        result: Result<(), Code>,
    },
    PlaybackStreamStarted {
        op: OpId,
        result: Result<(), Code>,
    },
    StreamFaulted {
        stream: Stream,
    },
    AudioPumpFailed {
        session_op: OpId,
    },
    PowerSuspended,
    PowerResumed,
    HumanApproved {
        op: OpId,
    },
    HumanDeclined {
        op: OpId,
    },
    ForgetPhone {
        cert: CertDer,
    },
    ForgetAllPhones,
    QrTokenSet {
        token: PairToken,
        expires_at: MonoMs,
    },
    QrTokenCleared,
    ActivateQr {
        token: PairToken,
        expires_at: MonoMs,
    },
    DeactivateQr,
    SetMuted(bool),
    ToggleMute,
    RttUpdated {
        conn: ConnId,
        rtt_ms: u32,
    },
    StorageDurabilityUncertain,
    DeadlineReached,
}

#[derive(Clone, Debug)]
pub enum DesktopEffect {
    Send {
        conn: ConnId,
        record: ServerRecord,
    },
    CloseConnection {
        conn: ConnId,
        code: CloseCode,
    },
    RequestHumanApproval {
        op: OpId,
        conn: ConnId,
        code: String,
        name: DisplayName,
        replaces: Option<Fingerprint>,
    },
    CancelHumanApproval {
        op: OpId,
    },
    PersistTrust {
        op: OpId,
        trust: TrustStore,
    },
    PersistSettings {
        op: OpId,
        settings: PersistedSettings,
    },
    OpenRoute {
        op: OpId,
        route: crate::types::Route,
    },
    SpawnVoiceWorker {
        op: OpId,
        voice: VoiceSettings,
        epoch: Epoch,
    },
    PrepareVoiceWorker {
        op: OpId,
        voice: VoiceSettings,
    },
    ConfigureVoiceWorker {
        op: OpId,
        voice: VoiceSettings,
    },
    GenerateServerNonce {
        op: OpId,
    },
    ForceResetAudioHardware {
        session_op: OpId,
    },
    RetireVoiceWorker {
        op: OpId,
    },
    SwapVoiceWorker {
        op: OpId,
    },
    AcquireAudioHardware {
        session_op: OpId,
    },
    ReleaseAudioHardware {
        session_op: OpId,
    },
    StartMicStream {
        op: OpId,
        worker_op: OpId,
        epoch: Epoch,
    },
    StopMicStream,
    StartPlaybackStream {
        op: OpId,
        epoch: Epoch,
    },
    StopPlaybackStream,
    ResumeNetworkAndAudio,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DesktopSnapshot {
    pub peers: Vec<(ConnId, ConnectedPhone)>,
    pub lease_owner: Option<ConnId>,
    pub generation: Generation,
    pub running: RunningStreams,
    pub revision: Revision,
    pub voice: VoiceSettings,
    pub route: crate::types::Route,
    pub persisted: PersistedSettings,
    pub failed: bool,
    pub pairing_active: bool,
    pub trusted_fingerprints: Vec<Fingerprint>,
    pub muted: bool,
    pub qr_token: Option<PairToken>,
}

struct ConnInfo {
    cert: CertDer,
    source: PeerSourceId,
    used_for_session: bool,
}

pub struct DesktopCore {
    desktop_cert: CertDer,
    trusted_mode: bool,
    mic_available: bool,
    voice_runtime: VoiceRuntime,
    resolved_output: Option<EndpointText>,
    trust_gen: u64,
    platform: PlatformText,
    name: EndpointText,
    endpoints: crate::types::EndpointList,
    suppression_algorithms: crate::types::SuppressionList,
    trust: TrustStore,
    failed: bool,
    connections: BTreeMap<ConnId, ConnInfo>,
    peers: BTreeMap<ConnId, ConnectedPhone>,
    lease: LeaseState,
    generation: Generation,
    settings: PersistedSettings,
    qr: Option<QrSession>,
    muted: bool,
    slot: PairingSlot,
    rate_global: VecDeque<MonoMs>,
    rate_by_source: BTreeMap<PeerSourceId, VecDeque<MonoMs>>,
    pending_touch: Option<PendingTouch>,
    pending_trust_commit: Option<PendingTrustCommit>,
    pending_revoke_ops: VecDeque<OpId>,
    next_op: u64,
}

impl ActiveSession {
    fn reply_error(&self, fx: &mut Vec<DesktopEffect>, req: ReqId, code: Code) {
        fx.push(DesktopEffect::Send {
            conn: self.conn,
            record: ServerRecord::Reply {
                id: req,
                message: ServerReply::Error { code },
            },
        });
    }

    fn is_active_worker(&self, op: OpId) -> bool {
        self.mic_worker == Some(op)
            || matches!(
                self.mic,
                MicSessionState::StartingStream { worker_op, .. } if worker_op == op
            )
            || matches!(
                self.settings_op,
                Some(PendingSettingsOp::PersistingVoice { op: cur, needs_worker_swap: true, .. })
                    if cur == op
            )
    }

    fn abort_mic(&mut self, effects: &mut Vec<DesktopEffect>, reply_code: Option<Code>) -> bool {
        let was_running = self.session.running().mic.is_some();
        let prev = std::mem::replace(&mut self.mic, MicSessionState::Stopped);
        let mut stop_emitted = false;
        match prev {
            MicSessionState::Stopped => {}
            MicSessionState::StartingWorker { op, req, .. } => {
                if let Some(code) = reply_code {
                    self.reply_error(effects, req, code);
                }
                if self.mic_worker != Some(op) {
                    effects.push(DesktopEffect::RetireVoiceWorker { op });
                }
            }
            MicSessionState::StartingStream { worker_op, req, .. } => {
                if let Some(code) = reply_code {
                    self.reply_error(effects, req, code);
                }
                effects.push(DesktopEffect::StopMicStream);
                stop_emitted = true;
                if self.mic_worker != Some(worker_op) {
                    effects.push(DesktopEffect::RetireVoiceWorker { op: worker_op });
                }
            }
            MicSessionState::Running { .. } => {}
        }
        if was_running {
            self.session.stop(Stream::Mic);
            if !stop_emitted {
                effects.push(DesktopEffect::StopMicStream);
            }
        }
        if let Some(op) = self.mic_worker.take() {
            effects.push(DesktopEffect::RetireVoiceWorker { op });
        }
        was_running
    }

    fn abort_playback(
        &mut self,
        effects: &mut Vec<DesktopEffect>,
        reply_code: Option<Code>,
    ) -> bool {
        let was_running = self.session.running().playback.is_some();
        let prev = std::mem::replace(&mut self.playback, PlaybackSessionState::Stopped);
        let mut stop_emitted = false;
        match prev {
            PlaybackSessionState::Stopped => {}
            PlaybackSessionState::Reopening { pending_start, .. } => {
                if let (Some((req, _)), Some(code)) = (pending_start, reply_code) {
                    self.reply_error(effects, req, code);
                }
            }
            PlaybackSessionState::Starting { req, .. } => {
                if let Some(code) = reply_code {
                    self.reply_error(effects, req, code);
                }
                effects.push(DesktopEffect::StopPlaybackStream);
                stop_emitted = true;
            }
            PlaybackSessionState::Running { .. } => {}
        }
        if was_running {
            self.session.stop(Stream::Playback);
            if !stop_emitted {
                effects.push(DesktopEffect::StopPlaybackStream);
            }
        }
        was_running
    }

    fn abort_settings_op(&mut self, effects: &mut Vec<DesktopEffect>, reply_code: Option<Code>) {
        match self.settings_op.take() {
            None => {}
            Some(PendingSettingsOp::PreparingVoice { op, req, .. }) => {
                if let Some(code) = reply_code {
                    self.reply_error(effects, req, code);
                }
                effects.push(DesktopEffect::RetireVoiceWorker { op });
            }
            Some(PendingSettingsOp::PersistingVoice {
                op,
                req,
                needs_worker_swap,
                ..
            }) => {
                if let Some(code) = reply_code {
                    self.reply_error(effects, req, code);
                }
                if needs_worker_swap {
                    effects.push(DesktopEffect::RetireVoiceWorker { op });
                }
            }
            Some(
                PendingSettingsOp::ApplyingRoute { req, .. }
                | PendingSettingsOp::OpeningRoute { req, .. }
                | PendingSettingsOp::RollingBackRoute { req, .. },
            ) => {
                if let Some(code) = reply_code {
                    self.reply_error(effects, req, code);
                }
            }
        }
        if matches!(self.playback, PlaybackSessionState::Reopening { .. }) {
            let prev = std::mem::replace(&mut self.playback, PlaybackSessionState::Stopped);
            if let PlaybackSessionState::Reopening {
                pending_start: Some((req, _)),
                ..
            } = prev
                && let Some(code) = reply_code
            {
                self.reply_error(effects, req, code);
            }
        }
    }

    fn teardown_all(
        &mut self,
        effects: &mut Vec<DesktopEffect>,
        reply_pending: Option<Code>,
    ) -> bool {
        let mic = self.abort_mic(effects, reply_pending);
        let playback = self.abort_playback(effects, reply_pending);
        self.abort_settings_op(effects, reply_pending);
        mic || playback
    }
}

struct PairRequestArgs {
    id: DeviceId,
    name: DisplayName,
    commitment: [u8; 32],
    token: Option<PairToken>,
}

struct PairConfirmArgs {
    id: DeviceId,
    accepted: bool,
}

impl DesktopCore {
    pub fn new(config: DesktopConfig, trust: TrustStore) -> Self {
        Self {
            desktop_cert: config.desktop_cert,
            trusted_mode: config.trusted_mode,
            mic_available: config.mic_available,
            voice_runtime: config.voice_runtime,
            resolved_output: None,
            trust_gen: 0,
            platform: config.platform,
            name: config.name,
            endpoints: config.endpoints,
            suppression_algorithms: config.suppression_algorithms,
            settings: config.persisted,
            trust,
            failed: false,
            connections: BTreeMap::new(),
            peers: BTreeMap::new(),
            lease: LeaseState::Free,
            generation: Generation(0),
            qr: None,
            muted: false,
            slot: PairingSlot::Idle,
            rate_global: VecDeque::new(),
            rate_by_source: BTreeMap::new(),
            pending_touch: None,
            pending_trust_commit: None,
            pending_revoke_ops: VecDeque::new(),
            next_op: 0,
        }
    }

    pub fn handle(
        &mut self,
        now: MonoMs,
        wall: UnixSecs,
        event: DesktopEvent,
    ) -> Vec<DesktopEffect> {
        let mut fx = Vec::new();
        self.sweep(now, &mut fx);
        match event {
            DesktopEvent::DeadlineReached => {}
            DesktopEvent::ConnectionOpened { conn, cert, source } => {
                if self.connections.len() >= MAX_CONNECTIONS
                    && !self.connections.contains_key(&conn)
                {
                    fx.push(DesktopEffect::CloseConnection {
                        conn,
                        code: CloseCode::Ended,
                    });
                } else if !self.failed {
                    self.connections.insert(
                        conn,
                        ConnInfo {
                            cert,
                            source,
                            used_for_session: false,
                        },
                    );
                }
            }
            DesktopEvent::ConnectionAuthenticated { conn } => {
                self.authenticate(conn, wall, &mut fx)
            }
            DesktopEvent::WireIn { conn, record } => self.wire_in(now, wall, conn, record, &mut fx),
            DesktopEvent::Disconnected { conn } => self.disconnect(now, conn, &mut fx),
            DesktopEvent::AudioHardwareReleased { session_op } => {
                self.audio_released(session_op, &mut fx)
            }
            DesktopEvent::MicWorkerReady { op } => self.mic_worker_ready(now, op, &mut fx),
            DesktopEvent::MicWorkerFailed { op } => self.mic_worker_failed(op, &mut fx),
            DesktopEvent::MicStreamStarted { op, result } => {
                self.mic_stream_started(op, result, &mut fx)
            }
            DesktopEvent::PlaybackStreamStarted { op, result } => {
                self.playback_stream_started(op, result, &mut fx)
            }
            DesktopEvent::StreamFaulted { stream } => self.stream_faulted(stream, &mut fx),
            DesktopEvent::AudioPumpFailed { session_op } => {
                self.audio_pump_failed(session_op, &mut fx)
            }
            DesktopEvent::SettingsPersisted { op, result } => {
                self.settings_persisted(now, op, result, &mut fx)
            }
            DesktopEvent::RouteOpened { op, result } => self.route_opened(now, op, result, &mut fx),
            DesktopEvent::TrustPersisted { op, result } => {
                self.trust_persisted(op, result, &mut fx)
            }
            DesktopEvent::ServerNonceGenerated { op, nonce } => {
                self.server_nonce_generated(now, op, nonce, &mut fx)
            }
            DesktopEvent::TrustTouchPersisted {
                op,
                fingerprint,
                unix_secs,
            } => self.touch_persisted(op, fingerprint, unix_secs),
            DesktopEvent::OutputsChanged {
                endpoints,
                resolved,
            } => {
                self.endpoints = endpoints;
                self.resolved_output = resolved;
                self.push_routes(&mut fx);
            }
            DesktopEvent::MicAvailabilityChanged(available) => {
                self.mic_available = available;
                let mut running_changed = false;
                if !available && let LeaseState::Owned(session) = &mut self.lease {
                    running_changed = session.abort_mic(&mut fx, Some(Code::Busy));
                }
                if !available {
                    self.reset_voice_runtime();
                }
                if running_changed {
                    self.push_status(&mut fx);
                }
                self.push_routes_all(&mut fx);
            }
            DesktopEvent::VoiceRuntimeChanged {
                session_op,
                worker_op,
                runtime,
            } => {
                let accepted = match &self.lease {
                    LeaseState::Owned(session) if session.session_op == session_op => {
                        if runtime != VoiceRuntime::Off {
                            self.mic_available
                                && matches!(
                                    session.mic,
                                    MicSessionState::StartingStream { .. }
                                        | MicSessionState::Running { .. }
                                )
                                && session.mic_worker.is_some()
                                && session.mic_worker == worker_op
                        } else {
                            matches!(
                                session.mic,
                                MicSessionState::Stopped | MicSessionState::StartingWorker { .. }
                            ) || worker_op == session.mic_worker
                        }
                    }
                    _ => false,
                };
                if accepted && self.voice_runtime != runtime {
                    self.voice_runtime = runtime;
                    self.push_routes(&mut fx);
                }
            }
            DesktopEvent::PowerSuspended => self.power_suspended(&mut fx),
            DesktopEvent::PowerResumed => {
                self.push_routes(&mut fx);
                self.push_status(&mut fx);
                fx.push(DesktopEffect::ResumeNetworkAndAudio);
            }
            DesktopEvent::HumanApproved { op } => self.human_approved(now, op, &mut fx),
            DesktopEvent::HumanDeclined { op } => self.human_declined(op, &mut fx),
            DesktopEvent::ForgetPhone { cert } => self.revoke_cert(now, &cert, &mut fx),
            DesktopEvent::ForgetAllPhones => self.revoke_all(now, &mut fx),
            DesktopEvent::QrTokenSet { token, expires_at } => {
                self.qr = Some(QrSession {
                    token,
                    expires_at,
                    bound_to: None,
                });
            }
            DesktopEvent::QrTokenCleared | DesktopEvent::DeactivateQr => self.qr = None,
            DesktopEvent::ActivateQr { token, expires_at } => {
                self.qr = Some(QrSession {
                    token,
                    expires_at,
                    bound_to: None,
                });
            }
            DesktopEvent::SetMuted(muted) => self.muted = muted,
            DesktopEvent::ToggleMute => self.muted = !self.muted,
            DesktopEvent::RttUpdated { conn, rtt_ms } => {
                if let Some(peer) = self.peers.get_mut(&conn) {
                    peer.rtt_ms = rtt_ms;
                }
            }
            DesktopEvent::StorageDurabilityUncertain => self.storage_failed(&mut fx),
        }
        fx
    }

    pub fn snapshot(&self) -> DesktopSnapshot {
        let (lease_owner, running) = match &self.lease {
            LeaseState::Owned(session) => (Some(session.conn), session.session.running()),
            _ => (None, RunningStreams::default()),
        };
        DesktopSnapshot {
            peers: self
                .peers
                .iter()
                .map(|(conn, phone)| (*conn, phone.clone()))
                .collect(),
            lease_owner,
            generation: self.generation,
            running,
            revision: self.revision(),
            voice: self.settings.voice,
            route: self.settings.route.clone(),
            persisted: self.persisted(),
            failed: self.failed,
            pairing_active: !matches!(self.slot, PairingSlot::Idle)
                || self.pending_trust_commit.is_some(),
            muted: self.muted,
            qr_token: self.qr.as_ref().map(|session| session.token.clone()),
            trusted_fingerprints: self
                .trust
                .phones()
                .iter()
                .map(|peer| peer.fingerprint())
                .collect(),
        }
    }

    pub fn trust(&self) -> &TrustStore {
        &self.trust
    }

    pub fn next_deadline(&self) -> Option<MonoMs> {
        let slot_deadline = match &self.slot {
            PairingSlot::Idle => None,
            PairingSlot::AwaitingNonceGeneration { pending, .. }
            | PairingSlot::AwaitingReveal { pending, .. }
            | PairingSlot::AwaitingApproval { pending, .. }
            | PairingSlot::AwaitingConfirm { pending, .. }
            | PairingSlot::AwaitingConfirmHuman { pending, .. } => Some(pending.deadline),
        };
        let handover_deadline = match &self.lease {
            LeaseState::HandingOver { deadline, .. } => Some(*deadline),
            _ => None,
        };
        let qr_deadline = self.qr.as_ref().map(|qr| qr.expires_at);
        let trust_deadline = self.pending_trust_commit.as_ref().map(|c| c.deadline);
        let session_deadline = match &self.lease {
            LeaseState::Owned(session) => {
                let mic_deadline = match &session.mic {
                    MicSessionState::StartingWorker { deadline, .. }
                    | MicSessionState::StartingStream { deadline, .. } => Some(*deadline),
                    _ => None,
                };
                let playback_deadline = match &session.playback {
                    PlaybackSessionState::Starting { deadline, .. } => Some(*deadline),
                    _ => None,
                };
                let settings_deadline = match &session.settings_op {
                    Some(
                        PendingSettingsOp::PreparingVoice { deadline, .. }
                        | PendingSettingsOp::PersistingVoice { deadline, .. }
                        | PendingSettingsOp::ApplyingRoute { deadline, .. }
                        | PendingSettingsOp::OpeningRoute { deadline, .. }
                        | PendingSettingsOp::RollingBackRoute { deadline, .. },
                    ) => Some(*deadline),
                    None => None,
                };
                [mic_deadline, playback_deadline, settings_deadline]
                    .into_iter()
                    .flatten()
                    .min_by_key(|deadline| deadline.0)
            }
            _ => None,
        };
        [
            slot_deadline,
            handover_deadline,
            qr_deadline,
            trust_deadline,
            session_deadline,
        ]
        .into_iter()
        .flatten()
        .min_by_key(|deadline| deadline.0)
    }

    fn persisted(&self) -> PersistedSettings {
        self.settings.clone()
    }

    fn revision(&self) -> Revision {
        match &self.lease {
            LeaseState::Owned(session) => session.session.revision(),
            _ => self.settings.revision,
        }
    }

    fn bump_generation(&mut self) {
        self.generation = Generation(self.generation.0.saturating_add(1));
    }

    fn next_op(&mut self) -> OpId {
        self.next_op += 1;
        OpId(self.next_op)
    }

    fn reset_voice_runtime(&mut self) -> bool {
        if self.voice_runtime == VoiceRuntime::Off {
            return false;
        }
        self.voice_runtime = VoiceRuntime::Off;
        true
    }

    fn reset_voice_runtime_and_push(&mut self, fx: &mut Vec<DesktopEffect>) {
        if self.reset_voice_runtime() {
            self.push_routes(fx);
        }
    }

    fn sweep(&mut self, now: MonoMs, fx: &mut Vec<DesktopEffect>) {
        if let Some(qr) = &self.qr
            && now.0 >= qr.expires_at.0
        {
            self.qr = None;
        }
        if self
            .pending_trust_commit
            .as_ref()
            .is_some_and(|commit| now.0 >= commit.deadline.0)
        {
            self.storage_failed(fx);
            return;
        }
        let expired = match &self.slot {
            PairingSlot::Idle => false,
            PairingSlot::AwaitingNonceGeneration { pending, .. }
            | PairingSlot::AwaitingReveal { pending, .. }
            | PairingSlot::AwaitingApproval { pending, .. }
            | PairingSlot::AwaitingConfirm { pending, .. }
            | PairingSlot::AwaitingConfirmHuman { pending, .. } => now.0 >= pending.deadline.0,
        };
        if expired {
            self.abort_pairing(fx, Some(PairFinalOutcome::Expired));
        }
        let handover_expired =
            matches!(&self.lease, LeaseState::HandingOver { deadline, .. } if now.0 >= deadline.0);
        if handover_expired {
            let taken = std::mem::replace(&mut self.lease, LeaseState::Free);
            if let LeaseState::HandingOver {
                departing_op,
                pending_grant,
                ..
            } = taken
            {
                self.lease = LeaseState::Resetting { departing_op };
                fx.push(DesktopEffect::ForceResetAudioHardware {
                    session_op: departing_op,
                });
                if let Some(grant) = pending_grant {
                    self.err(fx, grant.conn, grant.req, Code::Busy);
                }
            }
        }
        let mic_expired = match &self.lease {
            LeaseState::Owned(session) => match &session.mic {
                MicSessionState::StartingWorker { deadline, .. }
                | MicSessionState::StartingStream { deadline, .. } => now.0 >= deadline.0,
                _ => false,
            },
            _ => false,
        };
        if mic_expired {
            let mut running_changed = false;
            if let LeaseState::Owned(session) = &mut self.lease {
                running_changed = session.abort_mic(fx, Some(Code::Busy));
            }
            self.reset_voice_runtime_and_push(fx);
            if running_changed {
                self.push_status(fx);
            }
        }
        let playback_expired = matches!(
            &self.lease,
            LeaseState::Owned(session)
                if matches!(&session.playback, PlaybackSessionState::Starting { deadline, .. } if now.0 >= deadline.0)
        );
        if playback_expired {
            let mut running_changed = false;
            if let LeaseState::Owned(session) = &mut self.lease {
                running_changed = session.abort_playback(fx, Some(Code::Busy));
            }
            if running_changed {
                self.push_status(fx);
            }
        }
        enum SettingsExpiry {
            Voice,
            ApplyingRoute,
            OpeningRoute { req: ReqId },
            RollingBackRoute { req: ReqId },
        }
        let settings_expiry = match &self.lease {
            LeaseState::Owned(session) => match &session.settings_op {
                Some(
                    PendingSettingsOp::PreparingVoice { deadline, .. }
                    | PendingSettingsOp::PersistingVoice { deadline, .. },
                ) if now.0 >= deadline.0 => Some(SettingsExpiry::Voice),
                Some(PendingSettingsOp::ApplyingRoute { deadline, .. }) if now.0 >= deadline.0 => {
                    Some(SettingsExpiry::ApplyingRoute)
                }
                Some(PendingSettingsOp::OpeningRoute { req, deadline, .. })
                    if now.0 >= deadline.0 =>
                {
                    Some(SettingsExpiry::OpeningRoute { req: *req })
                }
                Some(PendingSettingsOp::RollingBackRoute { req, deadline, .. })
                    if now.0 >= deadline.0 =>
                {
                    Some(SettingsExpiry::RollingBackRoute { req: *req })
                }
                _ => None,
            },
            _ => None,
        };
        match settings_expiry {
            Some(SettingsExpiry::Voice) => {
                if let LeaseState::Owned(session) = &mut self.lease {
                    session.abort_settings_op(fx, Some(Code::Busy));
                }
            }
            Some(SettingsExpiry::ApplyingRoute) => {
                if let LeaseState::Owned(session) = &mut self.lease {
                    session.abort_settings_op(fx, Some(Code::Busy));
                }
            }
            Some(SettingsExpiry::OpeningRoute { req }) => {
                self.begin_route_rollback(now, fx, req);
            }
            Some(SettingsExpiry::RollingBackRoute { req }) => {
                let conn = match &self.lease {
                    LeaseState::Owned(session) => session.conn,
                    _ => return,
                };
                let changed = if let LeaseState::Owned(session) = &mut self.lease {
                    session.settings_op = None;
                    session.abort_playback(fx, Some(Code::RouteConflict))
                } else {
                    false
                };
                if changed {
                    self.push_status(fx);
                }
                self.err(fx, conn, req, Code::RouteConflict);
                self.storage_failed(fx);
            }
            None => {}
        }
    }

    fn slot_pending(&self) -> Option<&PairingPending> {
        match &self.slot {
            PairingSlot::Idle => None,
            PairingSlot::AwaitingNonceGeneration { pending, .. }
            | PairingSlot::AwaitingReveal { pending, .. }
            | PairingSlot::AwaitingApproval { pending, .. }
            | PairingSlot::AwaitingConfirm { pending, .. }
            | PairingSlot::AwaitingConfirmHuman { pending, .. } => Some(pending),
        }
    }

    fn abort_pairing(&mut self, fx: &mut Vec<DesktopEffect>, outcome: Option<PairFinalOutcome>) {
        let taken = std::mem::replace(&mut self.slot, PairingSlot::Idle);
        let (pending, reply_req, was_approval) = match taken {
            PairingSlot::Idle => return,
            PairingSlot::AwaitingNonceGeneration { pending, req } => (pending, Some(req), false),
            PairingSlot::AwaitingReveal { pending, req } => (pending, Some(req), false),
            PairingSlot::AwaitingApproval {
                pending,
                reveal_req,
                ..
            } => (pending, Some(reveal_req), true),
            PairingSlot::AwaitingConfirm { pending, .. }
            | PairingSlot::AwaitingConfirmHuman { pending, .. } => (pending, None, false),
        };
        let is_session_conn = self
            .connections
            .get(&pending.conn)
            .is_some_and(|info| info.used_for_session);
        if was_approval {
            fx.push(DesktopEffect::CancelHumanApproval { op: pending.op });
        }
        if let Some(qr) = &mut self.qr
            && qr.bound_to == Some(pending.conn)
        {
            qr.bound_to = None;
        }
        if let Some(outcome) = outcome {
            match reply_req {
                Some(req) => {
                    self.reply(
                        fx,
                        pending.conn,
                        req,
                        ServerReply::PairFinal {
                            id: pending.id,
                            outcome,
                        },
                    );
                    if !is_session_conn {
                        fx.push(DesktopEffect::CloseConnection {
                            conn: pending.conn,
                            code: CloseCode::Ended,
                        });
                    }
                }
                None => {
                    fx.push(DesktopEffect::Send {
                        conn: pending.conn,
                        record: ServerRecord::Push {
                            message: ServerPush::PairFinal {
                                id: pending.id,
                                outcome,
                            },
                        },
                    });
                    if !is_session_conn {
                        fx.push(DesktopEffect::CloseConnection {
                            conn: pending.conn,
                            code: CloseCode::Ended,
                        });
                    }
                }
            }
        }
        if outcome.is_some() && !is_session_conn {
            self.connections.remove(&pending.conn);
            self.peers.remove(&pending.conn);
        }
    }

    fn push_status(&self, fx: &mut Vec<DesktopEffect>) {
        if let LeaseState::Owned(session) = &self.lease {
            fx.push(DesktopEffect::Send {
                conn: session.conn,
                record: ServerRecord::Push {
                    message: ServerPush::Status {
                        revision: self.revision(),
                        running: session.session.running(),
                    },
                },
            });
        }
    }

    fn push_routes(&self, fx: &mut Vec<DesktopEffect>) {
        if let LeaseState::Owned(session) = &self.lease {
            let routes = self.routes_snapshot();
            fx.push(DesktopEffect::Send {
                conn: session.conn,
                record: ServerRecord::Push {
                    message: ServerPush::DesktopRoutes(routes),
                },
            });
        }
    }
    fn push_routes_all(&self, fx: &mut Vec<DesktopEffect>) {
        let mut targets: std::collections::BTreeSet<ConnId> = self.peers.keys().copied().collect();
        if let LeaseState::Owned(session) = &self.lease {
            targets.insert(session.conn);
        }
        if targets.is_empty() {
            return;
        }
        let routes = self.routes_snapshot();
        for conn in targets {
            fx.push(DesktopEffect::Send {
                conn,
                record: ServerRecord::Push {
                    message: ServerPush::DesktopRoutes(routes.clone()),
                },
            });
        }
    }
    fn reply(&self, fx: &mut Vec<DesktopEffect>, conn: ConnId, req: ReqId, message: ServerReply) {
        fx.push(DesktopEffect::Send {
            conn,
            record: ServerRecord::Reply { id: req, message },
        });
    }
    fn err(&self, fx: &mut Vec<DesktopEffect>, conn: ConnId, req: ReqId, code: Code) {
        self.reply(fx, conn, req, ServerReply::Error { code });
    }
    fn ownership_for(&self, conn: ConnId) -> Ownership {
        let state = match &self.lease {
            LeaseState::Free => OwnershipState::Free,
            LeaseState::Owned(session) if session.conn == conn => OwnershipState::OwnedBySelf,
            LeaseState::Owned(session) => OwnershipState::OwnedByOther {
                owner: session.name.clone(),
            },
            LeaseState::HandingOver { departing, .. } if *departing == conn => OwnershipState::Free,
            LeaseState::HandingOver { departing_name, .. } => match departing_name {
                Some(owner) => OwnershipState::OwnedByOther {
                    owner: owner.clone(),
                },
                None => OwnershipState::Free,
            },
            LeaseState::Resetting { .. } => OwnershipState::Free,
        };
        Ownership {
            generation: self.generation,
            state,
        }
    }
    fn status_message(&self) -> ServerReply {
        let running = match &self.lease {
            LeaseState::Owned(session) => session.session.running(),
            _ => RunningStreams::default(),
        };
        ServerReply::Status {
            revision: self.revision(),
            running,
        }
    }
    fn routes_snapshot(&self) -> DesktopRoutes {
        DesktopRoutes {
            voice_runtime: Some(self.voice_runtime),
            mic_available: Some(self.mic_available),
            platform: self.platform.clone(),
            name: self.name.clone(),
            endpoints: self.endpoints.clone(),
            effective: Some(self.settings.route.clone()),
            resolved: self.resolved_output.clone(),
            revision: self.revision(),
            voice: self.settings.voice,
            suppression_algorithms: self.suppression_algorithms.clone(),
        }
    }

    fn authenticate(&mut self, conn: ConnId, wall: UnixSecs, fx: &mut Vec<DesktopEffect>) {
        if self.failed {
            return;
        }
        let Some(info) = self.connections.get(&conn) else {
            return;
        };
        let cert = info.cert.clone();
        if !self.trust.contains(&cert) {
            return;
        }
        if self.peers.len() >= MAX_CONNECTIONS && !self.peers.contains_key(&conn) {
            fx.push(DesktopEffect::CloseConnection {
                conn,
                code: CloseCode::Ended,
            });
            self.connections.remove(&conn);
            return;
        }
        let name = self
            .trust
            .phones()
            .iter()
            .find(|peer| peer.certificate() == &cert)
            .map(|peer| peer.name().clone())
            .unwrap_or_else(DisplayName::phone_fallback);
        self.peers.insert(
            conn,
            ConnectedPhone {
                fingerprint: cert.fingerprint(),
                name,
                rtt_ms: 0,
            },
        );
        let routes = self.routes_snapshot();
        fx.push(DesktopEffect::Send {
            conn,
            record: ServerRecord::Push {
                message: ServerPush::DesktopRoutes(routes),
            },
        });
        if self.pending_touch.is_none()
            && let Some(next) = self.trust.touch(&cert, wall)
        {
            let op = self.next_op();
            self.pending_touch = Some(PendingTouch {
                op,
                fingerprint: cert.fingerprint(),
                unix_secs: wall,
                trust_gen: self.trust_gen,
            });
            fx.push(DesktopEffect::PersistTrust { op, trust: next });
        }
    }

    fn wire_in(
        &mut self,
        now: MonoMs,
        wall: UnixSecs,
        conn: ConnId,
        record: ClientRecord,
        fx: &mut Vec<DesktopEffect>,
    ) {
        let Some(info) = self.connections.get(&conn) else {
            if self.failed {
                self.err(fx, conn, record.id, Code::Busy);
            }
            return;
        };
        let cert = info.cert.clone();
        let req = record.id;
        match record.message {
            ClientMessage::PairRequest { .. }
            | ClientMessage::PairReveal { .. }
            | ClientMessage::PairConfirm { .. } => {
                let message = record.message;
                self.pairing_message(now, wall, conn, req, message, fx);
            }
            message => {
                if self.failed || !self.trust.contains(&cert) {
                    self.err(fx, conn, req, Code::Unauthorized);
                    fx.push(DesktopEffect::CloseConnection {
                        conn,
                        code: CloseCode::Ended,
                    });
                    self.disconnect(now, conn, fx);
                    return;
                }
                self.trusted_message(now, wall, conn, req, message, fx);
            }
        }
    }

    fn trusted_message(
        &mut self,
        now: MonoMs,
        wall: UnixSecs,
        conn: ConnId,
        req: ReqId,
        message: ClientMessage,
        fx: &mut Vec<DesktopEffect>,
    ) {
        if let Some(info) = self.connections.get_mut(&conn) {
            info.used_for_session = true;
        }
        match message {
            ClientMessage::GetState {} => {
                let status = self.status_message();
                self.reply(fx, conn, req, status);
            }
            ClientMessage::GetOwnership {} => {
                let ownership = self.ownership_for(conn);
                self.reply(fx, conn, req, ServerReply::Ownership(ownership));
            }
            ClientMessage::Capabilities {} => {
                let routes = self.routes_snapshot();
                self.reply(
                    fx,
                    conn,
                    req,
                    ServerReply::Capabilities {
                        desktop: Some(routes),
                    },
                );
            }
            ClientMessage::Acquire {
                expected_generation,
            } => self.acquire(now, conn, req, expected_generation, fx),
            ClientMessage::Release {} => self.release(now, conn, req, fx),
            ClientMessage::Start { stream, epoch } => {
                self.start_stream(now, conn, req, stream, epoch, fx)
            }
            ClientMessage::Stop { stream } => self.stop_stream(conn, req, stream, fx),
            ClientMessage::ApplyRoute {
                expected_revision,
                route,
            } => self.apply_route(now, conn, req, expected_revision, route, fx),
            ClientMessage::ApplyVoice {
                expected_revision,
                voice,
            } => self.apply_voice(now, conn, req, expected_revision, voice, fx),
            ClientMessage::Unpair {} => {
                if let Some(info) = self.connections.get(&conn) {
                    let cert = info.cert.clone();
                    self.revoke_cert(now, &cert, fx);
                }
            }
            ClientMessage::PairRequest { .. }
            | ClientMessage::PairReveal { .. }
            | ClientMessage::PairConfirm { .. } => {
                self.pairing_message(now, wall, conn, req, message, fx)
            }
        }
    }

    fn grant_free(&mut self, conn: ConnId, req: ReqId, fx: &mut Vec<DesktopEffect>) {
        let Some(info) = self.connections.get(&conn) else {
            return;
        };
        let cert = info.cert.clone();
        let name = self
            .peers
            .get(&conn)
            .map(|peer| peer.name.clone())
            .unwrap_or_else(|| {
                self.trust
                    .phones()
                    .iter()
                    .find(|peer| peer.certificate() == &cert)
                    .map(|peer| peer.name().clone())
                    .unwrap_or_else(DisplayName::phone_fallback)
            });
        self.bump_generation();
        let session_op = self.next_op();
        self.lease = LeaseState::Owned(ActiveSession {
            conn,
            cert: cert.clone(),
            fingerprint: cert.fingerprint(),
            name,
            session_op,
            session: StreamSession::new(self.revision()),
            mic: MicSessionState::Stopped,
            mic_worker: None,
            playback: PlaybackSessionState::Stopped,
            settings_op: None,
        });
        fx.push(DesktopEffect::AcquireAudioHardware { session_op });
        let ownership = self.ownership_for(conn);
        self.reply(fx, conn, req, ServerReply::Ownership(ownership));
    }

    fn acquire(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        req: ReqId,
        expected_generation: Option<Generation>,
        fx: &mut Vec<DesktopEffect>,
    ) {
        enum View {
            Free,
            Mine,
            Other {
                conn: ConnId,
                op: OpId,
                name: DisplayName,
                fingerprint: Fingerprint,
            },
            HandingOver,
        }
        let view = match &self.lease {
            LeaseState::Free => View::Free,
            LeaseState::Owned(session) if session.conn == conn => View::Mine,
            LeaseState::Owned(session) => View::Other {
                conn: session.conn,
                op: session.session_op,
                name: session.name.clone(),
                fingerprint: session.fingerprint,
            },
            LeaseState::HandingOver { .. } | LeaseState::Resetting { .. } => View::HandingOver,
        };
        match view {
            View::HandingOver => self.err(fx, conn, req, Code::Busy),
            View::Mine => {
                let ownership = self.ownership_for(conn);
                self.reply(fx, conn, req, ServerReply::Ownership(ownership));
            }
            View::Free => match expected_generation {
                Some(generation) if generation != self.generation => {
                    let ownership = self.ownership_for(conn);
                    self.reply(fx, conn, req, ServerReply::Ownership(ownership));
                }
                _ => self.grant_free(conn, req, fx),
            },
            View::Other {
                conn: departing,
                op: departing_op,
                name: owner_name,
                fingerprint: owner_fingerprint,
            } => {
                let same_self = self
                    .connections
                    .get(&conn)
                    .is_some_and(|info| info.cert.fingerprint() == owner_fingerprint);
                let takeover =
                    same_self || matches!(expected_generation, Some(g) if g == self.generation);
                if takeover {
                    let Some(info) = self.connections.get(&conn) else {
                        return;
                    };
                    let cert = info.cert.clone();
                    let name = self
                        .peers
                        .get(&conn)
                        .map(|peer| peer.name.clone())
                        .unwrap_or_else(|| {
                            self.trust
                                .phones()
                                .iter()
                                .find(|peer| peer.certificate() == &cert)
                                .map(|peer| peer.name().clone())
                                .unwrap_or_else(DisplayName::phone_fallback)
                        });
                    self.bump_generation();
                    if let LeaseState::Owned(mut departing_session) =
                        std::mem::replace(&mut self.lease, LeaseState::Free)
                    {
                        departing_session.teardown_all(fx, None);
                    }
                    self.reset_voice_runtime_and_push(fx);
                    self.lease = LeaseState::HandingOver {
                        departing,
                        departing_op,
                        departing_name: Some(owner_name),
                        deadline: MonoMs(now.0.saturating_add(HANDOVER_TIMEOUT_MS)),
                        pending_grant: Some(PendingGrant {
                            conn,
                            req,
                            fingerprint: cert.fingerprint(),
                            cert,
                            name,
                        }),
                    };
                    fx.push(DesktopEffect::CloseConnection {
                        conn: departing,
                        code: CloseCode::Moved,
                    });
                    fx.push(DesktopEffect::ReleaseAudioHardware {
                        session_op: departing_op,
                    });
                } else {
                    let ownership = Ownership {
                        generation: self.generation,
                        state: OwnershipState::OwnedByOther { owner: owner_name },
                    };
                    self.reply(fx, conn, req, ServerReply::Ownership(ownership));
                }
            }
        }
    }

    fn release(&mut self, now: MonoMs, conn: ConnId, req: ReqId, fx: &mut Vec<DesktopEffect>) {
        let is_owner = matches!(&self.lease, LeaseState::Owned(session) if session.conn == conn);
        if is_owner
            && let LeaseState::Owned(mut session) =
                std::mem::replace(&mut self.lease, LeaseState::Free)
        {
            self.bump_generation();
            let op = session.session_op;
            session.teardown_all(fx, Some(Code::Busy));
            self.reset_voice_runtime_and_push(fx);
            self.lease = LeaseState::HandingOver {
                departing: conn,
                departing_op: op,
                departing_name: Some(session.name),
                pending_grant: None,
                deadline: MonoMs(now.0.saturating_add(HANDOVER_TIMEOUT_MS)),
            };
            fx.push(DesktopEffect::ReleaseAudioHardware { session_op: op });
        }
        let ownership = self.ownership_for(conn);
        let ownership = if is_owner {
            Ownership {
                generation: self.generation,
                state: OwnershipState::Free,
            }
        } else {
            ownership
        };
        self.reply(fx, conn, req, ServerReply::Ownership(ownership));
    }

    fn audio_released(&mut self, session_op: OpId, fx: &mut Vec<DesktopEffect>) {
        if matches!(&self.lease, LeaseState::Resetting { departing_op } if *departing_op == session_op)
        {
            self.lease = LeaseState::Free;
            return;
        }
        let LeaseState::HandingOver { departing_op, .. } = &self.lease else {
            return;
        };
        if *departing_op != session_op {
            return;
        }
        let grant = match &self.lease {
            LeaseState::HandingOver { pending_grant, .. } => pending_grant.clone(),
            _ => None,
        };
        self.lease = LeaseState::Free;
        if let Some(grant) = grant
            && self.connections.contains_key(&grant.conn)
            && self.trust.contains(&grant.cert)
            && !self.failed
        {
            let new_op = self.next_op();
            self.lease = LeaseState::Owned(ActiveSession {
                conn: grant.conn,
                cert: grant.cert.clone(),
                fingerprint: grant.fingerprint,
                name: grant.name.clone(),
                session_op: new_op,
                session: StreamSession::new(self.revision()),
                mic: MicSessionState::Stopped,
                mic_worker: None,
                playback: PlaybackSessionState::Stopped,
                settings_op: None,
            });
            fx.push(DesktopEffect::AcquireAudioHardware { session_op: new_op });
            let ownership = self.ownership_for(grant.conn);
            self.reply(fx, grant.conn, grant.req, ServerReply::Ownership(ownership));
        }
    }

    fn disconnect(&mut self, now: MonoMs, conn: ConnId, fx: &mut Vec<DesktopEffect>) {
        self.connections.remove(&conn);
        self.peers.remove(&conn);
        if let Some(commit) = &mut self.pending_trust_commit
            && commit
                .reply_target
                .as_ref()
                .is_some_and(|(target, ..)| *target == conn)
        {
            commit.reply_target = None;
        }
        if self
            .slot_pending()
            .is_some_and(|pending| pending.conn == conn)
        {
            self.abort_pairing(fx, None);
        }
        match &mut self.lease {
            LeaseState::Owned(session) if session.conn == conn => {
                self.generation = Generation(self.generation.0.saturating_add(1));
                let op = session.session_op;
                let name = session.name.clone();
                session.teardown_all(fx, None);
                self.reset_voice_runtime_and_push(fx);
                self.lease = LeaseState::HandingOver {
                    departing: conn,
                    departing_op: op,
                    departing_name: Some(name),
                    pending_grant: None,
                    deadline: MonoMs(now.0.saturating_add(HANDOVER_TIMEOUT_MS)),
                };
                fx.push(DesktopEffect::ReleaseAudioHardware { session_op: op });
            }
            LeaseState::HandingOver { pending_grant, .. }
                if pending_grant
                    .as_ref()
                    .is_some_and(|grant| grant.conn == conn) =>
            {
                *pending_grant = None;
            }
            _ => {}
        }
    }

    fn stream_faulted(&mut self, stream: Stream, fx: &mut Vec<DesktopEffect>) {
        let mut was_reopening = false;
        {
            let LeaseState::Owned(session) = &mut self.lease else {
                return;
            };
            match stream {
                Stream::Playback => {
                    was_reopening =
                        matches!(session.playback, PlaybackSessionState::Reopening { .. });
                    session.abort_playback(fx, Some(Code::RouteConflict));
                }
                Stream::Mic => {
                    session.abort_mic(fx, Some(Code::Busy));
                }
            }
        }
        if matches!(stream, Stream::Mic) {
            self.reset_voice_runtime();
        }
        match stream {
            Stream::Playback => {
                if !was_reopening {
                    self.push_status(fx);
                }
                self.push_routes(fx);
            }
            Stream::Mic => {
                self.push_status(fx);
                self.push_routes(fx);
            }
        }
    }

    fn audio_pump_failed(&mut self, session_op: OpId, fx: &mut Vec<DesktopEffect>) {
        let conn = match &mut self.lease {
            LeaseState::Owned(session) if session.session_op == session_op => {
                let conn = session.conn;
                session.teardown_all(fx, Some(Code::Busy));
                conn
            }
            _ => return,
        };
        self.reset_voice_runtime_and_push(fx);
        fx.push(DesktopEffect::CloseConnection {
            conn,
            code: CloseCode::Failed,
        });
        self.lease = LeaseState::Resetting {
            departing_op: session_op,
        };
        fx.push(DesktopEffect::ReleaseAudioHardware { session_op });
    }

    fn power_suspended(&mut self, fx: &mut Vec<DesktopEffect>) {
        if let LeaseState::Owned(session) = &mut self.lease {
            session.teardown_all(fx, Some(Code::Busy));
        }
        self.reset_voice_runtime();
        self.push_routes(fx);
        self.push_status(fx);
    }
    fn revoke_cert(&mut self, now: MonoMs, cert: &CertDer, fx: &mut Vec<DesktopEffect>) {
        self.trust_gen = self.trust_gen.saturating_add(1);
        self.pending_touch = None;
        self.trust = self.trust.forget(cert);
        let conns: Vec<ConnId> = self
            .connections
            .iter()
            .filter(|(_, info)| &info.cert == cert)
            .map(|(conn, _)| *conn)
            .collect();
        for conn in conns {
            fx.push(DesktopEffect::CloseConnection {
                conn,
                code: CloseCode::Forgotten,
            });
            self.disconnect(now, conn, fx);
        }
        let op = self.next_op();
        self.pending_revoke_ops.push_back(op);
        fx.push(DesktopEffect::PersistTrust {
            op,
            trust: self.trust.clone(),
        });
    }

    fn revoke_all(&mut self, now: MonoMs, fx: &mut Vec<DesktopEffect>) {
        self.trust_gen = self.trust_gen.saturating_add(1);
        self.pending_touch = None;
        self.trust = self.trust.forget_all();
        let conns: Vec<ConnId> = self.connections.keys().copied().collect();
        for conn in conns {
            fx.push(DesktopEffect::CloseConnection {
                conn,
                code: CloseCode::Forgotten,
            });
            self.disconnect(now, conn, fx);
        }
        let op = self.next_op();
        self.pending_revoke_ops.push_back(op);
        fx.push(DesktopEffect::PersistTrust {
            op,
            trust: self.trust.clone(),
        });
    }

    fn storage_failed(&mut self, fx: &mut Vec<DesktopEffect>) {
        if self.failed {
            return;
        }
        self.failed = true;
        self.trust_gen = self.trust_gen.saturating_add(1);
        self.pending_touch = None;
        self.pending_trust_commit = None;
        self.trust = TrustStore::new();
        self.abort_pairing(fx, None);
        self.qr = None;
        if let LeaseState::Owned(session) = &mut self.lease {
            let session_op = session.session_op;
            session.teardown_all(fx, None);
            fx.push(DesktopEffect::ReleaseAudioHardware { session_op });
        }
        self.reset_voice_runtime_and_push(fx);
        self.lease = LeaseState::Free;
        let conns: Vec<ConnId> = self.connections.keys().copied().collect();
        for conn in conns {
            fx.push(DesktopEffect::CloseConnection {
                conn,
                code: CloseCode::Storage,
            });
        }
        self.connections.clear();
        self.peers.clear();
    }

    fn pairing_message(
        &mut self,
        now: MonoMs,
        wall: UnixSecs,
        conn: ConnId,
        req: ReqId,
        message: ClientMessage,
        fx: &mut Vec<DesktopEffect>,
    ) {
        match message {
            ClientMessage::PairRequest {
                id,
                name,
                commitment,
                token,
            } => self.pair_request(
                now,
                conn,
                req,
                PairRequestArgs {
                    id,
                    name,
                    commitment,
                    token,
                },
                fx,
            ),
            ClientMessage::PairReveal { nonce } => self.pair_reveal(now, conn, req, nonce, fx),
            ClientMessage::PairConfirm { id, accepted } => {
                self.pair_confirm(now, conn, req, PairConfirmArgs { id, accepted }, wall, fx)
            }
            _ => self.err(fx, conn, req, Code::Invalid),
        }
    }

    fn prune(window: &mut VecDeque<MonoMs>, now: MonoMs, span_ms: u64) {
        while let Some(front) = window.front() {
            if front.0.saturating_add(span_ms) <= now.0 {
                window.pop_front();
            } else {
                break;
            }
        }
    }

    fn pair_request(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        req: ReqId,
        args: PairRequestArgs,
        fx: &mut Vec<DesktopEffect>,
    ) {
        let PairRequestArgs {
            id,
            name,
            commitment,
            token,
        } = args;
        if self.failed {
            self.err(fx, conn, req, Code::Busy);
            return;
        }
        if !matches!(self.slot, PairingSlot::Idle) || self.pending_trust_commit.is_some() {
            self.err(fx, conn, req, Code::Busy);
            return;
        }
        let Some(info) = self.connections.get(&conn) else {
            self.err(fx, conn, req, Code::Unauthorized);
            return;
        };
        if info.used_for_session {
            self.err(fx, conn, req, Code::Invalid);
            return;
        }
        let holds_or_acquiring = match &self.lease {
            LeaseState::Owned(session) => session.conn == conn,
            LeaseState::HandingOver {
                departing,
                pending_grant,
                ..
            } => {
                *departing == conn
                    || pending_grant
                        .as_ref()
                        .is_some_and(|grant| grant.conn == conn)
            }
            LeaseState::Free | LeaseState::Resetting { .. } => false,
        };
        if holds_or_acquiring {
            self.err(fx, conn, req, Code::Invalid);
            return;
        }
        let cert = info.cert.clone();
        let source = info.source;
        Self::prune(&mut self.rate_global, now, PAIRING_GLOBAL_WINDOW_MS);
        self.rate_by_source.retain(|_, bucket| {
            Self::prune(bucket, now, PAIRING_SOURCE_WINDOW_MS);
            !bucket.is_empty()
        });
        let source_len = self
            .rate_by_source
            .get(&source)
            .map(VecDeque::len)
            .unwrap_or(0);
        let bucket_full = self.rate_by_source.len() >= MAX_RATE_SOURCES
            && !self.rate_by_source.contains_key(&source);
        if self.rate_global.len() >= PAIRING_GLOBAL_LIMIT
            || source_len >= PAIRING_SOURCE_LIMIT
            || bucket_full
        {
            self.err(fx, conn, req, Code::Busy);
            return;
        }
        self.rate_global.push_back(now);
        self.rate_by_source
            .entry(source)
            .or_default()
            .push_back(now);
        let qr_bound = matches!((&token, &self.qr), (Some(token), Some(qr))
            if sas::constant_time_eq(token.as_str().as_bytes(), qr.token.as_str().as_bytes())
                && now.0 < qr.expires_at.0
                && qr.bound_to.is_none());
        if qr_bound && let Some(qr) = &mut self.qr {
            qr.bound_to = Some(conn);
        }
        let op = self.next_op();
        let pending = PairingPending {
            conn,
            id,
            name,
            cert,
            commitment,
            server_nonce: [0; 32],
            deadline: MonoMs(now.0.saturating_add(REVEAL_WINDOW_MS)),
            op,
        };
        self.slot = PairingSlot::AwaitingNonceGeneration { pending, req };
        fx.push(DesktopEffect::GenerateServerNonce { op });
    }

    fn server_nonce_generated(
        &mut self,
        now: MonoMs,
        op: OpId,
        nonce: [u8; 32],
        fx: &mut Vec<DesktopEffect>,
    ) {
        let matches_op = matches!(
            &self.slot,
            PairingSlot::AwaitingNonceGeneration { pending, .. } if pending.op == op
        );
        if !matches_op {
            return;
        }
        let PairingSlot::AwaitingNonceGeneration { mut pending, req } =
            std::mem::replace(&mut self.slot, PairingSlot::Idle)
        else {
            return;
        };
        if nonce == [0u8; 32] {
            self.slot = PairingSlot::AwaitingNonceGeneration { pending, req };
            self.abort_pairing(fx, Some(PairFinalOutcome::Cancelled));
            return;
        }
        pending.server_nonce = nonce;
        pending.deadline = MonoMs(now.0.saturating_add(REVEAL_WINDOW_MS));
        let conn = pending.conn;
        self.slot = PairingSlot::AwaitingReveal { pending, req };
        self.reply(fx, conn, req, ServerReply::PairNonce { nonce });
    }

    fn pair_reveal(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        req: ReqId,
        nonce: [u8; 32],
        fx: &mut Vec<DesktopEffect>,
    ) {
        let PairingSlot::AwaitingReveal { pending, .. } = &self.slot else {
            self.err(fx, conn, req, Code::Invalid);
            return;
        };
        if pending.conn != conn {
            self.err(fx, conn, req, Code::Invalid);
            return;
        }
        if !sas::commitment_matches(&pending.commitment, &nonce) {
            self.abort_pairing(fx, None);
            self.err(fx, conn, req, Code::Invalid);
            return;
        }
        let PairingSlot::AwaitingReveal { mut pending, .. } =
            std::mem::replace(&mut self.slot, PairingSlot::Idle)
        else {
            return;
        };
        let code = sas::verification_code(
            pending.cert.as_bytes(),
            self.desktop_cert.as_bytes(),
            &nonce,
            &pending.server_nonce,
        );
        pending.deadline = MonoMs(now.0.saturating_add(crate::wire::APPROVAL_WINDOW_MS));
        if self.trusted_mode || self.qr_valid_now(pending.conn) {
            let id = pending.id;
            self.slot = PairingSlot::AwaitingConfirm {
                pending,
                code,
                reveal_req: req,
            };
            self.reply(fx, conn, req, ServerReply::PairAwaitingConfirm { id });
        } else {
            let replaces = if self.trust.len() >= crate::trust::MAX_TRUSTED_PHONES {
                self.trust.least_recent().map(|peer| peer.fingerprint())
            } else {
                None
            };
            let op = pending.op;
            let name = pending.name.clone();
            let conn = pending.conn;
            self.slot = PairingSlot::AwaitingApproval {
                pending,
                code: code.clone(),
                reveal_req: req,
            };
            fx.push(DesktopEffect::RequestHumanApproval {
                op,
                conn,
                code: code.clone(),
                name,
                replaces,
            });
        }
    }
    fn human_approved(&mut self, now: MonoMs, op: OpId, fx: &mut Vec<DesktopEffect>) {
        let matches_op =
            matches!(&self.slot, PairingSlot::AwaitingApproval { pending, .. } if pending.op == op);
        if !matches_op {
            return;
        }
        let PairingSlot::AwaitingApproval {
            mut pending,
            code,
            reveal_req,
        } = std::mem::replace(&mut self.slot, PairingSlot::Idle)
        else {
            return;
        };
        let (conn, id) = (pending.conn, pending.id);
        pending.deadline = MonoMs(now.0.saturating_add(crate::wire::APPROVAL_WINDOW_MS));
        self.slot = PairingSlot::AwaitingConfirmHuman {
            pending,
            code,
            reveal_req,
        };
        self.reply(
            fx,
            conn,
            reveal_req,
            ServerReply::PairAwaitingConfirm { id },
        );
    }

    fn human_declined(&mut self, op: OpId, fx: &mut Vec<DesktopEffect>) {
        let matches_op = self.slot_pending().is_some_and(|pending| pending.op == op)
            && matches!(self.slot, PairingSlot::AwaitingApproval { .. });
        if !matches_op {
            return;
        }
        self.abort_pairing(fx, Some(PairFinalOutcome::Declined));
    }

    fn qr_valid_now(&self, conn: ConnId) -> bool {
        match &self.qr {
            Some(qr) => qr.bound_to == Some(conn),
            None => false,
        }
    }

    fn pair_confirm(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        req: ReqId,
        args: PairConfirmArgs,
        wall: UnixSecs,
        fx: &mut Vec<DesktopEffect>,
    ) {
        let PairConfirmArgs { id, accepted } = args;
        let (pending, human) = match &self.slot {
            PairingSlot::AwaitingConfirm { pending, .. } => (pending, false),
            PairingSlot::AwaitingConfirmHuman { pending, .. } => (pending, true),
            _ => {
                self.err(fx, conn, req, Code::Invalid);
                return;
            }
        };
        if pending.conn != conn || pending.id != id {
            self.err(fx, conn, req, Code::Invalid);
            return;
        }
        if !accepted {
            self.abort_pairing(fx, Some(PairFinalOutcome::Declined));
            return;
        }
        let auto = self.trusted_mode || self.qr_valid_now(conn);
        if !human && !auto {
            self.reply(
                fx,
                conn,
                req,
                ServerReply::PairFinal {
                    id,
                    outcome: PairFinalOutcome::Expired,
                },
            );
            self.abort_pairing(fx, None);
            fx.push(DesktopEffect::CloseConnection {
                conn,
                code: CloseCode::Ended,
            });
            self.connections.remove(&conn);
            self.peers.remove(&conn);
            return;
        }
        let (PairingSlot::AwaitingConfirm { pending, .. }
        | PairingSlot::AwaitingConfirmHuman { pending, .. }) =
            std::mem::replace(&mut self.slot, PairingSlot::Idle)
        else {
            return;
        };
        let replace = if self.trust.len() >= crate::trust::MAX_TRUSTED_PHONES
            && !self.trust.contains(&pending.cert)
        {
            self.trust
                .least_recent()
                .map(|peer| peer.certificate().clone())
        } else {
            None
        };
        match self
            .trust
            .approve(&pending.cert, &pending.name, wall, replace.as_ref())
        {
            Ok(next_trust) => {
                let op = pending.op;
                if let Some(qr) = &self.qr
                    && qr.bound_to == Some(pending.conn)
                {
                    self.qr = None;
                }
                fx.push(DesktopEffect::PersistTrust {
                    op,
                    trust: next_trust.clone(),
                });
                self.pending_trust_commit = Some(PendingTrustCommit {
                    op,
                    next_trust,
                    trust_gen: self.trust_gen,
                    deadline: MonoMs(now.0.saturating_add(PERSIST_TIMEOUT_MS)),
                    reply_target: Some((
                        pending.conn,
                        req,
                        pending.id,
                        pending.cert.clone(),
                        pending.name.clone(),
                    )),
                });
            }
            Err(_) => {
                if let Some(qr) = &mut self.qr
                    && qr.bound_to == Some(pending.conn)
                {
                    qr.bound_to = None;
                }
                self.reply(
                    fx,
                    pending.conn,
                    req,
                    ServerReply::PairFinal {
                        id: pending.id,
                        outcome: PairFinalOutcome::Full,
                    },
                );
            }
        }
    }

    fn trust_persisted(&mut self, op: OpId, result: Result<(), Code>, fx: &mut Vec<DesktopEffect>) {
        if self.pending_revoke_ops.contains(&op) {
            self.pending_revoke_ops.retain(|&pending| pending != op);
            if result.is_err() {
                self.storage_failed(fx);
            }
            return;
        }
        if matches!(&self.pending_trust_commit, Some(commit) if commit.op == op) {
            let commit = self
                .pending_trust_commit
                .take()
                .expect("pending trust commit matched above");
            if result.is_ok() && commit.trust_gen == self.trust_gen {
                let mut merged = commit.next_trust;
                for existing in self.trust.phones() {
                    let fp = existing.fingerprint();
                    if let Some(updated) = merged
                        .phones()
                        .iter()
                        .find(|phone| phone.fingerprint() == fp)
                        && existing.last_seen().0 > updated.last_seen().0
                        && let Some(next) = merged.set_last_seen(&fp, existing.last_seen())
                    {
                        merged = next;
                    }
                }
                self.trust = merged;
                self.trust_gen = self.trust_gen.saturating_add(1);
                if let Some((conn, req, id, cert, name)) = commit.reply_target
                    && self.connections.contains_key(&conn)
                {
                    self.peers.insert(
                        conn,
                        ConnectedPhone {
                            fingerprint: cert.fingerprint(),
                            name,
                            rtt_ms: 0,
                        },
                    );
                    self.reply(
                        fx,
                        conn,
                        req,
                        ServerReply::PairFinal {
                            id,
                            outcome: PairFinalOutcome::Committed,
                        },
                    );
                }
            } else if let Some((conn, req, id, _, _)) = commit.reply_target
                && self.connections.contains_key(&conn)
            {
                self.reply(
                    fx,
                    conn,
                    req,
                    ServerReply::PairFinal {
                        id,
                        outcome: PairFinalOutcome::Busy,
                    },
                );
            }
            return;
        }
        if let Some(touch) = self.pending_touch.clone()
            && touch.op == op
        {
            if result.is_ok() {
                self.touch_persisted(op, touch.fingerprint, touch.unix_secs);
            } else {
                self.pending_touch = None;
            }
        }
    }

    fn touch_persisted(&mut self, op: OpId, fingerprint: Fingerprint, unix_secs: UnixSecs) {
        let Some(touch) = &self.pending_touch else {
            return;
        };
        if touch.op != op || touch.fingerprint != fingerprint {
            return;
        }
        let touch = touch.clone();
        self.pending_touch = None;
        if touch.trust_gen != self.trust_gen {
            return;
        }
        if let Some(next) = self.trust.set_last_seen(&fingerprint, unix_secs) {
            self.trust = next;
        }
    }

    fn owner_check(&self, conn: ConnId, req: ReqId, fx: &mut Vec<DesktopEffect>) -> bool {
        if matches!(&self.lease, LeaseState::Owned(session) if session.conn == conn) {
            true
        } else {
            let ownership = self.ownership_for(conn);
            self.reply(fx, conn, req, ServerReply::Ownership(ownership));
            false
        }
    }

    fn start_stream(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        req: ReqId,
        stream: Stream,
        epoch: Epoch,
        fx: &mut Vec<DesktopEffect>,
    ) {
        if !self.owner_check(conn, req, fx) {
            return;
        }
        match stream {
            Stream::Mic => {
                let (mic_starting, mic_running, settings_busy, validate) = match &self.lease {
                    LeaseState::Owned(session) => (
                        matches!(
                            session.mic,
                            MicSessionState::StartingWorker { .. }
                                | MicSessionState::StartingStream { .. }
                        ),
                        matches!(session.mic, MicSessionState::Running { .. }),
                        matches!(
                            session.settings_op,
                            Some(
                                PendingSettingsOp::PreparingVoice { .. }
                                    | PendingSettingsOp::PersistingVoice { .. }
                            )
                        ),
                        session.session.validate_start(stream, epoch),
                    ),
                    _ => return,
                };
                if mic_starting || settings_busy {
                    self.err(fx, conn, req, Code::Busy);
                    return;
                }
                if let Err(code) = validate {
                    self.err(fx, conn, req, code);
                    return;
                }
                if !self.mic_available {
                    self.err(fx, conn, req, Code::RouteConflict);
                    return;
                }
                let op = self.next_op();
                let snapshot = self.settings.voice;
                let LeaseState::Owned(session) = &mut self.lease else {
                    return;
                };
                let replaced_worker = if mic_running {
                    session.mic_worker
                } else {
                    None
                };
                session.mic = MicSessionState::StartingWorker {
                    op,
                    req,
                    epoch,
                    voice_snapshot: snapshot,
                    deadline: MonoMs(now.0.saturating_add(WORKER_START_TIMEOUT_MS)),
                };
                session.mic_worker = Some(op);
                if let Some(old) = replaced_worker
                    && old != op
                {
                    fx.push(DesktopEffect::RetireVoiceWorker { op: old });
                }
                fx.push(DesktopEffect::SpawnVoiceWorker {
                    op,
                    voice: snapshot,
                    epoch,
                });
            }
            Stream::Playback => {
                let rolling_back = matches!(
                    &self.lease,
                    LeaseState::Owned(session)
                        if matches!(
                            session.settings_op,
                            Some(PendingSettingsOp::RollingBackRoute { .. })
                        )
                );
                if rolling_back {
                    self.err(fx, conn, req, Code::Busy);
                    return;
                }
                enum Gate {
                    Park { op: OpId },
                    Busy,
                    Free,
                }
                let (gate, validate) = match &self.lease {
                    LeaseState::Owned(session) => {
                        let route_op = match &session.settings_op {
                            Some(PendingSettingsOp::ApplyingRoute { op, .. })
                            | Some(PendingSettingsOp::OpeningRoute { op, .. }) => Some(*op),
                            _ => None,
                        };
                        let gate = match route_op {
                            Some(op) => match &session.playback {
                                PlaybackSessionState::Reopening {
                                    pending_start: Some(_),
                                    ..
                                }
                                | PlaybackSessionState::Starting { .. }
                                | PlaybackSessionState::Running { .. } => Gate::Busy,
                                _ => Gate::Park { op },
                            },
                            None => match &session.playback {
                                PlaybackSessionState::Starting { .. } => Gate::Busy,
                                _ => Gate::Free,
                            },
                        };
                        (gate, session.session.validate_start(stream, epoch))
                    }
                    _ => return,
                };
                if let Err(code) = validate {
                    self.err(fx, conn, req, code);
                    return;
                }
                match gate {
                    Gate::Park { op } => {
                        let LeaseState::Owned(session) = &mut self.lease else {
                            return;
                        };
                        match &mut session.playback {
                            PlaybackSessionState::Reopening { pending_start, .. } => {
                                *pending_start = Some((req, epoch));
                            }
                            _ => {
                                session.playback = PlaybackSessionState::Reopening {
                                    op,
                                    pending_start: Some((req, epoch)),
                                };
                            }
                        }
                    }
                    Gate::Busy => self.err(fx, conn, req, Code::Busy),
                    Gate::Free => {
                        let op = self.next_op();
                        let LeaseState::Owned(session) = &mut self.lease else {
                            return;
                        };
                        session.playback = PlaybackSessionState::Starting {
                            op,
                            req,
                            epoch,
                            deadline: MonoMs(now.0.saturating_add(STREAM_START_TIMEOUT_MS)),
                        };
                        fx.push(DesktopEffect::StartPlaybackStream { op, epoch });
                    }
                }
            }
        }
    }

    fn stop_stream(
        &mut self,
        conn: ConnId,
        req: ReqId,
        stream: Stream,
        fx: &mut Vec<DesktopEffect>,
    ) {
        if !self.owner_check(conn, req, fx) {
            return;
        }
        if let LeaseState::Owned(session) = &mut self.lease {
            match stream {
                Stream::Mic => {
                    session.abort_mic(fx, Some(Code::Busy));
                }
                Stream::Playback => {
                    session.abort_playback(fx, Some(Code::Busy));
                }
            }
        } else {
            return;
        }
        if matches!(stream, Stream::Mic) {
            self.reset_voice_runtime_and_push(fx);
        }
        let status = self.status_message();
        self.reply(fx, conn, req, status);
    }
    fn mic_worker_failed(&mut self, op: OpId, fx: &mut Vec<DesktopEffect>) {
        let mut push_status = false;
        let mut push_routes = false;
        let mut mic_stopped = false;
        {
            let LeaseState::Owned(session) = &mut self.lease else {
                return;
            };
            let starting_worker = matches!(&session.mic, MicSessionState::StartingWorker { op: cur, .. } if *cur == op);
            let prepares_voice = matches!(
                &session.settings_op,
                Some(
                    PendingSettingsOp::PreparingVoice { op: cur, .. }
                    | PendingSettingsOp::PersistingVoice { op: cur, .. }
                ) if *cur == op
            );
            if starting_worker {
                push_status = session.abort_mic(fx, Some(Code::Busy));
                mic_stopped = true;
            } else if prepares_voice {
                session.abort_settings_op(fx, Some(Code::Busy));
            } else if session.mic_worker == Some(op) {
                session.abort_mic(fx, Some(Code::Busy));
                mic_stopped = true;
                push_status = true;
                push_routes = true;
            }
        }
        if mic_stopped && self.reset_voice_runtime() {
            push_routes = true;
        }
        if push_status {
            self.push_status(fx);
        }
        if push_routes {
            self.push_routes(fx);
        }
    }
    fn mic_worker_ready(&mut self, now: MonoMs, op: OpId, fx: &mut Vec<DesktopEffect>) {
        enum Action {
            MicStartingStream {
                req: ReqId,
                epoch: Epoch,
            },
            VoicePersisting {
                req: ReqId,
                expected: Revision,
                voice: VoiceSettings,
            },
            Aborted {
                running_changed: bool,
            },
            Duplicate,
            Stale,
        }
        let live_route = self.settings.route.clone();
        let live_label = self.settings.label.clone();
        let saved_trusted = self.settings.saved_trusted;
        let check_updates = self.settings.check_updates;
        let action = {
            let LeaseState::Owned(session) = &mut self.lease else {
                fx.push(DesktopEffect::RetireVoiceWorker { op });
                return;
            };
            let starting_worker = match &session.mic {
                MicSessionState::StartingWorker {
                    op: mic_op,
                    req,
                    epoch,
                    ..
                } if *mic_op == op => Some((*req, *epoch)),
                _ => None,
            };
            let preparing_voice = matches!(
                &session.settings_op,
                Some(PendingSettingsOp::PreparingVoice { op: pending_op, .. })
                    if *pending_op == op
            );
            if let Some((req, epoch)) = starting_worker {
                match session.session.validate_start(Stream::Mic, epoch) {
                    Ok(()) => Action::MicStartingStream { req, epoch },
                    Err(code) => {
                        let running_changed = session.abort_mic(fx, Some(code));
                        Action::Aborted { running_changed }
                    }
                }
            } else if preparing_voice {
                if let Some(PendingSettingsOp::PreparingVoice {
                    req,
                    expected,
                    voice,
                    ..
                }) = session.settings_op.take()
                {
                    Action::VoicePersisting {
                        req,
                        expected,
                        voice,
                    }
                } else {
                    Action::Stale
                }
            } else if session.is_active_worker(op) {
                Action::Duplicate
            } else {
                Action::Stale
            }
        };
        match action {
            Action::MicStartingStream { req, epoch } => {
                let stream_op = self.next_op();
                let LeaseState::Owned(session) = &mut self.lease else {
                    fx.push(DesktopEffect::RetireVoiceWorker { op });
                    return;
                };
                session.mic = MicSessionState::StartingStream {
                    op: stream_op,
                    worker_op: op,
                    req,
                    epoch,
                    deadline: MonoMs(now.0.saturating_add(STREAM_START_TIMEOUT_MS)),
                };
                fx.push(DesktopEffect::StartMicStream {
                    op: stream_op,
                    worker_op: op,
                    epoch,
                });
            }
            Action::VoicePersisting {
                req,
                expected,
                voice,
            } => {
                let next_rev = Revision(expected.0.saturating_add(1));
                if let LeaseState::Owned(session) = &mut self.lease {
                    session.settings_op = Some(PendingSettingsOp::PersistingVoice {
                        op,
                        req,
                        expected,
                        voice,
                        next_rev,
                        needs_worker_swap: true,
                        deadline: MonoMs(now.0.saturating_add(SETTINGS_OP_TIMEOUT_MS)),
                    });
                }
                fx.push(DesktopEffect::PersistSettings {
                    op,
                    settings: PersistedSettings {
                        revision: next_rev,
                        route: live_route,
                        label: live_label,
                        voice,
                        saved_trusted,
                        check_updates,
                    },
                });
            }
            Action::Aborted { running_changed } => {
                self.reset_voice_runtime_and_push(fx);
                if running_changed {
                    self.push_status(fx);
                }
            }
            Action::Duplicate => {}
            Action::Stale => fx.push(DesktopEffect::RetireVoiceWorker { op }),
        }
    }

    fn mic_stream_started(
        &mut self,
        op: OpId,
        result: Result<(), Code>,
        fx: &mut Vec<DesktopEffect>,
    ) {
        enum Outcome {
            Running { conn: ConnId, req: ReqId },
            Failed { running_changed: bool },
        }
        let outcome = {
            let LeaseState::Owned(session) = &mut self.lease else {
                return;
            };
            let (cur_op, req, epoch) = match &session.mic {
                MicSessionState::StartingStream { op, req, epoch, .. } => (*op, *req, *epoch),
                _ => return,
            };
            if cur_op != op {
                return;
            }
            let conn = session.conn;
            let failure_code = match result {
                Ok(()) => match session.session.start(Stream::Mic, epoch) {
                    Ok(()) => {
                        session.mic = MicSessionState::Running { epoch };
                        None
                    }
                    Err(code) => Some(code),
                },
                Err(code) => Some(code),
            };
            match failure_code {
                None => Outcome::Running { conn, req },
                Some(code) => {
                    let running_changed = session.abort_mic(fx, Some(code));
                    Outcome::Failed { running_changed }
                }
            }
        };
        match outcome {
            Outcome::Running { conn, req } => {
                let status = self.status_message();
                self.reply(fx, conn, req, status);
            }
            Outcome::Failed { running_changed } => {
                self.reset_voice_runtime_and_push(fx);
                if running_changed {
                    self.push_status(fx);
                }
            }
        }
    }

    fn playback_stream_started(
        &mut self,
        op: OpId,
        result: Result<(), Code>,
        fx: &mut Vec<DesktopEffect>,
    ) {
        enum Outcome {
            Running { conn: ConnId, req: ReqId },
            Failed { running_changed: bool },
        }
        let outcome = {
            let LeaseState::Owned(session) = &mut self.lease else {
                return;
            };
            let (cur_op, req, epoch) = match &session.playback {
                PlaybackSessionState::Starting { op, req, epoch, .. } => (*op, *req, *epoch),
                _ => return,
            };
            if cur_op != op {
                return;
            }
            let conn = session.conn;
            let failure_code = match result {
                Ok(()) => match session.session.start(Stream::Playback, epoch) {
                    Ok(()) => {
                        session.playback = PlaybackSessionState::Running { epoch };
                        None
                    }
                    Err(code) => Some(code),
                },
                Err(code) => Some(code),
            };
            match failure_code {
                None => Outcome::Running { conn, req },
                Some(code) => {
                    let running_changed = session.abort_playback(fx, Some(code));
                    Outcome::Failed { running_changed }
                }
            }
        };
        match outcome {
            Outcome::Running { conn, req } => {
                let status = self.status_message();
                self.reply(fx, conn, req, status);
            }
            Outcome::Failed { running_changed } => {
                if running_changed {
                    self.push_status(fx);
                }
            }
        }
    }

    fn persisted_with_route(
        &self,
        route: crate::types::Route,
        revision: Revision,
    ) -> PersistedSettings {
        PersistedSettings {
            revision,
            route,
            ..self.settings.clone()
        }
    }

    fn try_commit_settings(&mut self, conn: ConnId, fx: &mut Vec<DesktopEffect>) {
        let snapshot = match &self.lease {
            LeaseState::Owned(session) => match &session.settings_op {
                Some(PendingSettingsOp::PersistingVoice {
                    op,
                    req,
                    voice,
                    next_rev,
                    needs_worker_swap,
                    ..
                }) => Some((*op, *req, *voice, *next_rev, *needs_worker_swap)),
                _ => None,
            },
            _ => None,
        };
        let Some((op, req, voice, next_rev, needs_worker_swap)) = snapshot else {
            return;
        };
        enum Handoff {
            Swap { old: Option<OpId> },
            RetireNew,
            Configure { op: OpId },
            Nothing,
        }
        let handoff = {
            let LeaseState::Owned(session) = &mut self.lease else {
                return;
            };
            session.settings_op = None;
            session.session.adopt_revision(next_rev);
            let active = matches!(
                session.mic,
                MicSessionState::Running { .. } | MicSessionState::StartingStream { .. }
            );
            if needs_worker_swap {
                match &mut session.mic {
                    MicSessionState::Running { .. } => {
                        let old = session.mic_worker.replace(op);
                        Handoff::Swap { old }
                    }
                    MicSessionState::StartingStream { worker_op, .. } => {
                        let old = session.mic_worker.replace(op);
                        *worker_op = op;
                        Handoff::Swap { old }
                    }
                    _ => Handoff::RetireNew,
                }
            } else if active && let Some(active_op) = session.mic_worker {
                Handoff::Configure { op: active_op }
            } else {
                Handoff::Nothing
            }
        };
        self.settings.voice = voice;
        self.settings.revision = next_rev;
        let status = self.status_message();
        self.reply(fx, conn, req, status);
        let routes = self.routes_snapshot();
        fx.push(DesktopEffect::Send {
            conn,
            record: ServerRecord::Push {
                message: ServerPush::DesktopRoutes(routes),
            },
        });
        match handoff {
            Handoff::Swap { old } => {
                fx.push(DesktopEffect::SwapVoiceWorker { op });
                if let Some(old_op) = old
                    && old_op != op
                {
                    fx.push(DesktopEffect::RetireVoiceWorker { op: old_op });
                }
            }
            Handoff::RetireNew => fx.push(DesktopEffect::RetireVoiceWorker { op }),
            Handoff::Configure { op: active_op } => {
                fx.push(DesktopEffect::ConfigureVoiceWorker {
                    op: active_op,
                    voice,
                });
            }
            Handoff::Nothing => {}
        }
    }
    fn apply_voice(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        req: ReqId,
        expected: Revision,
        voice: VoiceSettings,
        fx: &mut Vec<DesktopEffect>,
    ) {
        if !self.owner_check(conn, req, fx) {
            return;
        }
        if expected != self.revision() {
            self.err(fx, conn, req, Code::RevisionConflict);
            return;
        }
        let LeaseState::Owned(session) = &self.lease else {
            return;
        };
        if matches!(
            session.mic,
            MicSessionState::StartingWorker { .. } | MicSessionState::StartingStream { .. }
        ) || session.settings_op.is_some()
        {
            self.err(fx, conn, req, Code::Busy);
            return;
        }
        if !self
            .suppression_algorithms
            .as_slice()
            .contains(&voice.suppression)
        {
            self.err(fx, conn, req, Code::Unsupported);
            return;
        }
        let needs_rebuild = self.settings.voice.suppression != voice.suppression;
        let op = self.next_op();
        if needs_rebuild {
            let LeaseState::Owned(session) = &mut self.lease else {
                return;
            };
            session.settings_op = Some(PendingSettingsOp::PreparingVoice {
                op,
                req,
                expected,
                voice,
                deadline: MonoMs(now.0.saturating_add(WORKER_START_TIMEOUT_MS)),
            });
            fx.push(DesktopEffect::PrepareVoiceWorker { op, voice });
            return;
        }
        let next_rev = Revision(expected.0.saturating_add(1));
        let next_settings = PersistedSettings {
            revision: next_rev,
            voice,
            ..self.settings.clone()
        };
        let LeaseState::Owned(session) = &mut self.lease else {
            return;
        };
        session.settings_op = Some(PendingSettingsOp::PersistingVoice {
            op,
            req,
            expected,
            voice,
            next_rev,
            needs_worker_swap: false,
            deadline: MonoMs(now.0.saturating_add(SETTINGS_OP_TIMEOUT_MS)),
        });
        fx.push(DesktopEffect::PersistSettings {
            op,
            settings: next_settings,
        });
    }

    fn apply_route(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        req: ReqId,
        expected: Revision,
        route: crate::types::Route,
        fx: &mut Vec<DesktopEffect>,
    ) {
        if !self.owner_check(conn, req, fx) {
            return;
        }
        let LeaseState::Owned(session) = &self.lease else {
            return;
        };
        if session.settings_op.is_some() {
            self.err(fx, conn, req, Code::Busy);
            return;
        }
        if expected != self.revision() {
            self.err(fx, conn, req, Code::RevisionConflict);
            return;
        }
        let op = self.next_op();
        let next_rev = Revision(expected.0.saturating_add(1));
        let settings = self.persisted_with_route(route.clone(), next_rev);
        let LeaseState::Owned(session) = &mut self.lease else {
            return;
        };
        session.settings_op = Some(PendingSettingsOp::ApplyingRoute {
            op,
            req,
            expected,
            route,
            next_rev,
            deadline: MonoMs(now.0.saturating_add(SETTINGS_OP_TIMEOUT_MS)),
        });
        fx.push(DesktopEffect::PersistSettings { op, settings });
    }

    fn settings_persisted(
        &mut self,
        now: MonoMs,
        op: OpId,
        result: Result<(), Code>,
        fx: &mut Vec<DesktopEffect>,
    ) {
        enum Snapshot {
            Route {
                req: ReqId,
                route: crate::types::Route,
                next_rev: Revision,
            },
            RollingBack {
                req: ReqId,
            },
            Voice,
            Preparing,
            None,
        }
        let snapshot = match &self.lease {
            LeaseState::Owned(session) => match &session.settings_op {
                Some(PendingSettingsOp::ApplyingRoute {
                    op: pending_op,
                    req,
                    route,
                    next_rev,
                    ..
                }) if *pending_op == op => Snapshot::Route {
                    req: *req,
                    route: route.clone(),
                    next_rev: *next_rev,
                },
                Some(PendingSettingsOp::PersistingVoice { op: pending_op, .. })
                    if *pending_op == op =>
                {
                    Snapshot::Voice
                }
                Some(PendingSettingsOp::RollingBackRoute {
                    op: pending_op,
                    req,
                    ..
                }) if *pending_op == op => Snapshot::RollingBack { req: *req },
                Some(PendingSettingsOp::PreparingVoice { op: pending_op, .. })
                    if *pending_op == op =>
                {
                    Snapshot::Preparing
                }
                _ => Snapshot::None,
            },
            _ => return,
        };
        let conn = match &self.lease {
            LeaseState::Owned(session) => session.conn,
            _ => return,
        };
        match snapshot {
            Snapshot::Route {
                req,
                route,
                next_rev,
            } => match result {
                Ok(()) => {
                    {
                        let LeaseState::Owned(session) = &mut self.lease else {
                            return;
                        };
                        session.settings_op = Some(PendingSettingsOp::OpeningRoute {
                            op,
                            req,
                            route: route.clone(),
                            next_rev,
                            deadline: MonoMs(now.0.saturating_add(SETTINGS_OP_TIMEOUT_MS)),
                        });
                    }
                    fx.push(DesktopEffect::OpenRoute { op, route });
                }
                Err(code) => {
                    if let LeaseState::Owned(session) = &mut self.lease {
                        session.abort_settings_op(fx, Some(code));
                    }
                }
            },
            Snapshot::RollingBack { req } => {
                if let LeaseState::Owned(session) = &mut self.lease {
                    session.settings_op = None;
                }
                self.err(fx, conn, req, Code::RouteConflict);
                self.push_routes(fx);
                if result.is_err() {
                    self.storage_failed(fx);
                }
            }
            Snapshot::Voice => match result {
                Ok(()) => {
                    self.try_commit_settings(conn, fx);
                }
                Err(code) => {
                    if let LeaseState::Owned(session) = &mut self.lease {
                        session.abort_settings_op(fx, Some(code));
                    }
                }
            },
            Snapshot::Preparing => {}
            Snapshot::None => {}
        }
    }
    fn route_opened(
        &mut self,
        now: MonoMs,
        op: OpId,
        result: Result<(), Code>,
        fx: &mut Vec<DesktopEffect>,
    ) {
        enum Snapshot {
            Opened {
                req: ReqId,
                route: crate::types::Route,
                next_rev: Revision,
            },
            None,
        }
        let snapshot = match &self.lease {
            LeaseState::Owned(session) => match &session.settings_op {
                Some(PendingSettingsOp::OpeningRoute {
                    op: pending_op,
                    req,
                    route,
                    next_rev,
                    ..
                }) if *pending_op == op => Snapshot::Opened {
                    req: *req,
                    route: route.clone(),
                    next_rev: *next_rev,
                },
                _ => Snapshot::None,
            },
            _ => return,
        };
        let Snapshot::Opened {
            req,
            route,
            next_rev,
        } = snapshot
        else {
            return;
        };
        let conn = match &self.lease {
            LeaseState::Owned(session) => session.conn,
            _ => return,
        };
        match result {
            Ok(()) => {
                {
                    let LeaseState::Owned(session) = &mut self.lease else {
                        return;
                    };
                    session.settings_op = None;
                    session.session.adopt_revision(next_rev);
                }
                self.settings.route = route;
                self.settings.revision = next_rev;
                self.complete_playback_reopen(now, fx);
                let status = self.status_message();
                self.reply(fx, conn, req, status);
                let routes = self.routes_snapshot();
                fx.push(DesktopEffect::Send {
                    conn,
                    record: ServerRecord::Push {
                        message: ServerPush::DesktopRoutes(routes),
                    },
                });
            }
            Err(_) => {
                self.begin_route_rollback(now, fx, req);
            }
        }
    }
    fn complete_playback_reopen(&mut self, now: MonoMs, fx: &mut Vec<DesktopEffect>) {
        enum Outcome {
            None,
            ClearPending,
            Start { req: ReqId, epoch: Epoch },
            Invalid { code: Code },
        }
        let outcome = {
            let LeaseState::Owned(session) = &self.lease else {
                return;
            };
            match &session.playback {
                PlaybackSessionState::Reopening {
                    pending_start: Some((req, epoch)),
                    ..
                } => {
                    let (req, epoch) = (*req, *epoch);
                    match session.session.validate_start(Stream::Playback, epoch) {
                        Ok(()) => Outcome::Start { req, epoch },
                        Err(code) => Outcome::Invalid { code },
                    }
                }
                PlaybackSessionState::Reopening {
                    pending_start: None,
                    ..
                } => Outcome::ClearPending,
                _ => Outcome::None,
            }
        };
        match outcome {
            Outcome::Start { req, epoch } => {
                let op = self.next_op();
                if let LeaseState::Owned(session) = &mut self.lease {
                    session.playback = PlaybackSessionState::Starting {
                        op,
                        req,
                        epoch,
                        deadline: MonoMs(now.0.saturating_add(STREAM_START_TIMEOUT_MS)),
                    };
                }
                fx.push(DesktopEffect::StartPlaybackStream { op, epoch });
            }
            Outcome::Invalid { code } => {
                if let LeaseState::Owned(session) = &mut self.lease {
                    session.abort_playback(fx, Some(code));
                }
            }
            Outcome::ClearPending => {
                if let LeaseState::Owned(session) = &mut self.lease {
                    session.abort_playback(fx, None);
                }
            }
            Outcome::None => {}
        }
    }

    fn begin_route_rollback(&mut self, now: MonoMs, fx: &mut Vec<DesktopEffect>, req: ReqId) {
        if !matches!(&self.lease, LeaseState::Owned(_)) {
            return;
        }
        let rollback_op = self.next_op();
        let settings = self.persisted();
        let LeaseState::Owned(session) = &mut self.lease else {
            return;
        };
        if matches!(session.playback, PlaybackSessionState::Reopening { .. }) {
            let prev_playback =
                std::mem::replace(&mut session.playback, PlaybackSessionState::Stopped);
            if let PlaybackSessionState::Reopening {
                pending_start: Some((pending_req, _)),
                ..
            } = prev_playback
            {
                session.reply_error(fx, pending_req, Code::RouteConflict);
            }
        }
        session.settings_op = Some(PendingSettingsOp::RollingBackRoute {
            op: rollback_op,
            req,
            deadline: MonoMs(now.0.saturating_add(SETTINGS_OP_TIMEOUT_MS)),
        });
        fx.push(DesktopEffect::PersistSettings {
            op: rollback_op,
            settings,
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{EndpointList, Suppression, SuppressionList};

    fn cert(bytes: &[u8]) -> CertDer {
        CertDer::new(bytes.to_vec()).expect("test cert")
    }

    #[test]
    fn mic_availability_change_pushes_updated_routes() {
        let desktop_cert = cert(&[9]);
        let phone_a = cert(&[1]);
        let phone_b = cert(&[2]);
        let mut trust = TrustStore::new();
        for (phone_cert, name) in [(&phone_a, "Phone A"), (&phone_b, "Phone B")] {
            trust = trust
                .approve(
                    phone_cert,
                    &DisplayName::new(name).expect("test name"),
                    UnixSecs(0),
                    None,
                )
                .expect("approve test phone");
        }
        let config = DesktopConfig {
            desktop_cert,
            trusted_mode: false,
            mic_available: true,
            voice_runtime: VoiceRuntime::Off,
            platform: PlatformText::new("Linux").expect("platform"),
            name: EndpointText::new("Test PC").expect("name"),
            endpoints: EndpointList::new(Vec::new()).expect("endpoints"),
            suppression_algorithms: SuppressionList::new(vec![Suppression::None])
                .expect("suppression list"),
            persisted: PersistedSettings::default(),
        };
        let mut core = DesktopCore::new(config, trust);
        let now = MonoMs(0);
        let wall = UnixSecs(0);
        let (conn_a, conn_b) = (ConnId(1), ConnId(2));
        for (conn, phone_cert) in [(conn_a, &phone_a), (conn_b, &phone_b)] {
            let fx = core.handle(
                now,
                wall,
                DesktopEvent::ConnectionOpened {
                    conn,
                    cert: phone_cert.clone(),
                    source: PeerSourceId(1),
                },
            );
            assert!(fx.is_empty());
            core.handle(now, wall, DesktopEvent::ConnectionAuthenticated { conn });
        }
        let fx = core.handle(
            now,
            wall,
            DesktopEvent::WireIn {
                conn: conn_a,
                record: ClientRecord::new(
                    ReqId::new(1).expect("req id"),
                    ClientMessage::Acquire {
                        expected_generation: None,
                    },
                ),
            },
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::AcquireAudioHardware { .. })),
            "phone A owns the lease: {fx:?}"
        );

        let fx = core.handle(now, wall, DesktopEvent::MicAvailabilityChanged(false));
        let pushed: Vec<ConnId> = fx
            .iter()
            .filter_map(|effect| match effect {
                DesktopEffect::Send {
                    conn,
                    record:
                        ServerRecord::Push {
                            message: ServerPush::DesktopRoutes(routes),
                        },
                } if routes.mic_available == Some(false) => Some(*conn),
                _ => None,
            })
            .collect();
        assert_eq!(
            pushed,
            vec![conn_a, conn_b],
            "every connected phone is pushed"
        );
    }

    #[test]
    fn authenticated_phone_receives_initial_desktop_routes_with_unavailable_mic() {
        let desktop_cert = cert(&[9]);
        let phone_cert = cert(&[1]);
        let mut trust = TrustStore::new();
        trust = trust
            .approve(
                &phone_cert,
                &DisplayName::new("Phone A").expect("name"),
                UnixSecs(0),
                None,
            )
            .expect("approve");
        let config = DesktopConfig {
            desktop_cert,
            trusted_mode: false,
            mic_available: false,
            voice_runtime: VoiceRuntime::Off,
            platform: PlatformText::new("Linux").expect("platform"),
            name: EndpointText::new("Test PC").expect("name"),
            endpoints: EndpointList::new(Vec::new()).expect("endpoints"),
            suppression_algorithms: SuppressionList::new(vec![Suppression::None])
                .expect("suppression list"),
            persisted: PersistedSettings::default(),
        };
        let mut core = DesktopCore::new(config, trust);
        let conn = ConnId(1);
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::ConnectionOpened {
                conn,
                cert: phone_cert,
                source: PeerSourceId(1),
            },
        );
        assert!(fx.is_empty());
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::ConnectionAuthenticated { conn },
        );
        let routes = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::Send {
                    conn: target,
                    record:
                        ServerRecord::Push {
                            message: ServerPush::DesktopRoutes(routes),
                        },
                } if *target == conn => Some(routes.clone()),
                _ => None,
            })
            .expect("initial DesktopRoutes push on authentication");
        assert_eq!(routes.mic_available, Some(false));
        assert_eq!(
            routes.effective,
            Some(crate::types::Route::Mirror { name: None })
        );
        assert_eq!(routes.revision, Revision(0));
    }

    #[test]
    fn handover_expiry_resets_until_hardware_released() {
        let desktop_cert = cert(&[9]);
        let phone_cert = cert(&[1]);
        let mut trust = TrustStore::new();
        trust = trust
            .approve(
                &phone_cert,
                &DisplayName::new("Phone A").expect("name"),
                UnixSecs(0),
                None,
            )
            .expect("approve");
        let config = DesktopConfig {
            desktop_cert,
            trusted_mode: false,
            mic_available: true,
            voice_runtime: VoiceRuntime::Off,
            platform: PlatformText::new("Linux").expect("platform"),
            name: EndpointText::new("Test PC").expect("name"),
            endpoints: EndpointList::new(Vec::new()).expect("endpoints"),
            suppression_algorithms: SuppressionList::new(vec![Suppression::None])
                .expect("suppression list"),
            persisted: PersistedSettings::default(),
        };
        let mut core = DesktopCore::new(config, trust);
        let wall = UnixSecs(0);
        let conn = ConnId(1);
        core.handle(
            MonoMs(0),
            wall,
            DesktopEvent::ConnectionOpened {
                conn,
                cert: phone_cert,
                source: PeerSourceId(1),
            },
        );
        core.handle(
            MonoMs(0),
            wall,
            DesktopEvent::ConnectionAuthenticated { conn },
        );
        let req = |n: u32| ReqId::new(n).expect("req id");
        let acquire_effects = core.handle(
            MonoMs(0),
            wall,
            DesktopEvent::WireIn {
                conn,
                record: ClientRecord::new(
                    req(1),
                    ClientMessage::Acquire {
                        expected_generation: None,
                    },
                ),
            },
        );
        let session_op = acquire_effects
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::AcquireAudioHardware { session_op } => Some(*session_op),
                _ => None,
            })
            .expect("acquire hardware");
        let release_effects = core.handle(
            MonoMs(0),
            wall,
            DesktopEvent::WireIn {
                conn,
                record: ClientRecord::new(req(2), ClientMessage::Release {}),
            },
        );
        assert!(
            release_effects
                .iter()
                .any(|effect| matches!(effect, DesktopEffect::ReleaseAudioHardware { session_op: op } if *op == session_op))
        );
        assert!(matches!(core.lease, LeaseState::HandingOver { .. }));

        let reset_effects = core.handle(
            MonoMs(HANDOVER_TIMEOUT_MS + 1),
            wall,
            DesktopEvent::DeadlineReached,
        );
        assert!(
            reset_effects.iter().any(|effect| matches!(
                effect,
                DesktopEffect::ForceResetAudioHardware { session_op: op } if *op == session_op
            )),
            "handover timeout force-resets hardware: {reset_effects:?}"
        );
        assert!(
            matches!(core.lease, LeaseState::Resetting { departing_op } if departing_op == session_op)
        );

        let fx = core.handle(
            MonoMs(HANDOVER_TIMEOUT_MS + 2),
            wall,
            DesktopEvent::WireIn {
                conn,
                record: ClientRecord::new(
                    req(3),
                    ClientMessage::Acquire {
                        expected_generation: None,
                    },
                ),
            },
        );
        assert!(
            fx.iter().any(|effect| matches!(
                effect,
                DesktopEffect::Send {
                    record: ServerRecord::Reply {
                        id,
                        message: ServerReply::Error { code: Code::Busy }
                    },
                    ..
                } if *id == req(3)
            )),
            "Acquire must be Busy while Resetting: {fx:?}"
        );
        assert!(matches!(core.lease, LeaseState::Resetting { .. }));

        let fx = core.handle(
            MonoMs(HANDOVER_TIMEOUT_MS + 3),
            wall,
            DesktopEvent::AudioHardwareReleased { session_op },
        );
        assert!(fx.is_empty());
        assert!(matches!(core.lease, LeaseState::Free));
        let fx = core.handle(
            MonoMs(HANDOVER_TIMEOUT_MS + 4),
            wall,
            DesktopEvent::WireIn {
                conn,
                record: ClientRecord::new(
                    req(4),
                    ClientMessage::Acquire {
                        expected_generation: None,
                    },
                ),
            },
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::AcquireAudioHardware { .. }))
        );
        assert_eq!(core.snapshot().lease_owner, Some(conn));
    }

    fn test_req(n: u32) -> ReqId {
        ReqId::new(n).expect("req id")
    }

    fn test_core(mic_available: bool) -> (DesktopCore, ConnId, OpId) {
        let desktop_cert = cert(&[9]);
        let phone_cert = cert(&[1]);
        let mut trust = TrustStore::new();
        trust = trust
            .approve(
                &phone_cert,
                &DisplayName::new("Phone A").expect("name"),
                UnixSecs(0),
                None,
            )
            .expect("approve");
        let config = DesktopConfig {
            desktop_cert,
            trusted_mode: false,
            mic_available,
            voice_runtime: VoiceRuntime::Off,
            platform: PlatformText::new("Linux").expect("platform"),
            name: EndpointText::new("Test PC").expect("name"),
            endpoints: EndpointList::new(Vec::new()).expect("endpoints"),
            suppression_algorithms: SuppressionList::new(vec![
                Suppression::None,
                Suppression::Rnnoise,
            ])
            .expect("suppression list"),
            persisted: PersistedSettings::default(),
        };
        let mut core = DesktopCore::new(config, trust);
        let wall = UnixSecs(0);
        let conn = ConnId(1);
        core.handle(
            MonoMs(0),
            wall,
            DesktopEvent::ConnectionOpened {
                conn,
                cert: phone_cert,
                source: PeerSourceId(1),
            },
        );
        core.handle(
            MonoMs(0),
            wall,
            DesktopEvent::ConnectionAuthenticated { conn },
        );
        let fx = core.handle(
            MonoMs(0),
            wall,
            DesktopEvent::WireIn {
                conn,
                record: ClientRecord::new(
                    test_req(1),
                    ClientMessage::Acquire {
                        expected_generation: None,
                    },
                ),
            },
        );
        let session_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::AcquireAudioHardware { session_op } => Some(*session_op),
                _ => None,
            })
            .expect("acquire hardware");
        (core, conn, session_op)
    }

    fn wire(
        core: &mut DesktopCore,
        conn: ConnId,
        id: u32,
        msg: ClientMessage,
    ) -> Vec<DesktopEffect> {
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::WireIn {
                conn,
                record: ClientRecord::new(test_req(id), msg),
            },
        )
    }

    fn error_replies(fx: &[DesktopEffect]) -> Vec<(ReqId, Code)> {
        fx.iter()
            .filter_map(|effect| match effect {
                DesktopEffect::Send {
                    record:
                        ServerRecord::Reply {
                            id,
                            message: ServerReply::Error { code },
                        },
                    ..
                } => Some((*id, *code)),
                _ => None,
            })
            .collect()
    }

    fn status_replies(fx: &[DesktopEffect]) -> Vec<ReqId> {
        fx.iter()
            .filter_map(|effect| match effect {
                DesktopEffect::Send {
                    record:
                        ServerRecord::Reply {
                            id,
                            message: ServerReply::Status { .. },
                        },
                    ..
                } => Some(*id),
                _ => None,
            })
            .collect()
    }

    fn start_mic_running(core: &mut DesktopCore, conn: ConnId, id: u32, epoch: Epoch) -> OpId {
        let fx = wire(
            core,
            conn,
            id,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch,
            },
        );
        let worker_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("spawn worker");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: worker_op },
        );
        let stream_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::StartMicStream { op, .. } => Some(*op),
                _ => None,
            })
            .expect("start mic stream");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicStreamStarted {
                op: stream_op,
                result: Ok(()),
            },
        );
        assert!(status_replies(&fx).contains(&test_req(id)));
        worker_op
    }

    fn start_playback_running(core: &mut DesktopCore, conn: ConnId, id: u32, epoch: Epoch) {
        let fx = wire(
            core,
            conn,
            id,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch,
            },
        );
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::StartPlaybackStream { op, .. } => Some(*op),
                _ => None,
            })
            .expect("start playback stream");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::PlaybackStreamStarted { op, result: Ok(()) },
        );
        assert!(status_replies(&fx).contains(&test_req(id)));
    }

    #[test]
    fn playback_start_waits_for_stream_ack_and_failure_rolls_back() {
        let (mut core, conn, _) = test_core(true);
        let epoch1 = Epoch::new(1).expect("epoch");
        let fx = wire(
            &mut core,
            conn,
            10,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch: epoch1,
            },
        );
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::StartPlaybackStream { op, epoch } if *epoch == epoch1 => Some(*op),
                _ => None,
            })
            .expect("start playback emitted");
        assert!(
            status_replies(&fx).is_empty(),
            "start must not reply before ack: {fx:?}"
        );
        assert_eq!(core.snapshot().running.playback, None);
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::PlaybackStreamStarted { op, result: Ok(()) },
        );
        assert!(status_replies(&fx).contains(&test_req(10)));
        assert_eq!(core.snapshot().running.playback, Some(epoch1));

        let fx = wire(
            &mut core,
            conn,
            11,
            ClientMessage::Stop {
                stream: Stream::Playback,
            },
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream))
        );
        assert_eq!(core.snapshot().running.playback, None);

        let epoch2 = Epoch::new(2).expect("epoch");
        let fx = wire(
            &mut core,
            conn,
            12,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch: epoch2,
            },
        );
        let op2 = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::StartPlaybackStream { op, epoch } if *epoch == epoch2 => Some(*op),
                _ => None,
            })
            .expect("restart emitted");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::PlaybackStreamStarted {
                op: op2,
                result: Err(Code::RouteConflict),
            },
        );
        assert_eq!(
            error_replies(&fx),
            vec![(test_req(12), Code::RouteConflict)]
        );
        assert_eq!(core.snapshot().running.playback, None);
    }

    #[test]
    fn mic_start_handshake_retires_worker_on_stream_failure() {
        let (mut core, conn, _) = test_core(true);
        let epoch1 = Epoch::new(1).expect("epoch");
        let fx = wire(
            &mut core,
            conn,
            20,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch: epoch1,
            },
        );
        let worker_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("spawn worker");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: worker_op },
        );
        let stream_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::StartMicStream { op, epoch, .. } if *epoch == epoch1 => Some(*op),
                _ => None,
            })
            .expect("start mic stream");
        assert!(status_replies(&fx).is_empty());
        assert_eq!(core.snapshot().running.mic, None);
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicStreamStarted {
                op: stream_op,
                result: Err(Code::Busy),
            },
        );
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::RetireVoiceWorker { op } if *op == worker_op)
        ));
        assert_eq!(error_replies(&fx), vec![(test_req(20), Code::Busy)]);
        assert_eq!(core.snapshot().running.mic, None);
    }

    #[test]
    fn stop_during_stream_phases_cancels_and_cleans_up() {
        let epoch = Epoch::new(1).expect("epoch");

        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            30,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch,
            },
        );
        let worker_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("spawn worker");
        let fx = wire(
            &mut core,
            conn,
            31,
            ClientMessage::Stop {
                stream: Stream::Mic,
            },
        );
        assert_eq!(error_replies(&fx), vec![(test_req(30), Code::Busy)]);
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::RetireVoiceWorker { op } if *op == worker_op)
        ));
        assert!(status_replies(&fx).contains(&test_req(31)));
        assert_eq!(core.snapshot().running.mic, None);

        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            32,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch,
            },
        );
        let worker_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("spawn worker");
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: worker_op },
        );
        let fx = wire(
            &mut core,
            conn,
            33,
            ClientMessage::Stop {
                stream: Stream::Mic,
            },
        );
        assert_eq!(error_replies(&fx), vec![(test_req(32), Code::Busy)]);
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopMicStream))
        );
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::RetireVoiceWorker { op } if *op == worker_op)
        ));
        assert!(status_replies(&fx).contains(&test_req(33)));

        let (mut core, conn, _) = test_core(true);
        wire(
            &mut core,
            conn,
            34,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch,
            },
        );
        let fx = wire(
            &mut core,
            conn,
            35,
            ClientMessage::Stop {
                stream: Stream::Playback,
            },
        );
        assert_eq!(error_replies(&fx), vec![(test_req(34), Code::Busy)]);
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream))
        );
        assert!(status_replies(&fx).contains(&test_req(35)));
    }

    #[test]
    fn stream_faulted_stops_exact_stream_and_pushes() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, _) = test_core(true);
        let worker_op = start_mic_running(&mut core, conn, 40, epoch);
        start_playback_running(&mut core, conn, 41, epoch);
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::StreamFaulted {
                stream: Stream::Mic,
            },
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopMicStream))
        );
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream))
        );
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::RetireVoiceWorker { op } if *op == worker_op)
        ));
        let snap = core.snapshot();
        assert_eq!(snap.running.mic, None);
        assert_eq!(snap.running.playback, Some(epoch));
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::StreamFaulted {
                stream: Stream::Playback,
            },
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream))
        );
        assert!(!fx.iter().any(|effect| matches!(
            effect,
            DesktopEffect::Send {
                record: ServerRecord::Reply { .. },
                ..
            }
        )));
        assert_eq!(core.snapshot().running.playback, None);
    }

    #[test]
    fn audio_pump_failed_closes_owner_and_recovers_after_release() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, session_op) = test_core(true);
        let worker_op = start_mic_running(&mut core, conn, 50, epoch);

        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::AudioPumpFailed {
                session_op: OpId(session_op.0 + 99),
            },
        );
        assert!(fx.is_empty(), "stale pump failure ignored: {fx:?}");
        assert!(matches!(core.lease, LeaseState::Owned(_)));

        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::AudioPumpFailed { session_op },
        );
        assert!(
            fx.iter().any(|effect| matches!(
                effect,
                DesktopEffect::CloseConnection {
                    conn: c,
                    code: CloseCode::Failed
                } if *c == conn
            )),
            "owner closed Failed: {fx:?}"
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::ReleaseAudioHardware { session_op: op } if *op == session_op))
        );
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::RetireVoiceWorker { op } if *op == worker_op)
        ));
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopMicStream))
        );
        assert!(
            matches!(core.lease, LeaseState::Resetting { departing_op } if departing_op == session_op)
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::AudioHardwareReleased { session_op },
        );
        assert!(fx.is_empty());
        assert!(matches!(core.lease, LeaseState::Free));
    }

    #[test]
    fn swap_voice_worker_retires_previous_worker_after_swap() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, _) = test_core(true);
        let old_worker = start_mic_running(&mut core, conn, 60, epoch);
        let fx = wire(
            &mut core,
            conn,
            61,
            ClientMessage::ApplyVoice {
                expected_revision: Revision(0),
                voice: VoiceSettings {
                    suppression: Suppression::Rnnoise,
                    ..Default::default()
                },
            },
        );
        let new_worker = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PrepareVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("prepare worker");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: new_worker },
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::PersistSettings { op, .. } if *op == new_worker))
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: new_worker,
                result: Ok(()),
            },
        );
        let swap = fx
            .iter()
            .position(|effect| matches!(effect, DesktopEffect::SwapVoiceWorker { op } if *op == new_worker))
            .expect("swap emitted");
        let retire = fx
            .iter()
            .position(|effect| matches!(effect, DesktopEffect::RetireVoiceWorker { op } if *op == old_worker))
            .expect("old worker retired");
        assert!(swap < retire, "swap must precede retire: {fx:?}");
        assert!(status_replies(&fx).contains(&test_req(61)));
    }

    #[test]
    fn sweep_expires_every_async_phase() {
        let epoch = Epoch::new(1).expect("epoch");

        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            70,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch,
            },
        );
        let worker_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("spawn worker");
        assert_eq!(core.next_deadline(), Some(MonoMs(WORKER_START_TIMEOUT_MS)));
        let fx = core.handle(
            MonoMs(WORKER_START_TIMEOUT_MS),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert_eq!(error_replies(&fx), vec![(test_req(70), Code::Busy)]);
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::RetireVoiceWorker { op } if *op == worker_op)
        ));
        assert_eq!(core.snapshot().running.mic, None);

        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            71,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch,
            },
        );
        let worker_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("spawn worker");
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: worker_op },
        );
        assert_eq!(core.next_deadline(), Some(MonoMs(STREAM_START_TIMEOUT_MS)));
        let fx = core.handle(
            MonoMs(STREAM_START_TIMEOUT_MS),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert_eq!(error_replies(&fx), vec![(test_req(71), Code::Busy)]);
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopMicStream))
        );
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::RetireVoiceWorker { op } if *op == worker_op)
        ));

        let (mut core, conn, _) = test_core(true);
        wire(
            &mut core,
            conn,
            72,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch,
            },
        );
        assert_eq!(core.next_deadline(), Some(MonoMs(STREAM_START_TIMEOUT_MS)));
        let fx = core.handle(
            MonoMs(STREAM_START_TIMEOUT_MS),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert_eq!(error_replies(&fx), vec![(test_req(72), Code::Busy)]);
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream))
        );
        assert_eq!(core.snapshot().running.playback, None);

        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            73,
            ClientMessage::ApplyVoice {
                expected_revision: Revision(0),
                voice: VoiceSettings {
                    suppression: Suppression::Rnnoise,
                    ..Default::default()
                },
            },
        );
        let prep_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PrepareVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("prepare worker");
        assert_eq!(core.next_deadline(), Some(MonoMs(WORKER_START_TIMEOUT_MS)));
        let fx = core.handle(
            MonoMs(WORKER_START_TIMEOUT_MS),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert_eq!(error_replies(&fx), vec![(test_req(73), Code::Busy)]);
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::RetireVoiceWorker { op } if *op == prep_op)
        ));

        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            74,
            ClientMessage::ApplyVoice {
                expected_revision: Revision(0),
                voice: VoiceSettings {
                    suppression: Suppression::Rnnoise,
                    ..Default::default()
                },
            },
        );
        let prep_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PrepareVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("prepare worker");
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: prep_op },
        );
        assert_eq!(core.next_deadline(), Some(MonoMs(SETTINGS_OP_TIMEOUT_MS)));
        let fx = core.handle(
            MonoMs(SETTINGS_OP_TIMEOUT_MS),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert_eq!(error_replies(&fx), vec![(test_req(74), Code::Busy)]);
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::RetireVoiceWorker { op } if *op == prep_op)
        ));

        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            75,
            ClientMessage::ApplyRoute {
                expected_revision: Revision(0),
                route: crate::types::Route::Mirror { name: None },
            },
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::PersistSettings { .. }))
        );
        assert_eq!(core.next_deadline(), Some(MonoMs(SETTINGS_OP_TIMEOUT_MS)));
        let fx = core.handle(
            MonoMs(SETTINGS_OP_TIMEOUT_MS),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert_eq!(error_replies(&fx), vec![(test_req(75), Code::Busy)]);

        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            76,
            ClientMessage::ApplyRoute {
                expected_revision: Revision(0),
                route: crate::types::Route::Mirror { name: None },
            },
        );
        let persist_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, .. } => Some(*op),
                _ => None,
            })
            .expect("persist route");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: persist_op,
                result: Ok(()),
            },
        );
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::OpenRoute { op, .. } if *op == persist_op)
        ));
        assert_eq!(core.next_deadline(), Some(MonoMs(SETTINGS_OP_TIMEOUT_MS)));
        let fx = core.handle(
            MonoMs(SETTINGS_OP_TIMEOUT_MS),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        let rollback_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, .. } => Some(*op),
                _ => None,
            })
            .expect("opening timeout rolls back with a fresh persist");
        assert_ne!(rollback_op, persist_op);
        assert_eq!(
            core.next_deadline(),
            Some(MonoMs(SETTINGS_OP_TIMEOUT_MS * 2))
        );
        let fx = core.handle(
            MonoMs(SETTINGS_OP_TIMEOUT_MS * 2),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert_eq!(
            error_replies(&fx),
            vec![(test_req(76), Code::RouteConflict)]
        );
        assert!(core.next_deadline().is_none());
    }

    #[test]
    fn start_playback_rejected_during_rolling_back_route() {
        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            80,
            ClientMessage::ApplyRoute {
                expected_revision: Revision(0),
                route: crate::types::Route::Mirror { name: None },
            },
        );
        let persist_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, .. } => Some(*op),
                _ => None,
            })
            .expect("persist route");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: persist_op,
                result: Ok(()),
            },
        );
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::OpenRoute { op, .. } if *op == persist_op)
        ));
        let fx = core.handle(
            MonoMs(SETTINGS_OP_TIMEOUT_MS),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::PersistSettings { .. })),
            "opening timeout must enter RollingBackRoute: {fx:?}"
        );
        let fx = wire(
            &mut core,
            conn,
            81,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch: Epoch::new(1).expect("epoch"),
            },
        );
        assert_eq!(error_replies(&fx), vec![(test_req(81), Code::Busy)]);
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StartPlaybackStream { .. })),
            "playback must not start during route rollback: {fx:?}"
        );
        assert_eq!(core.snapshot().running.playback, None);
    }

    #[test]
    fn rolling_back_route_timeout_fails_closed() {
        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            82,
            ClientMessage::ApplyRoute {
                expected_revision: Revision(0),
                route: crate::types::Route::Mirror { name: None },
            },
        );
        let persist_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, .. } => Some(*op),
                _ => None,
            })
            .expect("persist route");
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: persist_op,
                result: Ok(()),
            },
        );
        let fx = core.handle(
            MonoMs(SETTINGS_OP_TIMEOUT_MS),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::PersistSettings { .. })),
            "opening timeout must enter RollingBackRoute: {fx:?}"
        );
        let fx = core.handle(
            MonoMs(SETTINGS_OP_TIMEOUT_MS * 2),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert_eq!(
            error_replies(&fx),
            vec![(test_req(82), Code::RouteConflict)]
        );
        assert!(core.snapshot().failed, "rollback timeout must fail closed");
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::ReleaseAudioHardware { .. })),
            "fail-closed teardown must release audio hardware: {fx:?}"
        );
        assert!(
            fx.iter().any(|effect| matches!(
                effect,
                DesktopEffect::CloseConnection {
                    code: CloseCode::Storage,
                    ..
                }
            )),
            "fail-closed teardown must close connections with Storage: {fx:?}"
        );
        assert_eq!(core.snapshot().lease_owner, None);
    }

    #[test]
    fn release_replies_busy_to_all_pending_requests_and_stops_starting_streams() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            10,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch,
            },
        );
        let worker_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("spawn worker");
        wire(
            &mut core,
            conn,
            11,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch,
            },
        );
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: worker_op },
        );
        let fx = wire(&mut core, conn, 12, ClientMessage::Release {});
        let errors = error_replies(&fx);
        assert!(errors.contains(&(test_req(10), Code::Busy)), "{fx:?}");
        assert!(errors.contains(&(test_req(11), Code::Busy)), "{fx:?}");
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopMicStream))
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream))
        );
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::RetireVoiceWorker { op } if *op == worker_op)
        ));
        assert!(core.snapshot().running.mic.is_none());
        assert!(core.snapshot().running.playback.is_none());

        let (mut core, conn, _) = test_core(true);
        wire(
            &mut core,
            conn,
            20,
            ClientMessage::ApplyRoute {
                expected_revision: Revision(0),
                route: crate::types::Route::Mirror { name: None },
            },
        );
        wire(
            &mut core,
            conn,
            21,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch,
            },
        );
        let fx = wire(&mut core, conn, 22, ClientMessage::Release {});
        let errors = error_replies(&fx);
        assert!(errors.contains(&(test_req(20), Code::Busy)), "{fx:?}");
        assert!(errors.contains(&(test_req(21), Code::Busy)), "{fx:?}");
        assert!(matches!(core.lease, LeaseState::HandingOver { .. }));
    }

    #[test]
    fn playback_restart_fault_and_timeout_clear_running_epoch_and_push_status() {
        let epoch1 = Epoch::new(1).expect("epoch");
        let epoch2 = Epoch::new(2).expect("epoch");
        let (mut core, conn, _) = test_core(true);
        start_playback_running(&mut core, conn, 30, epoch1);

        let fx = wire(
            &mut core,
            conn,
            31,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch: epoch2,
            },
        );
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::StartPlaybackStream { op, .. } => Some(*op),
                _ => None,
            })
            .expect("restart start emitted");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::PlaybackStreamStarted {
                op,
                result: Err(Code::RouteConflict),
            },
        );
        assert_eq!(
            error_replies(&fx),
            vec![(test_req(31), Code::RouteConflict)]
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream))
        );
        assert!(
            fx.iter().any(|effect| matches!(
                effect,
                DesktopEffect::Send {
                    record: ServerRecord::Push {
                        message: ServerPush::Status { .. }
                    },
                    ..
                }
            )),
            "aborting a restart must push authoritative Status: {fx:?}"
        );
        assert_eq!(core.snapshot().running.playback, None);

        start_playback_running(&mut core, conn, 32, Epoch::new(3).expect("epoch"));
        wire(
            &mut core,
            conn,
            33,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch: Epoch::new(4).expect("epoch"),
            },
        );
        let fx = core.handle(
            MonoMs(STREAM_START_TIMEOUT_MS),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert_eq!(error_replies(&fx), vec![(test_req(33), Code::Busy)]);
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream))
        );
        assert!(fx.iter().any(|effect| matches!(
            effect,
            DesktopEffect::Send {
                record: ServerRecord::Push {
                    message: ServerPush::Status { .. }
                },
                ..
            }
        )));
        assert_eq!(core.snapshot().running.playback, None);
    }

    #[test]
    fn apply_route_failure_during_running_playback_preserves_running_stream() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, _) = test_core(true);
        start_playback_running(&mut core, conn, 200, epoch);
        let fx = wire(
            &mut core,
            conn,
            201,
            ClientMessage::ApplyRoute {
                expected_revision: Revision(0),
                route: crate::types::Route::Mirror { name: None },
            },
        );
        let apply_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, .. } => Some(*op),
                _ => None,
            })
            .expect("persist route");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: apply_op,
                result: Ok(()),
            },
        );
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::OpenRoute { op, .. } if *op == apply_op)
        ));
        let mut stopped = fx
            .iter()
            .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream));
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::RouteOpened {
                op: apply_op,
                result: Err(Code::RouteConflict),
            },
        );
        stopped |= fx
            .iter()
            .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream));
        let rollback_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, .. } => Some(*op),
                _ => None,
            })
            .expect("rollback persist");
        assert_eq!(core.snapshot().running.playback, Some(epoch));
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: rollback_op,
                result: Ok(()),
            },
        );
        stopped |= fx
            .iter()
            .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream));
        assert_eq!(
            error_replies(&fx),
            vec![(test_req(201), Code::RouteConflict)]
        );
        assert!(!stopped, "route rollback must not stop running playback");
        assert_eq!(core.snapshot().running.playback, Some(epoch));
        assert!(matches!(
            &core.lease,
            LeaseState::Owned(session)
                if matches!(session.playback, PlaybackSessionState::Running { .. })
        ));
        assert_eq!(core.snapshot().revision, Revision(0));
        assert!(fx.iter().any(|effect| matches!(
            effect,
            DesktopEffect::Send {
                record: ServerRecord::Push {
                    message: ServerPush::DesktopRoutes(_)
                },
                ..
            }
        )));
    }

    #[test]
    fn apply_route_failure_during_starting_playback_preserves_starting_stream_and_reply() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            210,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch,
            },
        );
        let start_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::StartPlaybackStream { op, .. } => Some(*op),
                _ => None,
            })
            .expect("start playback stream");
        let fx = wire(
            &mut core,
            conn,
            211,
            ClientMessage::ApplyRoute {
                expected_revision: Revision(0),
                route: crate::types::Route::Mirror { name: None },
            },
        );
        let apply_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, .. } => Some(*op),
                _ => None,
            })
            .expect("persist route");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: apply_op,
                result: Ok(()),
            },
        );
        let mut stopped = fx
            .iter()
            .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream));
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::RouteOpened {
                op: apply_op,
                result: Err(Code::RouteConflict),
            },
        );
        stopped |= fx
            .iter()
            .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream));
        let rollback_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, .. } => Some(*op),
                _ => None,
            })
            .expect("rollback persist");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: rollback_op,
                result: Ok(()),
            },
        );
        stopped |= fx
            .iter()
            .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream));
        assert_eq!(
            error_replies(&fx),
            vec![(test_req(211), Code::RouteConflict)]
        );
        assert!(!stopped, "route rollback must not stop starting playback");
        assert_eq!(core.snapshot().running.playback, None);
        assert!(matches!(
            &core.lease,
            LeaseState::Owned(session)
                if matches!(session.playback, PlaybackSessionState::Starting { .. })
        ));
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::PlaybackStreamStarted {
                op: start_op,
                result: Ok(()),
            },
        );
        assert!(status_replies(&fx).contains(&test_req(210)));
        assert_eq!(core.snapshot().running.playback, Some(epoch));
    }

    #[test]
    fn reopening_cleared_unconditionally_on_fault_and_route_failure() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, _) = test_core(true);
        wire(
            &mut core,
            conn,
            50,
            ClientMessage::ApplyRoute {
                expected_revision: Revision(0),
                route: crate::types::Route::Mirror { name: None },
            },
        );
        wire(
            &mut core,
            conn,
            51,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch,
            },
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::StreamFaulted {
                stream: Stream::Playback,
            },
        );
        assert_eq!(
            error_replies(&fx),
            vec![(test_req(51), Code::RouteConflict)]
        );
        assert!(matches!(
            &core.lease,
            LeaseState::Owned(session)
                if matches!(session.playback, PlaybackSessionState::Stopped)
        ));

        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            60,
            ClientMessage::ApplyRoute {
                expected_revision: Revision(0),
                route: crate::types::Route::Mirror { name: None },
            },
        );
        let apply_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, .. } => Some(*op),
                _ => None,
            })
            .expect("persist route");
        wire(
            &mut core,
            conn,
            61,
            ClientMessage::Start {
                stream: Stream::Playback,
                epoch,
            },
        );
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: apply_op,
                result: Ok(()),
            },
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::RouteOpened {
                op: apply_op,
                result: Err(Code::RouteConflict),
            },
        );
        assert_eq!(
            error_replies(&fx),
            vec![(test_req(61), Code::RouteConflict)]
        );
        let rollback_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, .. } => Some(*op),
                _ => None,
            })
            .expect("rollback persist");
        assert_ne!(rollback_op, apply_op);
        match &core.lease {
            LeaseState::Owned(session) => {
                assert!(matches!(session.playback, PlaybackSessionState::Stopped));
                assert!(matches!(
                    &session.settings_op,
                    Some(PendingSettingsOp::RollingBackRoute { op, .. }) if *op == rollback_op
                ));
            }
            _ => panic!("expected owned lease"),
        }
    }

    #[test]
    fn duplicate_mic_worker_ready_does_not_retire_active_worker() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, _) = test_core(true);
        let worker = start_mic_running(&mut core, conn, 70, epoch);
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: worker },
        );
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::RetireVoiceWorker { .. })),
            "duplicate ready must not retire the active worker: {fx:?}"
        );
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::Send { .. })),
            "duplicate ready must be a no-op: {fx:?}"
        );
        assert_eq!(core.snapshot().running.mic, Some(epoch));

        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            71,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch,
            },
        );
        let worker = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("spawn worker");
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: worker },
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: worker },
        );
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::RetireVoiceWorker { .. })),
            "duplicate ready during StartingStream must not retire: {fx:?}"
        );
    }

    #[test]
    fn audio_pump_failed_stops_running_mic_during_starting_worker_restart() {
        let epoch1 = Epoch::new(1).expect("epoch");
        let epoch2 = Epoch::new(2).expect("epoch");
        let (mut core, conn, session_op) = test_core(true);
        let old_worker = start_mic_running(&mut core, conn, 80, epoch1);
        let fx = wire(
            &mut core,
            conn,
            81,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch: epoch2,
            },
        );
        let new_worker = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("spawn restart worker");
        assert_ne!(old_worker, new_worker);
        assert_eq!(core.snapshot().running.mic, Some(epoch1));
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::AudioPumpFailed { session_op },
        );
        assert_eq!(error_replies(&fx), vec![(test_req(81), Code::Busy)]);
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopMicStream))
        );
        assert!(fx.iter().any(|effect| matches!(
            effect,
            DesktopEffect::CloseConnection {
                conn: c,
                code: CloseCode::Failed
            } if *c == conn
        )));
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::ReleaseAudioHardware { session_op: op } if *op == session_op)
        ));
        assert_eq!(core.snapshot().running.mic, None);
        assert!(matches!(
            core.lease,
            LeaseState::Resetting { departing_op } if departing_op == session_op
        ));
    }

    #[test]
    fn opening_route_rollback_uses_fresh_op_id_and_fails_closed_on_persist_err() {
        let (mut core, conn, _) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            90,
            ClientMessage::ApplyRoute {
                expected_revision: Revision(0),
                route: crate::types::Route::Mirror { name: None },
            },
        );
        let apply_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, .. } => Some(*op),
                _ => None,
            })
            .expect("persist route");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: apply_op,
                result: Ok(()),
            },
        );
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::OpenRoute { op, .. } if *op == apply_op)
        ));
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::RouteOpened {
                op: apply_op,
                result: Err(Code::RouteConflict),
            },
        );
        let rollback_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, .. } => Some(*op),
                _ => None,
            })
            .expect("rollback persist");
        assert_ne!(rollback_op, apply_op);
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: rollback_op,
                result: Err(Code::Busy),
            },
        );
        assert_eq!(
            error_replies(&fx),
            vec![(test_req(90), Code::RouteConflict)]
        );
        assert!(fx.iter().any(|effect| matches!(
            effect,
            DesktopEffect::CloseConnection {
                code: CloseCode::Storage,
                ..
            }
        )));
        assert!(core.snapshot().failed);
        assert!(matches!(core.lease, LeaseState::Free));
    }

    #[test]
    fn mic_worker_failed_on_running_worker_stops_mic_and_pushes_status() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, _) = test_core(true);
        let worker = start_mic_running(&mut core, conn, 100, epoch);
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerFailed { op: worker },
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::StopMicStream))
        );
        assert!(fx.iter().any(
            |effect| matches!(effect, DesktopEffect::RetireVoiceWorker { op } if *op == worker)
        ));
        assert!(fx.iter().any(|effect| matches!(
            effect,
            DesktopEffect::Send {
                record: ServerRecord::Push {
                    message: ServerPush::Status { .. }
                },
                ..
            }
        )));
        assert!(fx.iter().any(|effect| matches!(
            effect,
            DesktopEffect::Send {
                record: ServerRecord::Push {
                    message: ServerPush::DesktopRoutes(_)
                },
                ..
            }
        )));
        assert_eq!(core.snapshot().running.mic, None);
    }

    #[test]
    fn trust_touch_does_not_advance_last_seen_on_persist_err() {
        let desktop_cert = cert(&[9]);
        let phone_cert = cert(&[1]);
        let mut trust = TrustStore::new();
        trust = trust
            .approve(
                &phone_cert,
                &DisplayName::new("Phone A").expect("name"),
                UnixSecs(0),
                None,
            )
            .expect("approve");
        let fingerprint = phone_cert.fingerprint();
        let config = DesktopConfig {
            desktop_cert,
            trusted_mode: false,
            mic_available: true,
            voice_runtime: VoiceRuntime::Off,
            platform: PlatformText::new("Linux").expect("platform"),
            name: EndpointText::new("Test PC").expect("name"),
            endpoints: EndpointList::new(Vec::new()).expect("endpoints"),
            suppression_algorithms: SuppressionList::new(vec![Suppression::None])
                .expect("suppression list"),
            persisted: PersistedSettings::default(),
        };
        let mut core = DesktopCore::new(config, trust);
        let conn = ConnId(1);
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::ConnectionOpened {
                conn,
                cert: phone_cert,
                source: PeerSourceId(1),
            },
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(100_000),
            DesktopEvent::ConnectionAuthenticated { conn },
        );
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistTrust { op, .. } => Some(*op),
                _ => None,
            })
            .expect("touch persist");
        let last_seen = |core: &DesktopCore| {
            core.trust()
                .phones()
                .iter()
                .find(|peer| peer.fingerprint() == fingerprint)
                .map(|peer| peer.last_seen())
                .expect("phone in trust")
        };
        assert_eq!(last_seen(&core), UnixSecs(0));
        core.handle(
            MonoMs(0),
            UnixSecs(100_000),
            DesktopEvent::TrustPersisted {
                op,
                result: Err(Code::Busy),
            },
        );
        assert_eq!(
            last_seen(&core),
            UnixSecs(0),
            "failed touch persist must not advance last_seen"
        );
    }
    #[test]
    fn apply_voice_same_suppression_configures_in_place_without_prepare_worker() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, _) = test_core(true);
        let active_worker = start_mic_running(&mut core, conn, 80, epoch);
        let gain = |value| crate::types::GainDb::new(value).expect("gain");
        let voice = VoiceSettings {
            eq_db: [gain(6), gain(0), gain(-6)],
            ..Default::default()
        };
        let fx = wire(
            &mut core,
            conn,
            81,
            ClientMessage::ApplyVoice {
                expected_revision: Revision(0),
                voice,
            },
        );
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::PrepareVoiceWorker { .. })),
            "in-place edit must not prepare a worker: {fx:?}"
        );
        let persist_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PersistSettings { op, settings } => {
                    assert_eq!(settings.voice, voice);
                    assert_eq!(settings.revision, Revision(1));
                    Some(*op)
                }
                _ => None,
            })
            .expect("persist settings");
        assert_eq!(core.next_deadline(), Some(MonoMs(SETTINGS_OP_TIMEOUT_MS)));
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: persist_op,
                result: Ok(()),
            },
        );
        assert!(
            fx.iter().any(|effect| matches!(
                effect,
                DesktopEffect::ConfigureVoiceWorker { op, voice: configured }
                    if *op == active_worker && *configured == voice
            )),
            "flush must configure the live worker in place: {fx:?}"
        );
        assert!(
            !fx.iter().any(|effect| matches!(
                effect,
                DesktopEffect::SwapVoiceWorker { .. } | DesktopEffect::RetireVoiceWorker { .. }
            )),
            "in-place edit must not swap or retire: {fx:?}"
        );
        assert_eq!(core.snapshot().voice, voice);
        assert_eq!(core.snapshot().revision, Revision(1));

        let fx = wire(
            &mut core,
            conn,
            82,
            ClientMessage::ApplyVoice {
                expected_revision: Revision(1),
                voice: VoiceSettings {
                    eq_db: [gain(-6), gain(0), gain(6)],
                    ..Default::default()
                },
            },
        );
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::PersistSettings { .. }))
        );
        let fx = core.handle(
            MonoMs(SETTINGS_OP_TIMEOUT_MS),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert_eq!(error_replies(&fx), vec![(test_req(82), Code::Busy)]);
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::RetireVoiceWorker { .. })),
            "aborted in-place persist must not retire the live worker: {fx:?}"
        );
    }

    #[test]
    fn apply_voice_different_suppression_prepares_and_swaps_worker() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, _) = test_core(true);
        let old_worker = start_mic_running(&mut core, conn, 83, epoch);
        let voice = VoiceSettings {
            suppression: Suppression::Rnnoise,
            ..Default::default()
        };
        let fx = wire(
            &mut core,
            conn,
            84,
            ClientMessage::ApplyVoice {
                expected_revision: Revision(0),
                voice,
            },
        );
        let new_worker = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::PrepareVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("prepare worker");
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::PersistSettings { .. })),
            "algorithm change persists only after worker ready: {fx:?}"
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: new_worker },
        );
        assert!(fx.iter().any(|effect| matches!(
            effect,
            DesktopEffect::PersistSettings { op, settings }
                if *op == new_worker && settings.voice == voice
        )));
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::SettingsPersisted {
                op: new_worker,
                result: Ok(()),
            },
        );
        assert!(
            fx.iter().any(|effect| matches!(
                effect,
                DesktopEffect::SwapVoiceWorker { op } if *op == new_worker
            )),
            "algorithm change swaps prepared worker: {fx:?}"
        );
        assert!(
            fx.iter().any(|effect| matches!(
                effect,
                DesktopEffect::RetireVoiceWorker { op } if *op == old_worker
            )),
            "old worker retires after swap: {fx:?}"
        );
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, DesktopEffect::ConfigureVoiceWorker { .. })),
            "swap path must not configure old worker in place: {fx:?}"
        );
        assert_eq!(core.snapshot().voice, voice);
    }

    fn routes_push_voice_runtime(fx: &[DesktopEffect], expected: VoiceRuntime) -> bool {
        fx.iter().any(|effect| {
            matches!(
                effect,
                DesktopEffect::Send {
                    record:
                        ServerRecord::Push {
                            message: ServerPush::DesktopRoutes(routes),
                        },
                    ..
                } if routes.voice_runtime == Some(expected)
            )
        })
    }

    #[test]
    fn voice_runtime_changed_requires_matching_session_op_and_resets_on_mic_stop() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, session_op) = test_core(true);
        let worker = start_mic_running(&mut core, conn, 85, epoch);
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::VoiceRuntimeChanged {
                session_op,
                worker_op: Some(worker),
                runtime: VoiceRuntime::Active,
            },
        );
        assert_eq!(core.snapshot().running.mic, Some(epoch));
        assert!(
            routes_push_voice_runtime(&fx, VoiceRuntime::Active),
            "matching session runtime updates routes: {fx:?}"
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::VoiceRuntimeChanged {
                session_op: OpId(9_999),
                worker_op: Some(worker),
                runtime: VoiceRuntime::Bypassed,
            },
        );
        assert!(fx.is_empty(), "stale session_op must be ignored: {fx:?}");
        let routes = core.routes_snapshot();
        assert_eq!(routes.voice_runtime, Some(VoiceRuntime::Active));

        let fx = wire(
            &mut core,
            conn,
            86,
            ClientMessage::Stop {
                stream: Stream::Mic,
            },
        );
        assert!(
            routes_push_voice_runtime(&fx, VoiceRuntime::Off),
            "StopMic must push DesktopRoutes Off: {fx:?}"
        );
        assert_eq!(
            core.routes_snapshot().voice_runtime,
            Some(VoiceRuntime::Off)
        );
    }

    #[test]
    fn delayed_voice_runtime_active_after_stop_mic_or_stale_worker_is_rejected() {
        let epoch = Epoch::new(1).expect("epoch");
        let (mut core, conn, session_op) = test_core(true);
        let worker = start_mic_running(&mut core, conn, 87, epoch);
        let stale_worker = OpId(worker.0.wrapping_add(1000));
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::VoiceRuntimeChanged {
                session_op,
                worker_op: Some(stale_worker),
                runtime: VoiceRuntime::Bypassed,
            },
        );
        assert!(fx.is_empty(), "stale worker_op must be rejected: {fx:?}");
        assert_eq!(
            core.routes_snapshot().voice_runtime,
            Some(VoiceRuntime::Off)
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::VoiceRuntimeChanged {
                session_op,
                worker_op: Some(worker),
                runtime: VoiceRuntime::Active,
            },
        );
        assert!(routes_push_voice_runtime(&fx, VoiceRuntime::Active));
        let fx = wire(
            &mut core,
            conn,
            88,
            ClientMessage::Stop {
                stream: Stream::Mic,
            },
        );
        assert!(
            routes_push_voice_runtime(&fx, VoiceRuntime::Off),
            "StopMic must push DesktopRoutes Off: {fx:?}"
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::VoiceRuntimeChanged {
                session_op,
                worker_op: Some(worker),
                runtime: VoiceRuntime::Active,
            },
        );
        assert!(
            fx.is_empty(),
            "delayed Active after StopMic must be rejected: {fx:?}"
        );
        assert_eq!(
            core.routes_snapshot().voice_runtime,
            Some(VoiceRuntime::Off)
        );

        let fx = wire(
            &mut core,
            conn,
            89,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch: Epoch::new(2).expect("epoch"),
            },
        );
        let new_worker = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("restart spawns worker");
        assert_eq!(
            core.routes_snapshot().voice_runtime,
            Some(VoiceRuntime::Off)
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::VoiceRuntimeChanged {
                session_op,
                worker_op: Some(new_worker),
                runtime: VoiceRuntime::Active,
            },
        );
        assert!(
            fx.is_empty(),
            "Active during StartingWorker must be rejected: {fx:?}"
        );
        assert_eq!(
            core.routes_snapshot().voice_runtime,
            Some(VoiceRuntime::Off)
        );
    }

    #[test]
    fn mic_teardown_paths_push_routes_when_voice_runtime_resets_to_off() {
        let epoch = Epoch::new(1).expect("epoch");

        let (mut core, conn, session_op) = test_core(true);
        let worker = start_mic_running(&mut core, conn, 90, epoch);
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::VoiceRuntimeChanged {
                session_op,
                worker_op: Some(worker),
                runtime: VoiceRuntime::Active,
            },
        );
        let fx = wire(
            &mut core,
            conn,
            91,
            ClientMessage::Stop {
                stream: Stream::Mic,
            },
        );
        assert!(routes_push_voice_runtime(&fx, VoiceRuntime::Off));

        let (mut core, conn, session_op) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            92,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch,
            },
        );
        let worker = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("spawn worker");
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: worker },
        );
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::VoiceRuntimeChanged {
                session_op,
                worker_op: Some(worker),
                runtime: VoiceRuntime::Active,
            },
        );
        let fx = core.handle(
            MonoMs(STREAM_START_TIMEOUT_MS),
            UnixSecs(0),
            DesktopEvent::DeadlineReached,
        );
        assert!(routes_push_voice_runtime(&fx, VoiceRuntime::Off));

        let (mut core, conn, session_op) = test_core(true);
        let worker = start_mic_running(&mut core, conn, 93, epoch);
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::VoiceRuntimeChanged {
                session_op,
                worker_op: Some(worker),
                runtime: VoiceRuntime::Active,
            },
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerFailed { op: worker },
        );
        assert!(routes_push_voice_runtime(&fx, VoiceRuntime::Off));

        let (mut core, conn, session_op) = test_core(true);
        let worker = start_mic_running(&mut core, conn, 94, epoch);
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::VoiceRuntimeChanged {
                session_op,
                worker_op: Some(worker),
                runtime: VoiceRuntime::Active,
            },
        );
        let fx = wire(
            &mut core,
            conn,
            95,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch: Epoch::new(2).expect("epoch"),
            },
        );
        let new_worker = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("restart worker");
        if let LeaseState::Owned(session) = &mut core.lease {
            session
                .session
                .start(Stream::Mic, Epoch::new(2).expect("epoch"))
                .expect("raise mic epoch high-water");
        } else {
            panic!("expected owned lease");
        }
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: new_worker },
        );
        assert!(routes_push_voice_runtime(&fx, VoiceRuntime::Off));

        let (mut core, conn, session_op) = test_core(true);
        let fx = wire(
            &mut core,
            conn,
            96,
            ClientMessage::Start {
                stream: Stream::Mic,
                epoch,
            },
        );
        let worker = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::SpawnVoiceWorker { op, .. } => Some(*op),
                _ => None,
            })
            .expect("spawn worker");
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicWorkerReady { op: worker },
        );
        let stream_op = fx
            .iter()
            .find_map(|effect| match effect {
                DesktopEffect::StartMicStream { op, .. } => Some(*op),
                _ => None,
            })
            .expect("start mic stream");
        core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::VoiceRuntimeChanged {
                session_op,
                worker_op: Some(worker),
                runtime: VoiceRuntime::Active,
            },
        );
        let fx = core.handle(
            MonoMs(0),
            UnixSecs(0),
            DesktopEvent::MicStreamStarted {
                op: stream_op,
                result: Err(Code::Busy),
            },
        );
        assert!(routes_push_voice_runtime(&fx, VoiceRuntime::Off));
    }
}
