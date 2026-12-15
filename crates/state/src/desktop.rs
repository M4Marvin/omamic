//! Pure `DesktopCore`: the desktop control plane as one deterministic state
//! machine. No clocks, locks, threads, sockets, or entropy of its own —
//! time (`MonoMs`/`UnixSecs`), certificates, nonces (derived from a
//! shell-supplied secret plus a counter), and every completion arrive as
//! explicit event arguments. All pending work is an enum carrying the
//! `OpId`/`ReqId` that started it, so stale completions are ignored by
//! construction.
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

/// Opaque source bucket for per-source pairing rate limiting (e.g. a LAN peer).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PeerSourceId(pub u64);

// Admission bounds, in one place: connected phones, the global pairing
// rate limit, and the bounded per-source rate table.
pub const MAX_CONNECTIONS: usize = 16;
pub const PAIRING_GLOBAL_LIMIT: usize = 5;
pub const PAIRING_GLOBAL_WINDOW_MS: u64 = 30_000;
pub const PAIRING_SOURCE_LIMIT: usize = 3;
pub const PAIRING_SOURCE_WINDOW_MS: u64 = 60_000;
/// Cap on per-source pairing rate buckets retained.
pub const MAX_RATE_SOURCES: usize = 256;
/// PairReveal must arrive within this window after PairNonce is sent.
pub const REVEAL_WINDOW_MS: u64 = 10_000;
/// Hardware release ack deadline for lease handovers. Strictly less than
/// the phone RPC timeout (5_000 ms) so a waiting Acquire gets Busy
/// cleanly before the phone's RPC deadline fires.
pub const HANDOVER_TIMEOUT_MS: u64 = 3_000;
/// Trust persistence deadline: on expiry the rename may still land, so
/// the core fails closed (storage-durability-uncertain) instead of
/// rolling `PersistingTrust` back to `Idle`.
pub const PERSIST_TIMEOUT_MS: u64 = 5_000;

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
    Starting {
        op: OpId,
        req: ReqId,
        epoch: Epoch,
        voice_snapshot: VoiceSettings,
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
    Running {
        epoch: Epoch,
    },
}
/// Voice-commit progress: the worker-ready and settings-persisted
/// completions arrive in either order; BothReady is the only state that
/// may commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersistCommitPhase {
    WaitingWorker,
    WaitingPersist,
    BothReady,
}

#[derive(Clone, Debug)]
pub enum PendingSettingsOp {
    PreparingVoice {
        op: OpId,
        req: ReqId,
        expected: Revision,
        voice: VoiceSettings,
    },
    PersistingVoice {
        op: OpId,
        req: ReqId,
        expected: Revision,
        voice: VoiceSettings,
        next_rev: Revision,
        phase: PersistCommitPhase,
    },
    ApplyingRoute {
        op: OpId,
        req: ReqId,
        expected: Revision,
        route: crate::types::Route,
        next_rev: Revision,
    },
    OpeningRoute {
        op: OpId,
        req: ReqId,
        route: crate::types::Route,
        next_rev: Revision,
    },
    RollingBackRoute {
        op: OpId,
        req: ReqId,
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

/// An in-flight trust-touch persistence, merge-only on acknowledgement.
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
    VoiceRuntimeChanged(VoiceRuntime),
    CaptureFaulted,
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
        epoch: Epoch,
    },
    StopMicStream,
    StartPlaybackStream {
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

/// Retires every worker a dying session spawned: the mic worker and any
/// voice-prepare worker of an in-flight settings operation.
fn stop_stream_effects(session: &ActiveSession, fx: &mut Vec<DesktopEffect>) {
    if session.session.running().mic.is_some() {
        fx.push(DesktopEffect::StopMicStream);
    }
    if session.session.running().playback.is_some() {
        fx.push(DesktopEffect::StopPlaybackStream);
    }
}

fn retire_session_workers(session: &ActiveSession, fx: &mut Vec<DesktopEffect>) {
    if let Some(op) = session.mic_worker {
        fx.push(DesktopEffect::RetireVoiceWorker { op });
    }
    if let Some(
        PendingSettingsOp::PreparingVoice { op, .. }
        | PendingSettingsOp::PersistingVoice { op, .. },
    ) = &session.settings_op
    {
        fx.push(DesktopEffect::RetireVoiceWorker { op: *op });
    }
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
            DesktopEvent::MicWorkerReady { op } => self.mic_worker_ready(op, &mut fx),
            DesktopEvent::MicWorkerFailed { op } => self.mic_worker_failed(op, &mut fx),
            DesktopEvent::SettingsPersisted { op, result } => {
                self.settings_persisted(op, result, &mut fx)
            }
            DesktopEvent::RouteOpened { op, result } => self.route_opened(op, result, &mut fx),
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
                let mut mic_stopped = false;
                let mut pending: Option<(ConnId, ReqId)> = None;
                if !available && let LeaseState::Owned(session) = &mut self.lease {
                    mic_stopped = session.session.running().mic.is_some();
                    let mut retire: Option<OpId> = None;
                    match &session.mic {
                        MicSessionState::Running { .. } => {
                            retire = session.mic_worker.take();
                        }
                        MicSessionState::Starting { op, req, .. } => {
                            pending = Some((session.conn, *req));
                            retire = Some(*op);
                            session.mic_worker = None;
                        }
                        MicSessionState::Stopped => {}
                    }
                    session.mic = MicSessionState::Stopped;
                    session.session.stop(Stream::Mic);
                    if mic_stopped {
                        fx.push(DesktopEffect::StopMicStream);
                    }
                    if let Some(op) = retire {
                        fx.push(DesktopEffect::RetireVoiceWorker { op });
                    }
                }
                if let Some((conn, req)) = pending
                    && self.connections.contains_key(&conn)
                {
                    self.err(&mut fx, conn, req, Code::Busy);
                }
                if mic_stopped {
                    self.push_status(&mut fx);
                }
                self.push_routes_all(&mut fx);
            }
            DesktopEvent::VoiceRuntimeChanged(runtime) => {
                self.voice_runtime = runtime;
                self.push_routes(&mut fx);
            }
            DesktopEvent::CaptureFaulted => self.capture_faulted(&mut fx),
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
        [
            slot_deadline,
            handover_deadline,
            qr_deadline,
            trust_deadline,
        ]
        .into_iter()
        .flatten()
        .min_by_key(|deadline| deadline.0)
    }

    fn persisted(&self) -> PersistedSettings {
        self.settings.clone()
    }

    /// The current revision: the owning session's CAS revision while a
    /// lease is held, otherwise the persisted settings revision. Commits
    /// update both together, so the two never diverge observably.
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
        // Handover watchdog: a lost hardware-release ack force-resets the
        // hardware and moves to Resetting until the release ack arrives.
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

    /// Aborts the pairing slot: cancels a human prompt, unbinds (never
    /// consumes) the QR token, and optionally replies a terminal outcome.
    fn abort_pairing(&mut self, fx: &mut Vec<DesktopEffect>, outcome: Option<PairFinalOutcome>) {
        let taken = std::mem::replace(&mut self.slot, PairingSlot::Idle);
        // Addressing: phases with a client request awaiting a reply get a
        // Reply; AwaitingConfirm has none outstanding (the phone already
        // received PairAwaitingConfirm), so it gets a Push plus a clean
        // connection close instead.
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
    /// Routes pushes go to every authenticated peer, not only the lease
    /// owner, so a second phone learns e.g. that the mic vanished.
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
                self.start_stream(conn, req, stream, epoch, fx)
            }
            ClientMessage::Stop { stream } => self.stop_stream(conn, req, stream, fx),
            ClientMessage::ApplyRoute {
                expected_revision,
                route,
            } => self.apply_route(conn, req, expected_revision, route, fx),
            ClientMessage::ApplyVoice {
                expected_revision,
                voice,
            } => self.apply_voice(conn, req, expected_revision, voice, fx),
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
        let _ = (now, wall);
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
                workers: Vec<OpId>,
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
                workers: {
                    let mut workers = Vec::new();
                    if let Some(op) = session.mic_worker {
                        workers.push(op);
                    }
                    if let Some(
                        PendingSettingsOp::PreparingVoice { op, .. }
                        | PendingSettingsOp::PersistingVoice { op, .. },
                    ) = &session.settings_op
                    {
                        workers.push(*op);
                    }
                    workers
                },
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
                workers: departing_workers,
            } => {
                // Same certificate on a different connection is a stale
                // self (the old connection died silently): depose it with
                // a clean handover instead of OwnedByOther{self}.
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
                    if let LeaseState::Owned(departing_session) = &self.lease {
                        stop_stream_effects(departing_session, fx);
                    }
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
                    for worker in departing_workers {
                        fx.push(DesktopEffect::RetireVoiceWorker { op: worker });
                    }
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
            && let LeaseState::Owned(session) = std::mem::replace(&mut self.lease, LeaseState::Free)
        {
            self.bump_generation();
            let op = session.session_op;
            stop_stream_effects(&session, fx);
            retire_session_workers(&session, fx);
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
        // The releaser is told the lease is free even though the hardware
        // release is still in flight; grants wait for the ack.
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
                stop_stream_effects(session, fx);
                retire_session_workers(session, fx);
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

    fn capture_faulted(&mut self, fx: &mut Vec<DesktopEffect>) {
        // H3: a capture fault kills Playback (the capture-fed direction),
        // never Mic, and mic availability is a property of the mic
        // device, not of the capture route.
        let mut pending: Option<(ConnId, ReqId)> = None;
        let mut stream_stopped = false;
        if let LeaseState::Owned(session) = &mut self.lease {
            stream_stopped = session.session.running().playback.is_some();
            if let PlaybackSessionState::Reopening {
                pending_start: Some((req, _)),
                ..
            } = session.playback
            {
                pending = Some((session.conn, req));
            }
            session.playback = PlaybackSessionState::Stopped;
            session.session.stop(Stream::Playback);
        }
        if stream_stopped {
            fx.push(DesktopEffect::StopPlaybackStream);
        }
        if let Some((conn, req)) = pending
            && self.connections.contains_key(&conn)
        {
            self.err(fx, conn, req, Code::Busy);
        }
        self.push_routes(fx);
        self.push_status(fx);
    }

    fn power_suspended(&mut self, fx: &mut Vec<DesktopEffect>) {
        let mut pending: Vec<(ConnId, ReqId)> = Vec::new();
        if let LeaseState::Owned(session) = &mut self.lease {
            let mic_stopped = session.session.running().mic.is_some();
            let playback_stopped = session.session.running().playback.is_some();
            let mut retire: Option<OpId> = None;
            match &session.mic {
                MicSessionState::Running { .. } => {
                    retire = session.mic_worker.take();
                }
                MicSessionState::Starting { op, req, .. } => {
                    pending.push((session.conn, *req));
                    retire = Some(*op);
                    session.mic_worker = None;
                }
                MicSessionState::Stopped => {}
            }
            if let PlaybackSessionState::Reopening {
                pending_start: Some((req, _)),
                ..
            } = session.playback
            {
                pending.push((session.conn, req));
            }
            session.mic = MicSessionState::Stopped;
            session.session.stop(Stream::Mic);
            if mic_stopped {
                fx.push(DesktopEffect::StopMicStream);
            }
            session.playback = PlaybackSessionState::Stopped;
            session.session.stop(Stream::Playback);
            if playback_stopped {
                fx.push(DesktopEffect::StopPlaybackStream);
            }
            if let Some(op) = retire {
                fx.push(DesktopEffect::RetireVoiceWorker { op });
            }
        }
        for (conn, req) in pending {
            if self.connections.contains_key(&conn) {
                self.err(fx, conn, req, Code::Busy);
            }
        }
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
        if let LeaseState::Owned(session) = &self.lease {
            stop_stream_effects(session, fx);
            fx.push(DesktopEffect::ReleaseAudioHardware {
                session_op: session.session_op,
            });
            retire_session_workers(session, fx);
        }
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

    // -- pairing ------------------------------------------------------------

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
            } => self.pair_request(now, conn, req, id, name, commitment, token, fx),
            ClientMessage::PairReveal { nonce } => self.pair_reveal(now, conn, req, nonce, fx),
            ClientMessage::PairConfirm { id, accepted } => {
                self.pair_confirm(now, conn, req, id, accepted, wall, fx)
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

    // Arguments mirror ClientMessage::PairRequest plus the envelope ids.
    #[allow(clippy::too_many_arguments)]
    fn pair_request(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        req: ReqId,
        id: DeviceId,
        name: DisplayName,
        commitment: [u8; 32],
        token: Option<PairToken>,
        fx: &mut Vec<DesktopEffect>,
    ) {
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
            // A reveal from another connection must not kill the active
            // pairing slot.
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
        // Explicit decline is Declined even at the 16-phone cap: the cap is
        // never consulted on this path.
        self.abort_pairing(fx, Some(PairFinalOutcome::Declined));
    }

    fn qr_valid_now(&self, conn: ConnId) -> bool {
        match &self.qr {
            Some(qr) => qr.bound_to == Some(conn),
            None => false,
        }
    }

    // Arguments mirror ClientMessage::PairConfirm plus envelope ids.
    #[allow(clippy::too_many_arguments)]
    fn pair_confirm(
        &mut self,
        now: MonoMs,
        conn: ConnId,
        req: ReqId,
        id: DeviceId,
        accepted: bool,
        wall: UnixSecs,
        fx: &mut Vec<DesktopEffect>,
    ) {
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
            // The QR binding lapsed before commit: expire cleanly instead of
            // committing on a stale binding.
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
                // Spend the QR token at commit decision: a failed disk
                // save must never leave it replayable.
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
                // The revoked set may not have reached disk: fail closed
                // instead of letting revoked phones resurrect on restart.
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
        // Touch acknowledgements routed through the generic event merge
        // against the pending touch's fingerprint/time, never wholesale.
        if let Some(touch) = self.pending_touch.clone()
            && touch.op == op
        {
            self.touch_persisted(op, touch.fingerprint, touch.unix_secs);
        }
    }

    /// Merge-only touch acknowledgement: updates `last_seen` for the touched
    /// fingerprint iff it is still trusted and no membership change landed
    /// since the touch persist began.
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
    // -- streams and settings -------------------------------------------------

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
                let (mic_starting, settings_busy, validate) = match &self.lease {
                    LeaseState::Owned(session) => (
                        matches!(session.mic, MicSessionState::Starting { .. }),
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
                let replaced_worker = if matches!(session.mic, MicSessionState::Running { .. }) {
                    session.mic_worker
                } else {
                    None
                };
                session.mic = MicSessionState::Starting {
                    op,
                    req,
                    epoch,
                    voice_snapshot: snapshot,
                };
                session.mic_worker = Some(op);
                if let Some(old) = replaced_worker {
                    fx.push(DesktopEffect::RetireVoiceWorker { op: old });
                }
                fx.push(DesktopEffect::SpawnVoiceWorker {
                    op,
                    voice: snapshot,
                    epoch,
                });
            }
            Stream::Playback => {
                let (applying_op, validate) = match &self.lease {
                    LeaseState::Owned(session) => (
                        match &session.settings_op {
                            Some(PendingSettingsOp::ApplyingRoute { op, .. }) => Some(*op),
                            _ => None,
                        },
                        session.session.validate_start(stream, epoch),
                    ),
                    _ => return,
                };
                if let Err(code) = validate {
                    self.err(fx, conn, req, code);
                    return;
                }
                match applying_op {
                    Some(op) => {
                        let LeaseState::Owned(session) = &mut self.lease else {
                            return;
                        };
                        session.playback = PlaybackSessionState::Reopening {
                            op,
                            pending_start: Some((req, epoch)),
                        };
                    }
                    None => {
                        {
                            let LeaseState::Owned(session) = &mut self.lease else {
                                return;
                            };
                            let _ = session.session.start(stream, epoch);
                            session.playback = PlaybackSessionState::Running { epoch };
                        }
                        fx.push(DesktopEffect::StartPlaybackStream { epoch });
                        let status = self.status_message();
                        self.reply(fx, conn, req, status);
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
        let mut superseded: Option<ReqId> = None;
        let mut retire_worker: Option<OpId> = None;
        let stream_stopped: bool;
        {
            let LeaseState::Owned(session) = &mut self.lease else {
                return;
            };
            stream_stopped = session.session.running().epoch(stream).is_some();
            match stream {
                Stream::Mic => {
                    let was_running = matches!(session.mic, MicSessionState::Running { .. });
                    if let MicSessionState::Starting { req: start_req, .. } = session.mic {
                        superseded = Some(start_req);
                    }
                    session.mic = MicSessionState::Stopped;
                    session.session.stop(Stream::Mic);
                    if was_running {
                        retire_worker = session.mic_worker.take();
                    } else {
                        session.mic_worker = None;
                    }
                }
                Stream::Playback => {
                    if let PlaybackSessionState::Reopening {
                        pending_start: Some((pending_req, _)),
                        ..
                    } = session.playback
                    {
                        superseded = Some(pending_req);
                    }
                    session.playback = PlaybackSessionState::Stopped;
                    session.session.stop(Stream::Playback);
                }
            }
        }
        if let Some(start_req) = superseded {
            self.err(fx, conn, start_req, Code::Busy);
        }
        if stream_stopped {
            fx.push(match stream {
                Stream::Mic => DesktopEffect::StopMicStream,
                Stream::Playback => DesktopEffect::StopPlaybackStream,
            });
        }
        if let Some(worker) = retire_worker {
            fx.push(DesktopEffect::RetireVoiceWorker { op: worker });
        }
        let status = self.status_message();
        self.reply(fx, conn, req, status);
    }
    fn mic_worker_failed(&mut self, op: OpId, fx: &mut Vec<DesktopEffect>) {
        let LeaseState::Owned(session) = &mut self.lease else {
            return;
        };
        if matches!(&session.mic, MicSessionState::Starting { op: mic_op, .. } if *mic_op == op) {
            // H1: a failed restart (Starting replacing a Running mic)
            // leaves the old epoch running in the session; stop it and
            // tell the runtime, or core and pump drift apart.
            let was_running = session.session.running().mic.is_some();
            let MicSessionState::Starting { req, .. } =
                std::mem::replace(&mut session.mic, MicSessionState::Stopped)
            else {
                return;
            };
            session.mic_worker = None;
            if was_running {
                session.session.stop(Stream::Mic);
            }
            let conn = session.conn;
            self.err(fx, conn, req, Code::Busy);
            if was_running {
                fx.push(DesktopEffect::StopMicStream);
                self.push_status(fx);
            }
            return;
        }
        match &session.settings_op {
            Some(PendingSettingsOp::PreparingVoice {
                op: pending_op,
                req,
                ..
            }) if *pending_op == op => {
                let req = *req;
                session.settings_op = None;
                let conn = session.conn;
                self.err(fx, conn, req, Code::Busy);
            }
            Some(PendingSettingsOp::PersistingVoice {
                op: pending_op,
                req,
                ..
            }) if *pending_op == op => {
                let req = *req;
                session.settings_op = None;
                let conn = session.conn;
                self.err(fx, conn, req, Code::Busy);
            }
            _ => {}
        }
    }
    fn mic_worker_ready(&mut self, op: OpId, fx: &mut Vec<DesktopEffect>) {
        enum Action {
            MicStarted {
                conn: ConnId,
                req: ReqId,
                epoch: Epoch,
            },
            MicFailed {
                conn: ConnId,
                req: ReqId,
                code: Code,
            },
            VoiceReady {
                conn: ConnId,
                settings: PersistedSettings,
            },
            VoicePersistingReady {
                conn: ConnId,
            },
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
            if matches!(&session.mic, MicSessionState::Starting { op: mic_op, .. } if *mic_op == op)
            {
                let MicSessionState::Starting { req, epoch, .. } =
                    std::mem::replace(&mut session.mic, MicSessionState::Stopped)
                else {
                    return;
                };
                let conn = session.conn;
                match session.session.start(Stream::Mic, epoch) {
                    Ok(()) => {
                        session.mic = MicSessionState::Running { epoch };
                        Action::MicStarted { conn, req, epoch }
                    }
                    Err(code) => Action::MicFailed { conn, req, code },
                }
            } else {
                match &session.settings_op {
                    Some(PendingSettingsOp::PreparingVoice { op: pending_op, .. })
                        if *pending_op == op =>
                    {
                        let Some(PendingSettingsOp::PreparingVoice {
                            req,
                            expected,
                            voice,
                            ..
                        }) = session.settings_op.take()
                        else {
                            return;
                        };
                        let next_rev = Revision(expected.0.saturating_add(1));
                        session.settings_op = Some(PendingSettingsOp::PersistingVoice {
                            op,
                            req,
                            expected,
                            voice,
                            next_rev,
                            phase: PersistCommitPhase::WaitingPersist,
                        });
                        Action::VoiceReady {
                            conn: session.conn,
                            settings: PersistedSettings {
                                revision: next_rev,
                                route: live_route,
                                label: live_label,
                                voice,
                                saved_trusted,
                                check_updates,
                            },
                        }
                    }
                    Some(PendingSettingsOp::PersistingVoice {
                        op: pending_op,
                        phase,
                        ..
                    }) if *pending_op == op
                        && matches!(
                            *phase,
                            PersistCommitPhase::WaitingPersist | PersistCommitPhase::WaitingWorker
                        ) =>
                    {
                        if let Some(PendingSettingsOp::PersistingVoice { phase: current, .. }) =
                            &mut session.settings_op
                        {
                            *current = PersistCommitPhase::BothReady;
                        }
                        Action::VoicePersistingReady { conn: session.conn }
                    }
                    _ => Action::Stale,
                }
            }
        };
        match action {
            Action::MicStarted { conn, req, epoch } => {
                fx.push(DesktopEffect::StartMicStream { epoch });
                let status = self.status_message();
                self.reply(fx, conn, req, status);
            }
            Action::MicFailed { conn, req, code } => self.err(fx, conn, req, code),
            Action::VoiceReady { conn, settings } => {
                fx.push(DesktopEffect::PersistSettings { op, settings });
                self.try_commit_settings(conn, fx);
            }
            Action::VoicePersistingReady { conn } => self.try_commit_settings(conn, fx),
            Action::Stale => fx.push(DesktopEffect::RetireVoiceWorker { op }),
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
                    phase,
                    ..
                }) => Some((*op, *req, *voice, *next_rev, *phase)),
                _ => None,
            },
            _ => None,
        };
        let Some((op, req, voice, next_rev, phase)) = snapshot else {
            return;
        };
        if phase != PersistCommitPhase::BothReady {
            return;
        }
        let mic_running = {
            let LeaseState::Owned(session) = &mut self.lease else {
                return;
            };
            session.settings_op = None;
            session.session.adopt_revision(next_rev);
            let running = matches!(session.mic, MicSessionState::Running { .. });
            if running {
                session.mic_worker = Some(op);
            }
            running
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
        if mic_running {
            fx.push(DesktopEffect::SwapVoiceWorker { op });
        } else {
            fx.push(DesktopEffect::RetireVoiceWorker { op });
        }
    }
    fn apply_voice(
        &mut self,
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
        if matches!(session.mic, MicSessionState::Starting { .. }) || session.settings_op.is_some()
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
        let op = self.next_op();
        let LeaseState::Owned(session) = &mut self.lease else {
            return;
        };
        session.settings_op = Some(PendingSettingsOp::PreparingVoice {
            op,
            req,
            expected,
            voice,
        });
        fx.push(DesktopEffect::PrepareVoiceWorker { op, voice });
    }

    fn apply_route(
        &mut self,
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
        if matches!(
            session.playback,
            PlaybackSessionState::Running { .. } | PlaybackSessionState::Reopening { .. }
        ) {
            self.err(fx, conn, req, Code::RouteConflict);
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
        });
        fx.push(DesktopEffect::PersistSettings { op, settings });
    }

    fn settings_persisted(
        &mut self,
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
            Voice {
                req: ReqId,
                phase: PersistCommitPhase,
            },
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
                Some(PendingSettingsOp::PersistingVoice {
                    op: pending_op,
                    req,
                    phase,
                    ..
                }) if *pending_op == op => Snapshot::Voice {
                    req: *req,
                    phase: *phase,
                },
                Some(PendingSettingsOp::RollingBackRoute {
                    op: pending_op,
                    req,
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
                    // Persisted: now open the route. Live route/revision
                    // adopt only on RouteOpened(Ok).
                    {
                        let LeaseState::Owned(session) = &mut self.lease else {
                            return;
                        };
                        session.settings_op = Some(PendingSettingsOp::OpeningRoute {
                            op,
                            req,
                            route: route.clone(),
                            next_rev,
                        });
                    }
                    fx.push(DesktopEffect::OpenRoute { op, route });
                }
                Err(_) => {
                    {
                        let LeaseState::Owned(session) = &mut self.lease else {
                            return;
                        };
                        session.settings_op = None;
                    }
                    self.fail_playback_reopen(fx);
                    self.err(fx, conn, req, Code::Invalid);
                }
            },
            Snapshot::RollingBack { req } => {
                {
                    let LeaseState::Owned(session) = &mut self.lease else {
                        return;
                    };
                    session.settings_op = None;
                }
                self.err(fx, conn, req, Code::RouteConflict);
            }
            Snapshot::Voice { req, phase } => match result {
                Ok(()) => {
                    let mut ready = phase == PersistCommitPhase::BothReady;
                    let next_phase = match phase {
                        PersistCommitPhase::WaitingPersist | PersistCommitPhase::WaitingWorker => {
                            ready = true;
                            Some(PersistCommitPhase::BothReady)
                        }
                        PersistCommitPhase::BothReady => None,
                    };
                    if let Some(next) = next_phase
                        && let LeaseState::Owned(session) = &mut self.lease
                        && let Some(PendingSettingsOp::PersistingVoice { phase: current, .. }) =
                            &mut session.settings_op
                    {
                        *current = next;
                    }
                    if ready {
                        self.try_commit_settings(conn, fx);
                    }
                }
                Err(_) => {
                    {
                        let LeaseState::Owned(session) = &mut self.lease else {
                            return;
                        };
                        session.settings_op = None;
                    }
                    if phase != PersistCommitPhase::WaitingWorker {
                        fx.push(DesktopEffect::RetireVoiceWorker { op });
                    }
                    self.err(fx, conn, req, Code::Invalid);
                }
            },
            Snapshot::Preparing => {
                // Wrong phase: persist credit is only granted in the
                // persisting phase, never while PreparingVoice.
            }
            Snapshot::None => {}
        }
    }
    fn route_opened(&mut self, op: OpId, result: Result<(), Code>, fx: &mut Vec<DesktopEffect>) {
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
                self.complete_playback_reopen(fx);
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
                // Roll back the persisted settings to the pre-apply route
                // and revision, then answer RouteConflict.
                let previous_route = self.settings.route.clone();
                let previous_revision = self.settings.revision;
                {
                    let LeaseState::Owned(session) = &mut self.lease else {
                        return;
                    };
                    session.settings_op = Some(PendingSettingsOp::RollingBackRoute { op, req });
                }
                self.fail_playback_reopen(fx);
                let settings = self.persisted_with_route(previous_route, previous_revision);
                fx.push(DesktopEffect::PersistSettings { op, settings });
            }
        }
    }
    fn complete_playback_reopen(&mut self, fx: &mut Vec<DesktopEffect>) {
        enum Outcome {
            None,
            Started {
                conn: ConnId,
                req: ReqId,
                epoch: Epoch,
            },
            Failed {
                conn: ConnId,
                req: ReqId,
                code: Code,
            },
        }
        let outcome = {
            let LeaseState::Owned(session) = &mut self.lease else {
                return;
            };
            match session.playback {
                PlaybackSessionState::Reopening {
                    pending_start: Some((req, epoch)),
                    ..
                } => {
                    let conn = session.conn;
                    match session.session.start(Stream::Playback, epoch) {
                        Ok(()) => {
                            session.playback = PlaybackSessionState::Running { epoch };
                            Outcome::Started { conn, req, epoch }
                        }
                        Err(code) => {
                            session.playback = PlaybackSessionState::Stopped;
                            Outcome::Failed { conn, req, code }
                        }
                    }
                }
                _ => Outcome::None,
            }
        };
        match outcome {
            Outcome::Started { conn, req, epoch } => {
                fx.push(DesktopEffect::StartPlaybackStream { epoch });
                let status = self.status_message();
                self.reply(fx, conn, req, status);
            }
            Outcome::Failed { conn, req, code } => self.err(fx, conn, req, code),
            Outcome::None => {}
        }
    }

    fn fail_playback_reopen(&mut self, fx: &mut Vec<DesktopEffect>) {
        let superseded = {
            let LeaseState::Owned(session) = &mut self.lease else {
                return;
            };
            match session.playback {
                PlaybackSessionState::Reopening {
                    pending_start: Some((req, _)),
                    ..
                } => {
                    session.playback = PlaybackSessionState::Stopped;
                    Some((session.conn, req))
                }
                _ => None,
            }
        };
        if let Some((conn, req)) = superseded {
            self.err(fx, conn, req, Code::Busy);
        }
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
        // Phone A takes the lease so routes pushes have an owner too.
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
}
