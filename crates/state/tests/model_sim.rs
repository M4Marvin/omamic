//! Deterministic multi-peer adversarial simulator: one `DesktopCore` and
//! 2-3 `PhoneCore`s wired through an explicit effect/delivery queue over a
//! virtual clock. Every async completion can be reordered, delayed, or
//! failed deterministically. The invariant oracle runs after EVERY step.
use omamic_state::desktop::{
    DesktopConfig, DesktopCore, DesktopEffect, DesktopEvent, PERSIST_TIMEOUT_MS, PeerSourceId,
};
use omamic_state::pairing_uri::PairingToken;
use omamic_state::phone::{
    ActiveDirections, AudioIntent, AudioPathPrefs, AudioRouteConfig, CONNECT_DEADLINE_MS,
    DirectionView, HardwareAudioState, PairTrust, PairingView, PhoneCore, PhoneEffect, PhoneEvent,
};
use omamic_state::registry::{PhoneRegistry, SavedDesktop};
use omamic_state::trust::TrustStore;
use omamic_state::types::{
    CertDer, CloseCode, Code, ConnId, DeviceId, DisplayName, Endpoint, EndpointList, EndpointText,
    Epoch, Failure, Fingerprint, Generation, MonoMs, OpId, PairToken, PersistedSettings,
    PlatformText, ReqId, Revision, Route, Stream, Suppression, SuppressionList, UnixSecs,
    VoiceRuntime, VoiceSettings,
};
use omamic_state::wire::{
    ClientMessage, ClientRecord, PairFinalOutcome, ServerPush, ServerRecord, ServerReply,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::SocketAddr;

fn cert(bytes: &[u8]) -> CertDer {
    CertDer::new(bytes.to_vec()).expect("test cert")
}
fn addr(text: &str) -> SocketAddr {
    text.parse().expect("test addr")
}
fn display(text: &str) -> DisplayName {
    DisplayName::new(text).expect("test name")
}
fn endpoint_text(text: &str) -> EndpointText {
    EndpointText::new(text).expect("test endpoint text")
}
const DESKTOP_ADDR: &str = "192.0.2.1:47165";

#[derive(Clone, Debug)]
enum Delivery {
    ToDesktop(DesktopEvent),
    ToPhone(usize, PhoneEvent),
}

#[derive(Clone, Debug)]
enum Action {
    UserStart {
        phone: usize,
        takeover: Option<Generation>,
        mic: bool,
        muted: bool,
        playback: bool,
    },
    UserStop {
        phone: usize,
    },
    UserSetMuted {
        phone: usize,
        muted: bool,
    },
    UserConnect {
        phone: usize,
    },
    UserDisconnect {
        phone: usize,
    },
    UserCancelPair {
        phone: usize,
    },
    AudioPathChange {
        phone: usize,
        input: i32,
        source: i32,
        output: i32,
        raw_supported: bool,
    },
    UserSelect {
        phone: usize,
        fingerprint: Fingerprint,
    },
    UserForget {
        phone: usize,
        fingerprint: Fingerprint,
    },
    Discover {
        phone: usize,
        fingerprint: Fingerprint,
        endpoint: SocketAddr,
    },
    ApplyVoice {
        phone: usize,
        voice: VoiceSettings,
    },
    ApplyRoute {
        phone: usize,
    },
    Refresh {
        phone: usize,
    },
    Advance {
        ms: u64,
    },
    DisconnectPhone {
        phone: usize,
    },
    DesktopForget {
        cert: CertDer,
    },
    PairStart {
        phone: usize,
    },
    PairStartTofu {
        phone: usize,
    },
    AudioFault {
        phone: usize,
        mic: bool,
    },
    AudioDeviceChanged {
        phone: usize,
    },
    ConnFail {
        phone: usize,
    },
    HandoffFail {
        phone: usize,
    },
    DisconnectCode {
        phone: usize,
        kind: u8,
    },
    DesktopStorageFailed,
    DesktopForgetAll,
    QrClear,
    RttUpdate {
        phone: usize,
    },
    OutputsChanged,
    MicAvailability {
        available: bool,
    },
    VoiceRuntime {
        scenario: u8,
    },
    CaptureFault,
    MicStreamFailed,
    PlaybackStreamFailed,
    StreamFaultedMic,
    AudioPumpFailed,
    PowerSuspend,
    PowerResume,
    ForgePairReveal {
        phone: usize,
        nonce: [u8; 32],
    },
    RawSettingsPersisted {
        op: OpId,
    },
    PairConfirm {
        phone: usize,
        accepted: bool,
    },
    QrIssue {
        token: PairToken,
        expires_in_ms: u64,
    },
    SetDesktopEndpoint {
        endpoint: SocketAddr,
    },
}

#[derive(Clone, Copy, Debug, Default)]
struct HwShadow {
    open_mic: bool,
    open_playback: bool,
}

struct Sim {
    desktop: DesktopCore,
    phones: Vec<PhoneCore>,
    phone_certs: Vec<CertDer>,
    desktop_cert: CertDer,
    desktop_endpoint: SocketAddr,
    now_ms: u64,
    wall_secs: u64,
    queue: VecDeque<Delivery>,
    next_conn: u64,
    conn_phone: BTreeMap<ConnId, usize>,
    closing_conns: BTreeSet<ConnId>,
    workers: BTreeMap<OpId, Option<VoiceSettings>>,
    worker_trace: Vec<String>,
    event_trace: Vec<String>,
    live_worker: Option<(OpId, VoiceSettings)>,
    last_worker_op: Option<OpId>,
    shadow_voice_runtime: VoiceRuntime,
    pending_persists: BTreeMap<OpId, PersistedSettings>,
    acked_persists: BTreeMap<OpId, PersistedSettings>,
    mic_worker_ops: BTreeSet<OpId>,
    last_revision: Revision,
    untrusted_pair_in_progress: Vec<bool>,
    open_connection_log: Vec<(usize, SocketAddr)>,
    open_audio_counts: Vec<usize>,
    last_connect_op: Vec<OpId>,
    conn_connect_op: BTreeMap<ConnId, OpId>,
    prepare_ops: Vec<OpId>,
    fault_next_worker_failed: bool,
    drop_next_audio_opened: bool,
    drop_next_audio_closed: bool,
    drop_next_pair_final: bool,
    partial_next_audio_open: bool,
    shadow_persisted: Option<PersistedSettings>,
    initial_persisted: PersistedSettings,
    hw_owner_session: Option<OpId>,
    hw_owner_conn: Option<ConnId>,
    phone_hw: Vec<HwShadow>,
    real_phone_hw: Vec<HwShadow>,
    pending_hw_open: BTreeMap<(usize, OpId), (bool, bool)>,
    last_blob: Vec<Option<Vec<u8>>>,
    persist_seqs: Vec<Vec<u64>>,
    wire_log: Vec<(usize, ClientMessage)>,
    server_log: Vec<(usize, ServerRecord)>,
    desktop_closes: Vec<(ConnId, CloseCode)>,
    verified: Vec<BTreeMap<Fingerprint, BTreeSet<SocketAddr>>>,
    established: BTreeSet<ConnId>,
    fault_next_settings: bool,
    fault_next_trust: bool,
    decline_next_human: bool,
    pair_tokens: Vec<Option<PairToken>>,
    pair_counter: u64,
    rng: u64,
    handled: Vec<bool>,
    last_snap_version: Vec<u64>,
    last_generation: u64,
    close_codes_seen: BTreeSet<u32>,
    desktop_close_codes_seen: BTreeSet<u32>,
    saw_audio_fault: bool,
    saw_settings_persist_err: bool,
    saw_trust_persist_err: bool,
    saw_handover_timeout: bool,
    saw_pairing_decline_or_expire: bool,
    sim_mic_running: Option<Epoch>,
    sim_playback_running: Option<Epoch>,
    pending_mic: Option<(ConnId, OpId, Epoch)>,
    pending_playback: Option<(ConnId, OpId, Epoch)>,
}

impl Sim {
    fn new(phone_count: usize, paired: &[bool], extra_trust: u8) -> Self {
        let desktop_cert = cert(&[77]);
        let phone_certs: Vec<CertDer> = (0..phone_count).map(|i| cert(&[100 + i as u8])).collect();
        let mut trust = TrustStore::new();
        for (index, is_paired) in paired.iter().enumerate() {
            if *is_paired {
                trust = trust
                    .approve(
                        &phone_certs[index],
                        &display(&format!("Phone {index}")),
                        UnixSecs(0),
                        None,
                    )
                    .expect("seed trust");
            }
        }
        for extra in 0..extra_trust {
            trust = trust
                .approve(&cert(&[200 + extra]), &display("Extra"), UnixSecs(0), None)
                .expect("seed extra trust");
        }
        let persisted = PersistedSettings {
            revision: Revision(0),
            route: Route::Mirror { name: None },
            label: None,
            voice: VoiceSettings::default(),
            saved_trusted: true,
            check_updates: true,
        };
        let desktop = DesktopCore::new(
            DesktopConfig {
                desktop_cert: desktop_cert.clone(),
                mic_available: true,
                voice_runtime: VoiceRuntime::Off,
                trusted_mode: false,
                platform: PlatformText::new("Linux").unwrap(),
                name: endpoint_text("Studio PC"),
                endpoints: EndpointList::new(vec![Endpoint {
                    name: endpoint_text("out"),
                    label: endpoint_text("Out"),
                }])
                .unwrap(),
                suppression_algorithms: SuppressionList::new(vec![
                    Suppression::Rnnoise,
                    Suppression::DeepFilterNet,
                ])
                .unwrap(),
                persisted: persisted.clone(),
            },
            trust,
        );
        let phones = phone_certs
            .iter()
            .enumerate()
            .map(|(index, phone_cert)| {
                let mut registry = PhoneRegistry::new(phone_cert.clone(), vec![9]).unwrap();
                if paired.get(index).copied().unwrap_or(false) {
                    registry
                        .remember(
                            SavedDesktop::new(
                                display("Studio PC"),
                                desktop_cert.clone(),
                                addr(DESKTOP_ADDR),
                            )
                            .unwrap(),
                        )
                        .unwrap();
                }
                PhoneCore::new(0, registry, index as u64)
            })
            .collect();
        Self {
            desktop,
            phones,
            phone_certs,
            desktop_cert,
            desktop_endpoint: addr(DESKTOP_ADDR),
            now_ms: 0,
            wall_secs: 1_700_000_000,
            queue: VecDeque::new(),
            next_conn: 0,
            conn_phone: BTreeMap::new(),
            closing_conns: BTreeSet::new(),
            workers: BTreeMap::new(),
            worker_trace: Vec::new(),
            event_trace: Vec::new(),
            live_worker: None,
            last_worker_op: None,
            shadow_voice_runtime: VoiceRuntime::Off,
            pending_persists: BTreeMap::new(),
            acked_persists: BTreeMap::new(),
            mic_worker_ops: BTreeSet::new(),
            last_revision: Revision(0),
            untrusted_pair_in_progress: vec![false; phone_count],
            open_connection_log: Vec::new(),
            open_audio_counts: vec![0; phone_count],
            last_connect_op: vec![OpId(0); phone_count],
            conn_connect_op: BTreeMap::new(),
            prepare_ops: Vec::new(),
            fault_next_worker_failed: false,
            drop_next_audio_opened: false,
            drop_next_audio_closed: false,
            drop_next_pair_final: false,
            partial_next_audio_open: false,
            shadow_persisted: None,
            initial_persisted: persisted,
            hw_owner_session: None,
            hw_owner_conn: None,
            phone_hw: vec![HwShadow::default(); phone_count],
            real_phone_hw: vec![HwShadow::default(); phone_count],
            pending_hw_open: BTreeMap::new(),
            last_blob: vec![None; phone_count],
            persist_seqs: vec![Vec::new(); phone_count],
            wire_log: Vec::new(),
            server_log: Vec::new(),
            desktop_closes: Vec::new(),
            verified: (0..phone_count)
                .map(|index| {
                    let mut verified = BTreeMap::new();
                    if paired.get(index).copied().unwrap_or(false) {
                        verified
                            .entry(cert(&[77]).fingerprint())
                            .or_insert_with(BTreeSet::new)
                            .insert(addr(DESKTOP_ADDR));
                    }
                    verified
                })
                .collect(),
            established: BTreeSet::new(),
            fault_next_settings: false,
            fault_next_trust: false,
            decline_next_human: false,
            pair_tokens: vec![None; phone_count],
            pair_counter: 0,
            rng: 0x1234_5678_9abc_def1,
            handled: vec![false; phone_count],
            last_snap_version: vec![0; phone_count],
            last_generation: 0,
            close_codes_seen: BTreeSet::new(),
            desktop_close_codes_seen: BTreeSet::new(),
            saw_audio_fault: false,
            saw_settings_persist_err: false,
            saw_trust_persist_err: false,
            saw_handover_timeout: false,
            saw_pairing_decline_or_expire: false,
            sim_mic_running: None,
            sim_playback_running: None,
            pending_mic: None,
            pending_playback: None,
        }
    }

    fn now(&self) -> MonoMs {
        MonoMs(self.now_ms)
    }
    fn wall(&self) -> UnixSecs {
        UnixSecs(self.wall_secs)
    }
    fn rng_next(&mut self) -> u64 {
        // splitmix64
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn alloc_conn(&mut self) -> ConnId {
        self.next_conn += 1;
        ConnId(self.next_conn)
    }

    fn close_conn_both_sides(&mut self, conn: ConnId, code: CloseCode) {
        self.close_codes_seen.insert(code.wire_value());
        if !self.closing_conns.insert(conn) {
            return;
        }
        if let Some(&phone) = self.conn_phone.get(&conn) {
            self.queue
                .push_back(Delivery::ToDesktop(DesktopEvent::Disconnected { conn }));
            if self.established.remove(&conn) {
                self.queue.push_back(Delivery::ToPhone(
                    phone,
                    PhoneEvent::Disconnected { conn, code },
                ));
            } else {
                let op = self
                    .conn_connect_op
                    .get(&conn)
                    .copied()
                    .unwrap_or(self.last_connect_op[phone]);
                self.queue.push_back(Delivery::ToPhone(
                    phone,
                    PhoneEvent::ConnectionFailed {
                        op,
                        failure: omamic_state::types::Failure::Cancelled,
                    },
                ));
            }
        } else {
            self.closing_conns.remove(&conn);
        }
    }

    fn process_desktop_effects(&mut self, effects: Vec<DesktopEffect>) {
        for effect in effects {
            match effect {
                DesktopEffect::Send { conn, record } => {
                    if let ServerRecord::Push {
                        message: ServerPush::DesktopRoutes(routes),
                    } = &record
                        && let Some(runtime) = routes.voice_runtime
                    {
                        self.shadow_voice_runtime = runtime;
                    }
                    let owned_by_self = match &record {
                        ServerRecord::Reply {
                            message: ServerReply::Ownership(ownership),
                            ..
                        } => ownership.owned_by_self(),
                        ServerRecord::Push {
                            message: ServerPush::Ownership(ownership),
                        } => ownership.owned_by_self(),
                        _ => false,
                    };
                    if owned_by_self {
                        assert_eq!(
                            self.hw_owner_conn,
                            Some(conn),
                            "OwnedBySelf sent while deposed owner's hardware is unreleased"
                        );
                    }
                    if let Some(&phone) = self.conn_phone.get(&conn)
                        && !self.closing_conns.contains(&conn)
                    {
                        self.server_log.push((phone, record.clone()));
                        self.queue.push_back(Delivery::ToPhone(
                            phone,
                            PhoneEvent::RpcReply { conn, record },
                        ));
                    }
                }
                DesktopEffect::CloseConnection { conn, code } => {
                    self.desktop_close_codes_seen.insert(code.wire_value());
                    self.desktop_closes.push((conn, code));
                    if self.pending_mic.is_some_and(|(owner, _, _)| owner == conn) {
                        self.pending_mic = None;
                    }
                    if self
                        .pending_playback
                        .is_some_and(|(owner, _, _)| owner == conn)
                    {
                        self.pending_playback = None;
                    }
                    self.close_conn_both_sides(conn, code)
                }
                DesktopEffect::RequestHumanApproval { op, .. } => {
                    if self.decline_next_human {
                        self.decline_next_human = false;
                        self.queue
                            .push_back(Delivery::ToDesktop(DesktopEvent::HumanDeclined { op }));
                    } else {
                        self.queue
                            .push_back(Delivery::ToDesktop(DesktopEvent::HumanApproved { op }));
                    }
                }
                DesktopEffect::CancelHumanApproval { .. } => {}
                DesktopEffect::PersistTrust { op, .. } => {
                    let result = if self.fault_next_trust {
                        self.fault_next_trust = false;
                        self.saw_trust_persist_err = true;
                        Err(Code::Busy)
                    } else {
                        Ok(())
                    };
                    self.queue
                        .push_back(Delivery::ToDesktop(DesktopEvent::TrustPersisted {
                            op,
                            result,
                        }));
                }
                DesktopEffect::OpenRoute { op, .. } => {
                    self.queue
                        .push_back(Delivery::ToDesktop(DesktopEvent::RouteOpened {
                            op,
                            result: Ok(()),
                        }));
                }
                DesktopEffect::PersistSettings { op, settings } => {
                    self.pending_persists.insert(op, settings);
                    let result = if self.fault_next_settings {
                        self.fault_next_settings = false;
                        self.saw_settings_persist_err = true;
                        Err(Code::Busy)
                    } else {
                        Ok(())
                    };
                    self.queue
                        .push_back(Delivery::ToDesktop(DesktopEvent::SettingsPersisted {
                            op,
                            result,
                        }));
                }
                DesktopEffect::SpawnVoiceWorker { op, voice, .. } => {
                    self.worker_trace.push(format!(
                        "spawn {op:?} desk_mic={:?}",
                        self.desktop.snapshot().running.mic
                    ));
                    self.workers.insert(op, Some(voice));
                    self.mic_worker_ops.insert(op);
                    // Live tracking is effect-driven only: the spawn
                    // effect itself promotes this worker. Failure and
                    // retire effects clear it again.
                    self.live_worker = Some((op, voice));
                    self.last_worker_op = Some(op);
                    if self.fault_next_worker_failed {
                        self.fault_next_worker_failed = false;
                        self.queue
                            .push_back(Delivery::ToDesktop(DesktopEvent::MicWorkerFailed { op }));
                    } else {
                        self.queue
                            .push_back(Delivery::ToDesktop(DesktopEvent::MicWorkerReady { op }));
                    }
                }
                DesktopEffect::PrepareVoiceWorker { op, voice } => {
                    self.worker_trace.push(format!("prepare {op:?}"));
                    self.workers.insert(op, Some(voice));
                    self.prepare_ops.push(op);
                    if self.fault_next_worker_failed {
                        self.fault_next_worker_failed = false;
                        self.queue
                            .push_back(Delivery::ToDesktop(DesktopEvent::MicWorkerFailed { op }));
                    } else {
                        self.queue
                            .push_back(Delivery::ToDesktop(DesktopEvent::MicWorkerReady { op }));
                    }
                }
                DesktopEffect::ConfigureVoiceWorker { op, voice } => {
                    assert_eq!(
                        self.live_worker.map(|(live_op, _)| live_op),
                        Some(op),
                        "ConfigureVoiceWorker for non-live worker: {:?}",
                        op
                    );
                    self.workers.insert(op, Some(voice));
                    self.live_worker = Some((op, voice));
                }
                DesktopEffect::GenerateServerNonce { op } => {
                    self.pair_counter += 1;
                    let mut nonce = [0u8; 32];
                    let mixed = self.rng_next()
                        ^ op.0.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                        ^ self.pair_counter;
                    nonce[..8].copy_from_slice(&mixed.to_be_bytes());
                    nonce[8..16].copy_from_slice(&op.0.to_be_bytes());
                    if nonce == [0u8; 32] {
                        nonce[0] = 1;
                    }
                    self.queue
                        .push_back(Delivery::ToDesktop(DesktopEvent::ServerNonceGenerated {
                            op,
                            nonce,
                        }));
                }
                DesktopEffect::ForceResetAudioHardware { session_op } => {
                    self.saw_handover_timeout = true;
                    self.queue.push_back(Delivery::ToDesktop(
                        DesktopEvent::AudioHardwareReleased { session_op },
                    ));
                }
                DesktopEffect::RetireVoiceWorker { op } => {
                    self.worker_trace.push(format!(
                        "retire {op:?} desk_mic={:?}",
                        self.desktop.snapshot().running.mic
                    ));
                    self.workers.remove(&op);
                    self.mic_worker_ops.remove(&op);
                    if self.live_worker.is_some_and(|(live_op, _)| live_op == op) {
                        self.live_worker = None;
                    }
                }
                DesktopEffect::SwapVoiceWorker { op } => {
                    self.worker_trace.push(format!("swap {op:?}"));
                    // The swapped worker's voice arrived with its earlier
                    // PrepareVoiceWorker effect; never peek at the core
                    // snapshot to reconstruct shadow state.
                    if let Some(Some(voice)) = self.workers.get(&op).copied() {
                        if let Some((old_op, _)) = self.live_worker
                            && old_op != op
                        {
                            self.workers.remove(&old_op);
                            self.mic_worker_ops.remove(&old_op);
                        }
                        self.mic_worker_ops.insert(op);
                        self.live_worker = Some((op, voice));
                        self.last_worker_op = Some(op);
                    }
                }
                DesktopEffect::StartMicStream { op, epoch, .. } => {
                    assert!(
                        self.pending_mic.is_none(),
                        "duplicate StartMicStream while a mic ack is pending: {:?}",
                        self.pending_mic
                    );
                    let owner = self
                        .desktop
                        .snapshot()
                        .lease_owner
                        .expect("mic stream start has an owning session");
                    // The shadow moves only when the ack is delivered:
                    // until then the core still shows the previous epoch.
                    self.pending_mic = Some((owner, op, epoch));
                    self.queue
                        .push_back(Delivery::ToDesktop(DesktopEvent::MicStreamStarted {
                            op,
                            result: Ok(()),
                        }));
                }
                DesktopEffect::StopMicStream => {
                    self.sim_mic_running = None;
                    self.pending_mic = None;
                }
                DesktopEffect::StartPlaybackStream { op, epoch } => {
                    assert!(
                        self.pending_playback.is_none(),
                        "duplicate StartPlaybackStream while a playback ack is pending: {:?}",
                        self.pending_playback
                    );
                    let owner = self
                        .desktop
                        .snapshot()
                        .lease_owner
                        .expect("playback stream start has an owning session");
                    self.pending_playback = Some((owner, op, epoch));
                    self.queue.push_back(Delivery::ToDesktop(
                        DesktopEvent::PlaybackStreamStarted { op, result: Ok(()) },
                    ));
                }
                DesktopEffect::StopPlaybackStream => {
                    self.sim_playback_running = None;
                    self.pending_playback = None;
                }
                DesktopEffect::AcquireAudioHardware { session_op } => {
                    assert!(
                        self.hw_owner_session.is_none(),
                        "hardware grant overwrites live owner session {:?} with {session_op:?}",
                        self.hw_owner_session
                    );
                    self.hw_owner_session = Some(session_op);
                    let snapshot = self.desktop.snapshot();
                    self.hw_owner_conn = snapshot.lease_owner;
                }
                DesktopEffect::ReleaseAudioHardware { session_op } => {
                    let departing = self.hw_owner_conn;
                    if let Some((owner, _, _)) = self.pending_mic {
                        assert_eq!(
                            Some(owner),
                            departing,
                            "pending mic ack must belong to the departing lease"
                        );
                        self.pending_mic = None;
                    }
                    if let Some((owner, _, _)) = self.pending_playback {
                        assert_eq!(
                            Some(owner),
                            departing,
                            "pending playback ack must belong to the departing lease"
                        );
                        self.pending_playback = None;
                    }
                    self.queue.push_back(Delivery::ToDesktop(
                        DesktopEvent::AudioHardwareReleased { session_op },
                    ));
                }
                DesktopEffect::ResumeNetworkAndAudio => {}
            }
        }
    }

    fn process_phone_effects(&mut self, phone: usize, effects: Vec<PhoneEffect>) {
        for effect in effects {
            match effect {
                PhoneEffect::SendWire { conn, record } => {
                    self.wire_log.push((phone, record.message.clone()));
                    if self.conn_phone.contains_key(&conn) && !self.closing_conns.contains(&conn) {
                        self.queue
                            .push_back(Delivery::ToDesktop(DesktopEvent::WireIn { conn, record }));
                    }
                }
                PhoneEffect::OpenConnection {
                    op,
                    endpoint,
                    tls: _,
                } => {
                    self.open_connection_log.push((phone, endpoint));
                    self.last_connect_op[phone] = op;
                    let conn = self.alloc_conn();
                    self.conn_phone.insert(conn, phone);
                    self.conn_connect_op.insert(conn, op);
                    self.queue
                        .push_back(Delivery::ToDesktop(DesktopEvent::ConnectionOpened {
                            conn,
                            cert: self.phone_certs[phone].clone(),
                            source: PeerSourceId(phone as u64 + 1),
                        }));
                    self.queue.push_back(Delivery::ToDesktop(
                        DesktopEvent::ConnectionAuthenticated { conn },
                    ));
                    self.queue.push_back(Delivery::ToPhone(
                        phone,
                        PhoneEvent::Connected {
                            conn,
                            op,
                            verified_cert: self.desktop_cert.clone(),
                            endpoint: self.desktop_endpoint,
                        },
                    ));
                }
                PhoneEffect::CloseConnection { conn } => {
                    self.close_conn_both_sides(conn, CloseCode::Ended)
                }
                PhoneEffect::CancelDial { op } => {
                    self.event_trace
                        .push(format!("cancel-dial p{phone} {op:?}"));
                }
                PhoneEffect::OpenAudio {
                    op,
                    want_mic,
                    want_playback,
                    config: _,
                } => {
                    self.open_audio_counts[phone] += 1;
                    let has_mic = if self.partial_next_audio_open && want_mic {
                        self.partial_next_audio_open = false;
                        false
                    } else {
                        want_mic
                    };
                    self.pending_hw_open
                        .insert((phone, op), (has_mic, want_playback));
                    self.real_phone_hw[phone] = HwShadow {
                        open_mic: has_mic,
                        open_playback: want_playback,
                    };
                    self.queue.push_back(Delivery::ToPhone(
                        phone,
                        PhoneEvent::AudioOpened {
                            op,
                            has_mic,
                            has_playback: want_playback,
                        },
                    ));
                }
                PhoneEffect::CloseAudio { op } => {
                    self.queue
                        .push_back(Delivery::ToPhone(phone, PhoneEvent::AudioClosed { op }));
                }
                PhoneEffect::PersistRegistry { seq, blob } => {
                    self.last_blob[phone] = Some(blob);
                    self.persist_seqs[phone].push(seq);
                }
            }
        }
    }

    fn deliver_one(&mut self) -> bool {
        let Some(delivery) = self.queue.pop_front() else {
            return false;
        };
        self.deliver(delivery);
        self.oracle();
        true
    }

    fn deliver(&mut self, delivery: Delivery) {
        match delivery {
            Delivery::ToDesktop(event) => {
                self.worker_trace.push(format!("to-desktop {event:?}"));
                match &event {
                    DesktopEvent::SettingsPersisted { op, result } => {
                        if let Some(settings) = self.pending_persists.remove(op)
                            && result.is_ok()
                        {
                            self.acked_persists.insert(*op, settings);
                        }
                    }
                    DesktopEvent::AudioHardwareReleased { session_op } => {
                        if self.hw_owner_session == Some(*session_op) {
                            self.hw_owner_session = None;
                            self.hw_owner_conn = None;
                        }
                    }
                    DesktopEvent::MicWorkerReady { op } => {
                        self.worker_trace.push(format!(
                            "ready-deliver {op:?} desk_mic={:?} lease={:?}",
                            self.desktop.snapshot().running.mic,
                            self.desktop.snapshot().lease_owner
                        ));
                        let _ = op; // voice already arrived with the spawn effect
                    }
                    DesktopEvent::MicWorkerFailed { op } => {
                        self.workers.remove(op);
                        self.mic_worker_ops.remove(op);
                        if self.live_worker.is_some_and(|(live_op, _)| live_op == *op) {
                            self.live_worker = None;
                        }
                    }
                    DesktopEvent::Disconnected { conn } => {
                        if self.pending_mic.is_some_and(|(owner, _, _)| owner == *conn) {
                            self.pending_mic = None;
                        }
                        if self
                            .pending_playback
                            .is_some_and(|(owner, _, _)| owner == *conn)
                        {
                            self.pending_playback = None;
                        }
                    }
                    _ => {}
                }
                let disconnected = match &event {
                    DesktopEvent::Disconnected { conn } => Some(*conn),
                    _ => None,
                };
                let stream_ack = match &event {
                    DesktopEvent::MicStreamStarted { op, result } => Some((true, *op, *result)),
                    DesktopEvent::PlaybackStreamStarted { op, result } => {
                        Some((false, *op, *result))
                    }
                    _ => None,
                };
                let running_before = match &stream_ack {
                    Some((mic, _, _)) => {
                        let snapshot = self.desktop.snapshot();
                        if *mic {
                            snapshot.running.mic
                        } else {
                            snapshot.running.playback
                        }
                    }
                    None => None,
                };
                let now = self.now();
                let wall = self.wall();
                let effects = self.desktop.handle(now, wall, event);
                if let Some(conn) = disconnected {
                    self.conn_phone.remove(&conn);
                    self.closing_conns.remove(&conn);
                }
                let committed = self.desktop.snapshot().persisted;
                if let Some((op, settings)) = self
                    .acked_persists
                    .iter()
                    .find(|(_, settings)| **settings == committed)
                    .map(|(op, settings)| (*op, settings.clone()))
                {
                    self.shadow_persisted = Some(settings);
                    self.acked_persists.remove(&op);
                }
                if let Some((mic, op, result)) = stream_ack {
                    let snapshot = self.desktop.snapshot();
                    let running = if mic {
                        snapshot.running.mic
                    } else {
                        snapshot.running.playback
                    };
                    let entry = if mic {
                        self.pending_mic
                    } else {
                        self.pending_playback
                    };
                    if let Some((owner, pending_op, epoch)) = entry {
                        if pending_op == op {
                            assert_eq!(
                                snapshot.lease_owner,
                                Some(owner),
                                "{} stream ack owner must match the current lease owner",
                                if mic { "mic" } else { "playback" }
                            );
                            if result.is_ok() {
                                let stream = if mic { "Mic" } else { "Playback" };
                                let state = if mic { "mic" } else { "playback" };
                                assert_eq!(
                                    running,
                                    Some(epoch),
                                    "valid Ok {stream}StreamStarted ack must start {state} at expected epoch"
                                );
                            }
                            let started = result.is_ok();
                            if mic {
                                self.pending_mic = None;
                                self.sim_mic_running = started.then_some(epoch);
                            } else {
                                self.pending_playback = None;
                                self.sim_playback_running = started.then_some(epoch);
                            }
                        } else {
                            assert_eq!(
                                running,
                                running_before,
                                "{}StreamStarted with mismatched op must not mutate running state",
                                if mic { "Mic" } else { "Playback" }
                            );
                        }
                    }
                }
                self.process_desktop_effects(effects);
                let trusted = self.desktop.snapshot().trusted_fingerprints;
                for (index, cert) in self.phone_certs.iter().enumerate() {
                    if trusted.contains(&cert.fingerprint()) {
                        self.untrusted_pair_in_progress[index] = false;
                    }
                }
            }
            Delivery::ToPhone(phone, event) => {
                // A Connected for a connection the simulator already closed
                // is stale by construction; the runtime would never deliver it.
                if matches!(
                    event,
                    PhoneEvent::Connected { .. } | PhoneEvent::HandoffConnected { .. }
                ) && !matches!(
                    &event,
                    PhoneEvent::Connected { conn, .. } | PhoneEvent::HandoffConnected { conn, .. }
                        if self.conn_phone.contains_key(conn)
                            && !self.closing_conns.contains(conn)
                ) {
                    return;
                }
                if matches!(event, PhoneEvent::AudioClosed { .. }) {
                    // The actor executes the close before delivering AudioClosed;
                    // even a dropped callback leaves the hardware closed.
                    self.real_phone_hw[phone] = HwShadow::default();
                }
                if let PhoneEvent::RpcReply { record, .. } = &event
                    && matches!(
                        record,
                        ServerRecord::Reply {
                            message: ServerReply::PairFinal { .. },
                            ..
                        } | ServerRecord::Push {
                            message: ServerPush::PairFinal { .. }
                        }
                    )
                    && self.drop_next_pair_final
                {
                    self.drop_next_pair_final = false;
                    return;
                }
                match &event {
                    PhoneEvent::AudioOpened { .. } if self.drop_next_audio_opened => {
                        self.drop_next_audio_opened = false;
                        return;
                    }
                    PhoneEvent::AudioClosed { .. } if self.drop_next_audio_closed => {
                        self.drop_next_audio_closed = false;
                        return;
                    }
                    _ => {}
                }
                let mut tag = match &event {
                    PhoneEvent::RpcReply { record, .. } => match record {
                        ServerRecord::Reply { message, .. } => format!("reply {message:?}"),
                        ServerRecord::Push { message } => format!("push {message:?}"),
                    },
                    other => format!("{other:?}"),
                };
                tag.truncate(160);
                self.event_trace.push(format!("deliver p{phone} {tag}"));
                match &event {
                    PhoneEvent::RpcReply { conn: _, record } => {
                        self.intercept_server_record(phone, record)
                    }
                    PhoneEvent::Connected {
                        conn,
                        verified_cert,
                        endpoint,
                        ..
                    } => {
                        self.established.insert(*conn);
                        let fingerprint = verified_cert.fingerprint();
                        self.verified[phone]
                            .entry(fingerprint)
                            .or_default()
                            .insert(*endpoint);
                    }
                    PhoneEvent::AudioOpened {
                        op,
                        has_mic,
                        has_playback,
                    } => {
                        self.pending_hw_open.remove(&(phone, *op));
                        self.phone_hw[phone] = HwShadow {
                            open_mic: *has_mic,
                            open_playback: *has_playback,
                        };
                    }
                    PhoneEvent::AudioClosed { .. } => {
                        self.phone_hw[phone] = HwShadow::default();
                    }
                    _ => {}
                }
                self.handled[phone] = true;
                let now = self.now();
                let is_audio_fault = matches!(event, PhoneEvent::AudioFault { .. });
                let effects = self.phones[phone].handle(now, event);
                if is_audio_fault {
                    self.saw_audio_fault = true;
                }
                self.process_phone_effects(phone, effects);
            }
        }
    }

    fn intercept_server_record(&mut self, phone: usize, record: &ServerRecord) {
        let outcome = match record {
            ServerRecord::Reply {
                message: ServerReply::PairFinal { outcome, .. },
                ..
            } => Some(*outcome),
            ServerRecord::Push {
                message: ServerPush::PairFinal { outcome, .. },
            } => Some(*outcome),
            _ => None,
        };
        if let Some(outcome) = outcome {
            if outcome == PairFinalOutcome::Committed {
                self.untrusted_pair_in_progress[phone] = false;
                self.verified[phone]
                    .entry(self.desktop_cert.fingerprint())
                    .or_default()
                    .insert(self.desktop_endpoint);
            } else if matches!(
                outcome,
                PairFinalOutcome::Declined
                    | PairFinalOutcome::Expired
                    | PairFinalOutcome::Cancelled
            ) {
                self.saw_pairing_decline_or_expire = true;
            }
        }
    }

    fn deliver_all(&mut self) {
        let mut steps = 0;
        while self.deliver_one() {
            steps += 1;
            assert!(steps < 100_000, "delivery queue did not quiesce");
        }
    }

    fn deliver_random_one(&mut self) -> bool {
        if self.queue.is_empty() {
            return false;
        }
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        enum StreamKey {
            DesktopConn(ConnId),
            PhoneConn(usize, ConnId),
            PhoneAudio(usize),
            DesktopPersist,
            DesktopHardware,
        }
        fn stream_key(delivery: &Delivery) -> Option<StreamKey> {
            match delivery {
                Delivery::ToDesktop(event) => match event {
                    DesktopEvent::ConnectionOpened { conn, .. }
                    | DesktopEvent::ConnectionAuthenticated { conn }
                    | DesktopEvent::WireIn { conn, .. }
                    | DesktopEvent::Disconnected { conn } => Some(StreamKey::DesktopConn(*conn)),
                    DesktopEvent::TrustPersisted { .. }
                    | DesktopEvent::TrustTouchPersisted { .. }
                    | DesktopEvent::SettingsPersisted { .. } => Some(StreamKey::DesktopPersist),
                    DesktopEvent::AudioHardwareReleased { .. } => Some(StreamKey::DesktopHardware),
                    _ => None,
                },
                Delivery::ToPhone(phone, event) => match event {
                    PhoneEvent::Connected { conn, .. }
                    | PhoneEvent::HandoffConnected { conn, .. }
                    | PhoneEvent::Disconnected { conn, .. }
                    | PhoneEvent::RpcReply { conn, .. } => {
                        Some(StreamKey::PhoneConn(*phone, *conn))
                    }
                    PhoneEvent::AudioOpened { .. }
                    | PhoneEvent::AudioOpenFailed { .. }
                    | PhoneEvent::AudioClosed { .. } => Some(StreamKey::PhoneAudio(*phone)),
                    _ => None,
                },
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut eligible: Vec<usize> = Vec::new();
        for (index, delivery) in self.queue.iter().enumerate() {
            match stream_key(delivery) {
                Some(key) => {
                    if seen.insert(key) {
                        eligible.push(index);
                    }
                }
                None => eligible.push(index),
            }
        }
        let pick = eligible[(self.rng_next() % eligible.len() as u64) as usize];
        let delivery = self.queue.remove(pick).expect("index in range");
        self.deliver(delivery);
        self.oracle();
        true
    }

    fn deliver_except(&mut self, skip: impl Fn(&Delivery) -> bool) {
        while let Some(position) = self.queue.iter().position(|d| !skip(d)) {
            let delivery = self.queue.remove(position).expect("position in range");
            self.deliver(delivery);
            self.oracle();
        }
    }

    fn act(&mut self, action: Action) {
        self.event_trace.push(format!("act {action:?}"));
        match action {
            Action::UserStart {
                phone,
                takeover,
                mic,
                muted,
                playback,
            } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(
                    now,
                    PhoneEvent::UserStart {
                        takeover,
                        mic,
                        muted,
                        playback,
                        config: AudioRouteConfig {
                            path: AudioPathPrefs::default(),
                        },
                    },
                );
                self.process_phone_effects(phone, fx);
            }
            Action::UserStop { phone } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(now, PhoneEvent::UserStop);
                self.process_phone_effects(phone, fx);
            }
            Action::UserSetMuted { phone, muted } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(now, PhoneEvent::UserSetMuted { muted });
                self.process_phone_effects(phone, fx);
            }
            Action::UserConnect { phone } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(now, PhoneEvent::UserConnect);
                self.process_phone_effects(phone, fx);
            }
            Action::UserDisconnect { phone } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(now, PhoneEvent::UserDisconnect);
                self.process_phone_effects(phone, fx);
            }
            Action::UserCancelPair { phone } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(now, PhoneEvent::UserCancelPair);
                self.process_phone_effects(phone, fx);
            }
            Action::AudioPathChange {
                phone,
                input,
                source,
                output,
                raw_supported,
            } => {
                self.handled[phone] = true;
                let now = self.now();
                let (mic, muted, playback, takeover) = match self.phones[phone].snapshot().intent {
                    AudioIntent::Stopped => (true, false, false, None),
                    AudioIntent::Active {
                        directions,
                        takeover,
                        ..
                    } => match directions {
                        ActiveDirections::MicOnly { muted } => (true, muted, false, takeover),
                        ActiveDirections::PlaybackOnly => (false, false, true, takeover),
                        ActiveDirections::Duplex { muted } => (true, muted, true, takeover),
                    },
                };
                let fx = self.phones[phone].handle(
                    now,
                    PhoneEvent::UserStart {
                        takeover,
                        mic,
                        muted,
                        playback,
                        config: AudioRouteConfig {
                            path: AudioPathPrefs {
                                input,
                                source,
                                output,
                                raw_supported,
                            },
                        },
                    },
                );
                self.process_phone_effects(phone, fx);
            }
            Action::UserSelect { phone, fingerprint } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx =
                    self.phones[phone].handle(now, PhoneEvent::UserSelectDesktop { fingerprint });
                self.process_phone_effects(phone, fx);
            }
            Action::UserForget { phone, fingerprint } => {
                self.handled[phone] = true;
                self.verified[phone].remove(&fingerprint);
                let now = self.now();
                let fx =
                    self.phones[phone].handle(now, PhoneEvent::UserForgetDesktop { fingerprint });
                self.process_phone_effects(phone, fx);
            }
            Action::Discover {
                phone,
                fingerprint,
                endpoint,
            } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(
                    now,
                    PhoneEvent::DiscoveryAdvert {
                        fingerprint,
                        endpoint,
                    },
                );
                self.process_phone_effects(phone, fx);
            }
            Action::ApplyVoice { phone, voice } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(now, PhoneEvent::UserApplyVoice { voice });
                self.process_phone_effects(phone, fx);
            }
            Action::ApplyRoute { phone } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(
                    now,
                    PhoneEvent::UserApplyRoute {
                        route: Route::Mirror {
                            name: Some(endpoint_text("out")),
                        },
                    },
                );
                self.process_phone_effects(phone, fx);
            }
            Action::Refresh { phone } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(now, PhoneEvent::UserRefreshRoutes);
                self.process_phone_effects(phone, fx);
            }
            Action::Advance { ms } => {
                self.now_ms = self.now_ms.saturating_add(ms);
                self.wall_secs = self.wall_secs.saturating_add(ms / 1000);
                self.queue
                    .push_back(Delivery::ToDesktop(DesktopEvent::DeadlineReached));
                for phone in 0..self.phones.len() {
                    self.queue
                        .push_back(Delivery::ToPhone(phone, PhoneEvent::DeadlineReached));
                }
            }
            Action::DisconnectPhone { phone } => {
                let conns: Vec<ConnId> = self
                    .conn_phone
                    .iter()
                    .filter(|(_, owner)| **owner == phone)
                    .map(|(conn, _)| *conn)
                    .collect();
                for conn in conns {
                    self.close_conn_both_sides(conn, CloseCode::Ended);
                }
            }
            Action::DesktopForget { cert } => {
                let now = self.now();
                let wall = self.wall();
                let fx = self
                    .desktop
                    .handle(now, wall, DesktopEvent::ForgetPhone { cert });
                self.process_desktop_effects(fx);
            }
            Action::PairStart { phone } => {
                // Only an attempt the phone actually starts counts: a
                // PairStart arriving mid-attempt is ignored by the phone
                // and must not rewrite the in-flight attempt's tracking.
                if matches!(self.phones[phone].snapshot().pairing, PairingView::Idle) {
                    self.untrusted_pair_in_progress[phone] = !self
                        .desktop
                        .snapshot()
                        .trusted_fingerprints
                        .contains(&self.phone_certs[phone].fingerprint())
                        && !self.phones[phone]
                            .snapshot()
                            .saved
                            .iter()
                            .any(|saved| saved.fingerprint == self.desktop_fp());
                }
                self.event_trace.push(format!(
                    "pairstart p{phone} applies={} ever={} saved={}",
                    self.untrusted_pair_in_progress[phone],
                    self.desktop
                        .snapshot()
                        .trusted_fingerprints
                        .contains(&self.phone_certs[phone].fingerprint()),
                    self.phones[phone]
                        .snapshot()
                        .saved
                        .iter()
                        .any(|saved| saved.fingerprint == self.desktop_fp())
                ));
                self.handled[phone] = true;
                self.pair_counter += 1;
                let mut nonce = [0u8; 32];
                nonce[0] = phone as u8 + 1;
                nonce[1..9].copy_from_slice(&self.pair_counter.to_be_bytes());
                let expected = self.desktop_cert.fingerprint();
                let trust = match &self.pair_tokens[phone] {
                    Some(token) => PairTrust::CameraQr {
                        expected,
                        token: PairingToken::parse_hex(token.as_str())
                            .expect("simulator QR token is canonical hex"),
                    },
                    None => PairTrust::RequireUserConfirm {
                        expected: Some(expected),
                    },
                };
                let now = self.now();
                let fx = self.phones[phone].handle(
                    now,
                    PhoneEvent::UserPair {
                        endpoint: self.desktop_endpoint,
                        id: DeviceId([phone as u8 + 1; 16]),
                        phone_name: display(&format!("Phone {phone}")),
                        desktop_name: display("Studio PC"),
                        trust,
                        phone_nonce: nonce,
                    },
                );
                self.process_phone_effects(phone, fx);
            }
            Action::PairStartTofu { phone } => {
                if matches!(self.phones[phone].snapshot().pairing, PairingView::Idle) {
                    self.untrusted_pair_in_progress[phone] = !self
                        .desktop
                        .snapshot()
                        .trusted_fingerprints
                        .contains(&self.phone_certs[phone].fingerprint())
                        && !self.phones[phone]
                            .snapshot()
                            .saved
                            .iter()
                            .any(|saved| saved.fingerprint == self.desktop_fp());
                }
                self.handled[phone] = true;
                self.pair_counter += 1;
                let mut nonce = [0u8; 32];
                nonce[0] = phone as u8 + 1;
                nonce[1..9].copy_from_slice(&self.pair_counter.to_be_bytes());
                let now = self.now();
                let fx = self.phones[phone].handle(
                    now,
                    PhoneEvent::UserPair {
                        endpoint: self.desktop_endpoint,
                        id: DeviceId([phone as u8 + 1; 16]),
                        phone_name: display(&format!("Phone {phone}")),
                        desktop_name: display("Studio PC"),
                        trust: PairTrust::RequireUserConfirm { expected: None },
                        phone_nonce: nonce,
                    },
                );
                self.process_phone_effects(phone, fx);
            }
            Action::PairConfirm { phone, accepted } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(now, PhoneEvent::UserPairConfirm { accepted });
                self.process_phone_effects(phone, fx);
            }
            Action::AudioFault { phone, mic } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(
                    now,
                    PhoneEvent::AudioFault {
                        direction: if mic { Stream::Mic } else { Stream::Playback },
                    },
                );
                self.saw_audio_fault = true;
                self.process_phone_effects(phone, fx);
            }
            Action::AudioDeviceChanged { phone } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(now, PhoneEvent::AudioDeviceChanged);
                self.process_phone_effects(phone, fx);
            }
            Action::ConnFail { phone } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(
                    now,
                    PhoneEvent::ConnectionFailed {
                        op: self.last_connect_op[phone],
                        failure: omamic_state::types::Failure::ConnectTimeout,
                    },
                );
                self.process_phone_effects(phone, fx);
            }
            Action::HandoffFail { phone } => {
                self.handled[phone] = true;
                let now = self.now();
                let fx = self.phones[phone].handle(
                    now,
                    PhoneEvent::HandoffFailed {
                        op: self.last_connect_op[phone],
                        failure: omamic_state::types::Failure::ConnectTimeout,
                    },
                );
                self.process_phone_effects(phone, fx);
            }
            Action::DisconnectCode { phone, kind } => {
                let code = match kind % 5 {
                    0 => CloseCode::Ended,
                    1 => CloseCode::Moved,
                    2 => CloseCode::Forgotten,
                    3 => CloseCode::Storage,
                    _ => CloseCode::Failed,
                };
                let conns: Vec<ConnId> = self
                    .conn_phone
                    .iter()
                    .filter(|(_, owner)| **owner == phone)
                    .map(|(conn, _)| *conn)
                    .collect();
                for conn in conns {
                    self.close_conn_both_sides(conn, code);
                }
            }
            Action::DesktopStorageFailed => {
                let now = self.now();
                let wall = self.wall();
                let fx = self
                    .desktop
                    .handle(now, wall, DesktopEvent::StorageDurabilityUncertain);
                self.process_desktop_effects(fx);
            }
            Action::DesktopForgetAll => {
                let now = self.now();
                let wall = self.wall();
                let fx = self
                    .desktop
                    .handle(now, wall, DesktopEvent::ForgetAllPhones);
                self.process_desktop_effects(fx);
            }
            Action::QrClear => {
                let now = self.now();
                let wall = self.wall();
                let fx = self.desktop.handle(now, wall, DesktopEvent::QrTokenCleared);
                self.process_desktop_effects(fx);
            }
            Action::RttUpdate { phone } => {
                let conn = self
                    .conn_phone
                    .iter()
                    .find(|(_, owner)| **owner == phone)
                    .map(|(conn, _)| *conn);
                if let Some(conn) = conn {
                    let now = self.now();
                    let wall = self.wall();
                    let fx = self.desktop.handle(
                        now,
                        wall,
                        DesktopEvent::RttUpdated { conn, rtt_ms: 42 },
                    );
                    self.process_desktop_effects(fx);
                }
            }
            Action::OutputsChanged => {
                let now = self.now();
                let wall = self.wall();
                let fx = self.desktop.handle(
                    now,
                    wall,
                    DesktopEvent::OutputsChanged {
                        endpoints: EndpointList::new(vec![Endpoint {
                            name: endpoint_text("out"),
                            label: endpoint_text("Out"),
                        }])
                        .unwrap(),
                        resolved: Some(endpoint_text("out")),
                    },
                );
                self.process_desktop_effects(fx);
            }
            Action::MicAvailability { available } => {
                let now = self.now();
                let wall = self.wall();
                let fx =
                    self.desktop
                        .handle(now, wall, DesktopEvent::MicAvailabilityChanged(available));
                self.process_desktop_effects(fx);
            }
            Action::VoiceRuntime { scenario } => {
                if scenario == 6 {
                    let session_op = self.hw_owner_session;
                    let worker_op = self.last_worker_op;
                    if let Some(phone) = self
                        .desktop
                        .snapshot()
                        .lease_owner
                        .and_then(|conn| self.conn_phone.get(&conn).copied())
                    {
                        self.act(Action::UserStop { phone });
                        self.deliver_all();
                    }
                    if let Some(session_op) = session_op {
                        let now = self.now();
                        let wall = self.wall();
                        let fx = self.desktop.handle(
                            now,
                            wall,
                            DesktopEvent::VoiceRuntimeChanged {
                                session_op,
                                worker_op,
                                runtime: VoiceRuntime::Active,
                            },
                        );
                        self.process_desktop_effects(fx);
                    }
                    assert_eq!(
                        self.shadow_voice_runtime,
                        VoiceRuntime::Off,
                        "delayed Active after StopMic must leave voice_runtime Off"
                    );
                } else {
                    let before_shadow = self.shadow_voice_runtime;
                    let session_op = match scenario {
                        5 => self
                            .hw_owner_session
                            .map(|op| OpId(op.0.wrapping_add(1000)))
                            .unwrap_or(OpId(1000)),
                        _ => self.hw_owner_session.unwrap_or(OpId(0)),
                    };
                    let live_worker = self.live_worker.map(|(op, _)| op);
                    let worker_op = match scenario {
                        4 => live_worker.map(|op| OpId(op.0.wrapping_add(1000))),
                        _ => live_worker,
                    };
                    let runtime = match scenario {
                        0 => VoiceRuntime::Active,
                        1 => VoiceRuntime::Bypassed,
                        2 => VoiceRuntime::Recovering,
                        3 => VoiceRuntime::Off,
                        4 => VoiceRuntime::Active,
                        5 => VoiceRuntime::Bypassed,
                        _ => VoiceRuntime::Active,
                    };
                    let positive_eligible = scenario == 0
                        && self.hw_owner_session == Some(session_op)
                        && live_worker.is_some()
                        && (self.sim_mic_running.is_some() || self.pending_mic.is_some());
                    let now = self.now();
                    let wall = self.wall();
                    let fx = self.desktop.handle(
                        now,
                        wall,
                        DesktopEvent::VoiceRuntimeChanged {
                            session_op,
                            worker_op,
                            runtime,
                        },
                    );
                    self.process_desktop_effects(fx);
                    if positive_eligible {
                        assert_eq!(
                            self.shadow_voice_runtime,
                            VoiceRuntime::Active,
                            "valid current-worker Active must be advertised"
                        );
                    } else if scenario == 4 || scenario == 5 {
                        assert_eq!(
                            self.shadow_voice_runtime, before_shadow,
                            "stale session/worker runtime update must not change voice_runtime"
                        );
                    }
                }
            }
            Action::CaptureFault => {
                let now = self.now();
                let wall = self.wall();
                let fx = self.desktop.handle(
                    now,
                    wall,
                    DesktopEvent::StreamFaulted {
                        stream: Stream::Playback,
                    },
                );
                self.process_desktop_effects(fx);
            }
            Action::MicStreamFailed => {
                if let Some((_, op, _)) = self.pending_mic {
                    self.queue
                        .push_back(Delivery::ToDesktop(DesktopEvent::MicStreamStarted {
                            op,
                            result: Err(Code::Busy),
                        }));
                }
            }
            Action::PlaybackStreamFailed => {
                if let Some((_, op, _)) = self.pending_playback {
                    self.queue.push_back(Delivery::ToDesktop(
                        DesktopEvent::PlaybackStreamStarted {
                            op,
                            result: Err(Code::RouteConflict),
                        },
                    ));
                }
            }
            Action::StreamFaultedMic => {
                let now = self.now();
                let wall = self.wall();
                let fx = self.desktop.handle(
                    now,
                    wall,
                    DesktopEvent::StreamFaulted {
                        stream: Stream::Mic,
                    },
                );
                self.process_desktop_effects(fx);
            }
            Action::AudioPumpFailed => {
                if let Some(session_op) = self.hw_owner_session {
                    let now = self.now();
                    let wall = self.wall();
                    let fx = self.desktop.handle(
                        now,
                        wall,
                        DesktopEvent::AudioPumpFailed { session_op },
                    );
                    self.process_desktop_effects(fx);
                }
            }
            Action::PowerSuspend => {
                let now = self.now();
                let wall = self.wall();
                let fx = self.desktop.handle(now, wall, DesktopEvent::PowerSuspended);
                self.process_desktop_effects(fx);
            }
            Action::PowerResume => {
                let now = self.now();
                let wall = self.wall();
                let fx = self.desktop.handle(now, wall, DesktopEvent::PowerResumed);
                self.process_desktop_effects(fx);
            }
            Action::ForgePairReveal { phone, nonce } => {
                if let Some(conn) = self
                    .conn_phone
                    .iter()
                    .find(|(_, owner)| **owner == phone)
                    .map(|(conn, _)| *conn)
                {
                    self.queue
                        .push_back(Delivery::ToDesktop(DesktopEvent::WireIn {
                            conn,
                            record: ClientRecord::new(
                                ReqId::new(77).unwrap_or(ReqId::MIN),
                                ClientMessage::PairReveal { nonce },
                            ),
                        }));
                }
            }
            Action::RawSettingsPersisted { op } => {
                let now = self.now();
                let wall = self.wall();
                let fx = self.desktop.handle(
                    now,
                    wall,
                    DesktopEvent::SettingsPersisted { op, result: Ok(()) },
                );
                self.process_desktop_effects(fx);
            }
            Action::SetDesktopEndpoint { endpoint } => {
                self.desktop_endpoint = endpoint;
            }
            Action::QrIssue {
                token,
                expires_in_ms,
            } => {
                let now = self.now();
                let wall = self.wall();
                let fx = self.desktop.handle(
                    now,
                    wall,
                    DesktopEvent::QrTokenSet {
                        token,
                        expires_at: MonoMs(now.0.saturating_add(expires_in_ms)),
                    },
                );
                self.process_desktop_effects(fx);
            }
        }
        self.oracle();
    }

    fn oracle(&mut self) {
        let snapshot = self.desktop.snapshot();
        assert_eq!(
            self.sim_mic_running, snapshot.running.mic,
            "sim mic stream diverged from DesktopCore snapshot"
        );
        assert_eq!(
            self.sim_playback_running, snapshot.running.playback,
            "sim playback stream diverged from DesktopCore snapshot"
        );
        if self.shadow_voice_runtime != VoiceRuntime::Off {
            assert!(
                snapshot.lease_owner.is_some()
                    && (snapshot.running.mic.is_some() || self.pending_mic.is_some()),
                "advertised voice_runtime {:?} without owned lease or active mic",
                self.shadow_voice_runtime
            );
        }
        assert!(
            snapshot.generation.0 >= self.last_generation,
            "generation went backwards: {} < {}",
            snapshot.generation.0,
            self.last_generation
        );
        self.last_generation = snapshot.generation.0;
        assert!(
            snapshot.revision.0 >= self.last_revision.0,
            "revision went backwards: {} < {}",
            snapshot.revision.0,
            self.last_revision.0
        );
        self.last_revision = snapshot.revision;
        assert!(snapshot.persisted.check_updates, "check_updates clobbered");
        assert!(snapshot.persisted.saved_trusted, "saved_trusted clobbered");
        if let Some(owner_conn) = snapshot.lease_owner {
            let _owner_phone = self
                .conn_phone
                .get(&owner_conn)
                .copied()
                .unwrap_or_else(|| {
                    panic!(
                        "lease owner {owner_conn:?} has no phone mapping; trace={:?}",
                        self.event_trace
                            .iter()
                            .rev()
                            .take(22)
                            .cloned()
                            .collect::<Vec<_>>()
                    )
                });
            assert_eq!(
                self.hw_owner_conn,
                Some(owner_conn),
                "lease owner does not hold the audio hardware"
            );
            assert!(
                self.hw_owner_session.is_some(),
                "lease owner has no hardware session"
            );
        }
        for (index, phone) in self.phones.iter().enumerate() {
            let snap = phone.snapshot();
            if self.handled[index] {
                assert!(
                    snap.version > self.last_snap_version[index],
                    "PH-F1: phone {index} snapshot version did not increase ({} <= {})",
                    snap.version,
                    self.last_snap_version[index]
                );
            }
            self.last_snap_version[index] = snap.version;
            if snap.mic == DirectionView::Running {
                assert!(
                    self.real_phone_hw[index].open_mic,
                    "phone {index} mic Running without hardware mic"
                );
                // The phone's folded view can lag a desktop transition
                // while anything is still queued (e.g. it folded the
                // previous owner's epoch before its own Start is
                // processed, or the desktop is mid-Starting); the
                // implication is asserted strictly at quiescence.
                if self.queue.is_empty() {
                    assert!(
                        snapshot.running.mic.is_some(),
                        "phone {index} mic Running but desktop mic stopped"
                    );
                }
            }
            match &snap.intent {
                AudioIntent::Active {
                    directions:
                        ActiveDirections::MicOnly { muted: true }
                        | ActiveDirections::Duplex { muted: true },
                    ..
                } => {
                    let owns_lease = snapshot.lease_owner == phone.active_conn();
                    if self.queue.is_empty() && owns_lease {
                        assert!(
                            snapshot.running.mic.is_none(),
                            "phone {index} muted while owning lease but desktop mic still runs: trace={:?}",
                            self.event_trace
                                .iter()
                                .rev()
                                .take(22)
                                .cloned()
                                .collect::<Vec<_>>()
                        );
                    }
                }
                AudioIntent::Stopped => {
                    if self.queue.is_empty() {
                        assert!(
                            !self.real_phone_hw[index].open_mic,
                            "phone {index} stopped but hardware mic open"
                        );
                        assert!(
                            !self.real_phone_hw[index].open_playback,
                            "phone {index} stopped but hardware playback open"
                        );
                    }
                }
                AudioIntent::Active { .. } => {}
            }
            if self.queue.is_empty() && !snapshot.pairing_active {
                assert!(
                    matches!(snap.pairing, PairingView::Idle),
                    "phone {index} pairing stuck at {:?} while desktop idle (60s spin) trace={:?}",
                    snap.pairing,
                    self.event_trace
                        .iter()
                        .rev()
                        .take(16)
                        .cloned()
                        .collect::<Vec<_>>()
                );
                if self.untrusted_pair_in_progress[index] {
                    assert!(
                        !snapshot
                            .trusted_fingerprints
                            .contains(&self.phone_certs[index].fingerprint()),
                        "desktop still trusts phone {index} after unfinished pairing peers={:?} trace={:?}",
                        snapshot.peers,
                        self.worker_trace
                            .iter()
                            .rev()
                            .take(40)
                            .cloned()
                            .collect::<Vec<_>>()
                    );
                    assert!(
                        !snap
                            .saved
                            .iter()
                            .any(|saved| saved.fingerprint == self.desktop_fp()),
                        "phone {index} saved desktop after unfinished pairing"
                    );
                    assert!(
                        matches!(snap.pairing, PairingView::Idle),
                        "phone {index} pairing not Idle after unfinished pairing: {:?}",
                        snap.pairing
                    );
                }
            }
            if let Some(selected) = snap.selected {
                assert!(
                    snap.saved.iter().any(|saved| saved.fingerprint == selected),
                    "phone {index} selected desktop missing from saved list"
                );
            }
            self.handled[index] = false;
        }
        let settings_in_flight = self.queue.iter().any(|delivery| {
            matches!(
                delivery,
                Delivery::ToDesktop(DesktopEvent::SettingsPersisted { .. })
            )
        });
        if !settings_in_flight && self.pending_persists.is_empty() {
            let expected = self
                .shadow_persisted
                .as_ref()
                .unwrap_or(&self.initial_persisted);
            assert_eq!(
                &snapshot.persisted, expected,
                "persisted settings diverge from last acked save"
            );
        }
    }

    fn quiescence_oracle(&mut self) {
        assert!(self.queue.is_empty(), "queue not drained at quiescence");
        assert!(
            self.pending_mic.is_none(),
            "pending mic stream ack at quiescence: {:?}",
            self.pending_mic
        );
        assert!(
            self.pending_playback.is_none(),
            "pending playback stream ack at quiescence: {:?}",
            self.pending_playback
        );
        self.oracle();
        let snapshot = self.desktop.snapshot();
        assert_eq!(
            self.sim_mic_running, snapshot.running.mic,
            "at quiescence sim mic diverged from DesktopCore snapshot"
        );
        assert_eq!(
            self.sim_playback_running, snapshot.running.playback,
            "at quiescence sim playback diverged from DesktopCore snapshot"
        );
        assert_eq!(
            &snapshot.persisted,
            self.shadow_persisted
                .as_ref()
                .unwrap_or(&self.initial_persisted)
        );
        if snapshot.running.mic.is_some() {
            let (op, voice) = self.live_worker.expect("live worker for running mic");
            assert_eq!(voice, snapshot.voice, "live worker voice {op:?} diverged");
            assert_eq!(
                self.workers.len(),
                1,
                "stray workers at quiescence: {:?} live={:?}",
                self.workers,
                self.live_worker
            );
        } else {
            assert!(
                self.live_worker.is_none(),
                "live worker without running mic"
            );
            assert!(
                self.workers.is_empty(),
                "workers leaked at quiescence: {:?} live={:?} trace={:?}",
                self.workers,
                self.live_worker,
                self.worker_trace
                    .iter()
                    .filter(|line| !line.starts_with("to-desktop")
                        || line.contains("Stop")
                        || line.contains("Release")
                        || line.contains("Disconnected")
                        || line.contains("ApplyVoice")
                        || line.contains("Acquire"))
                    .collect::<Vec<_>>()
            );
        }
        for (index, phone) in self.phones.iter().enumerate() {
            let snap = phone.snapshot();
            if matches!(snap.intent, AudioIntent::Stopped) {
                assert!(
                    !self.real_phone_hw[index].open_mic,
                    "at quiescence phone {index} stopped but hardware mic open"
                );
                assert!(
                    !self.real_phone_hw[index].open_playback,
                    "at quiescence phone {index} stopped but hardware playback open"
                );
            }
            if snap.mic == DirectionView::Running {
                assert!(
                    self.real_phone_hw[index].open_mic,
                    "at quiescence phone {index} mic Running without hardware mic"
                );
            }
            let seqs = &self.persist_seqs[index];
            assert!(
                seqs.windows(2).all(|pair| pair[1] > pair[0]),
                "persist seqs not monotonic for phone {index}"
            );
            if let Some(blob) = &self.last_blob[index] {
                let registry: PhoneRegistry =
                    serde_json::from_slice(blob).expect("persisted registry parses");
                for saved in registry.saved() {
                    let allowed = self.verified[index].get(&saved.fingerprint());
                    assert!(
                        allowed.is_some_and(|endpoints| endpoints.contains(&saved.verified_endpoint())),
                        "phone {index} persisted unverified endpoint {} for {:?}",
                        saved.verified_endpoint(),
                        saved.fingerprint()
                    );
                }
                assert_eq!(registry.selected(), snap.selected);
            }
        }
    }

    fn desktop_fp(&self) -> Fingerprint {
        self.desktop_cert.fingerprint()
    }
    fn start_phone(&mut self, phone: usize) {
        self.act(Action::UserStart {
            phone,
            takeover: None,
            mic: true,
            muted: false,
            playback: false,
        });
        self.deliver_all();
    }
}

fn sim2() -> Sim {
    Sim::new(2, &[true, true], 0)
}

#[test]
fn unrelated_disconnect_does_not_drop_owner_pending_stream_ack() {
    let mut sim = sim2();
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_except(|delivery| {
        matches!(
            delivery,
            Delivery::ToDesktop(
                DesktopEvent::MicStreamStarted { .. } | DesktopEvent::PlaybackStreamStarted { .. }
            )
        )
    });
    let owner = sim
        .desktop
        .snapshot()
        .lease_owner
        .expect("owner connection");
    assert!(
        sim.pending_mic
            .is_some_and(|(pending_owner, _, _)| pending_owner == owner),
        "owner mic ack must be pending while held"
    );
    sim.act(Action::UserConnect { phone: 1 });
    sim.deliver_except(|delivery| {
        matches!(
            delivery,
            Delivery::ToDesktop(
                DesktopEvent::MicStreamStarted { .. } | DesktopEvent::PlaybackStreamStarted { .. }
            )
        )
    });
    sim.act(Action::DisconnectPhone { phone: 1 });
    sim.deliver_except(|delivery| {
        matches!(
            delivery,
            Delivery::ToDesktop(
                DesktopEvent::MicStreamStarted { .. } | DesktopEvent::PlaybackStreamStarted { .. }
            )
        )
    });
    assert!(
        sim.pending_mic
            .is_some_and(|(pending_owner, _, _)| pending_owner == owner),
        "unrelated disconnect must not drop the owner's pending ack"
    );
    sim.deliver_all();
    assert!(sim.pending_mic.is_none());
    assert!(
        sim.desktop.snapshot().running.mic.is_some(),
        "owner stream starts after its held ack delivers"
    );
    sim.quiescence_oracle();
}

#[test]
fn s1_non_owner_queries_while_streaming() {
    let mut sim = sim2();
    sim.start_phone(0);
    assert!(sim.desktop.snapshot().running.mic.is_some());
    sim.act(Action::UserConnect { phone: 1 });
    sim.deliver_all();
    sim.act(Action::Refresh { phone: 1 });
    sim.deliver_all();
    let snap = sim.phones[1].snapshot();
    assert!(
        snap.desktop_routes.is_some(),
        "non-owner Capabilities must succeed while streaming"
    );
    assert!(
        sim.desktop.snapshot().running.mic.is_some(),
        "streaming must be undisturbed"
    );
}

#[test]
fn s2_disconnect_a_keeps_b() {
    let mut sim = sim2();
    sim.start_phone(0);
    sim.act(Action::UserConnect { phone: 1 });
    sim.deliver_all();
    let b_conn = sim
        .conn_phone
        .iter()
        .find(|(_, owner)| **owner == 1)
        .map(|(conn, _)| *conn)
        .expect("b conn");
    sim.act(Action::DisconnectPhone { phone: 0 });
    sim.deliver_all();
    let peers: BTreeMap<ConnId, _> = sim.desktop.snapshot().peers.into_iter().collect();
    assert!(peers.contains_key(&b_conn), "disconnecting A removed B");
}

#[test]
fn s3_handoff_waits_for_hardware_release_and_c_busy() {
    let mut sim = Sim::new(3, &[true, true, true], 0);
    sim.start_phone(0);
    let generation = sim.desktop.snapshot().generation;
    sim.act(Action::UserStart {
        phone: 1,
        takeover: Some(generation),
        mic: true,
        muted: false,
        playback: false,
    });
    // Deliver everything except the hardware-release ack.
    sim.deliver_except(|d| {
        matches!(
            d,
            Delivery::ToDesktop(DesktopEvent::AudioHardwareReleased { .. })
        )
    });
    let phone1 = sim.phones[1].snapshot();
    assert!(
        !phone1.ownership.as_ref().is_some_and(|o| o.owned_by_self()),
        "B must not be OwnedBySelf before hardware release"
    );
    assert!(
        sim.desktop.snapshot().lease_owner.is_none(),
        "lease must be HandingOver, not owned"
    );
    // C tries during handover: Busy.
    sim.act(Action::UserStart {
        phone: 2,
        takeover: Some(generation),
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_except(|d| {
        matches!(
            d,
            Delivery::ToDesktop(DesktopEvent::AudioHardwareReleased { .. })
        )
    });
    assert_eq!(
        sim.phones[2].snapshot().error,
        Some(omamic_state::types::Failure::ComputerRefused { code: Code::Busy }),
        "C during handover must get Busy"
    );
    sim.deliver_all();
    sim.quiescence_oracle();
    assert!(
        sim.phones[1]
            .snapshot()
            .ownership
            .as_ref()
            .is_some_and(|o| o.owned_by_self())
    );
    assert!(sim.desktop.snapshot().running.mic.is_some());
    assert!(
        !sim.phones[0]
            .snapshot()
            .ownership
            .as_ref()
            .is_some_and(|o| o.owned_by_self())
    );
}

#[test]
fn s4_settings_persist_failure_rolls_back() {
    let mut sim = sim2();
    sim.start_phone(0);
    let before = sim.desktop.snapshot();
    sim.fault_next_settings = true;
    sim.act(Action::ApplyVoice {
        phone: 0,
        voice: VoiceSettings {
            suppression: Suppression::DeepFilterNet,
            ..Default::default()
        },
    });
    sim.deliver_all();
    let after = sim.desktop.snapshot();
    assert_eq!(
        after.voice, before.voice,
        "failed persist must roll back voice"
    );
    assert_eq!(
        after.revision, before.revision,
        "failed persist must not advance revision"
    );
    assert_eq!(after.persisted, sim.initial_persisted);
    sim.act(Action::ApplyVoice {
        phone: 0,
        voice: VoiceSettings {
            suppression: Suppression::DeepFilterNet,
            ..Default::default()
        },
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    let committed = sim.desktop.snapshot();
    assert_eq!(committed.voice.suppression, Suppression::DeepFilterNet);
    assert_eq!(committed.revision.0, before.revision.0 + 1);
    assert!(committed.persisted.check_updates && committed.persisted.saved_trusted);
}

#[test]
fn p_f1a_stop_during_starting_never_runs_mic() {
    let mut sim = sim2();
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_except(|d| matches!(d, Delivery::ToDesktop(DesktopEvent::MicWorkerReady { .. })));
    sim.act(Action::UserStop { phone: 0 });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert!(sim.desktop.snapshot().running.mic.is_none());
    assert!(!sim.phone_hw[0].open_mic);
}

#[test]
fn p_f1b_apply_voice_during_starting_is_busy() {
    let mut sim = sim2();
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_except(|d| matches!(d, Delivery::ToDesktop(DesktopEvent::MicWorkerReady { .. })));
    sim.act(Action::ApplyVoice {
        phone: 0,
        voice: VoiceSettings {
            suppression: Suppression::DeepFilterNet,
            ..Default::default()
        },
    });
    sim.deliver_except(|d| matches!(d, Delivery::ToDesktop(DesktopEvent::MicWorkerReady { .. })));
    assert_eq!(
        sim.phones[0].snapshot().error,
        Some(omamic_state::types::Failure::ComputerRefused { code: Code::Busy })
    );
    sim.deliver_all();
    sim.quiescence_oracle();
    assert!(sim.desktop.snapshot().running.mic.is_some());
    assert_eq!(sim.desktop.snapshot().voice, sim.initial_persisted.voice);
}

#[test]
fn p_f2_stale_takeover_never_steals_and_never_retries() {
    let mut sim = sim2();
    sim.start_phone(0);
    let generation = sim.desktop.snapshot().generation;
    let log_before = sim.wire_log.len();
    sim.act(Action::UserStart {
        phone: 1,
        takeover: Some(Generation(0)),
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_all();
    assert_eq!(
        sim.phones[1].snapshot().error,
        Some(omamic_state::types::Failure::InUse {
            owner: Some(display("Phone 0")),
            generation,
        })
    );
    let acquires = sim.wire_log[log_before..]
        .iter()
        .filter(|(owner, message)| *owner == 1 && matches!(message, ClientMessage::Acquire { .. }))
        .count();
    assert_eq!(acquires, 1, "exactly one Acquire attempt, zero auto-retry");
    assert!(sim.desktop.snapshot().running.mic.is_some());
    let owner_conn = sim
        .conn_phone
        .iter()
        .find(|(_, owner)| **owner == 0)
        .map(|(conn, _)| *conn);
    assert_eq!(sim.desktop.snapshot().lease_owner, owner_conn);
}

#[test]
fn p_f3_decline_at_cap_returns_declined_and_persists_nothing() {
    let mut sim = Sim::new(3, &[false, false, false], 16);
    sim.decline_next_human = true;
    sim.act(Action::PairStart { phone: 2 });
    sim.deliver_all();
    let finals: Vec<_> = sim
        .server_log
        .iter()
        .filter(|(owner, _)| *owner == 2)
        .filter_map(|(_, record)| match record {
            ServerRecord::Reply {
                message: ServerReply::PairFinal { outcome, .. },
                ..
            } => Some(*outcome),
            _ => None,
        })
        .collect();
    assert!(
        finals.contains(&PairFinalOutcome::Declined),
        "explicit decline at cap must be Declined, got {finals:?}"
    );
    assert!(
        sim.phones[2].snapshot().saved.is_empty(),
        "declined pairing must persist nothing on the phone"
    );
    assert!(
        sim.desktop
            .snapshot()
            .peers
            .iter()
            .all(|(conn, _)| sim.conn_phone.get(conn).copied() != Some(2))
    );
}

#[test]
fn p_f4_late_reply_after_timeout_folds_monotonically() {
    let mut sim = sim2();
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    // Deliver until a Status reply to phone 0 is queued, then hold it.
    let mut held: Option<Delivery> = None;
    for _ in 0..200 {
        let position = sim.queue.iter().position(|d| {
            matches!(d, Delivery::ToPhone(0, PhoneEvent::RpcReply { record: ServerRecord::Reply { message: ServerReply::Status { running, .. }, .. }, .. }) if running.mic.is_some())
        });
        match position {
            Some(index) => {
                held = Some(sim.queue.remove(index).expect("queued"));
                break;
            }
            None => {
                assert!(
                    sim.deliver_one(),
                    "queue emptied before a Status reply was queued"
                );
            }
        }
    }
    let held = held.expect("held Status reply");
    sim.act(Action::Advance { ms: 16_000 });
    sim.deliver_except(|_| false);
    assert_eq!(
        sim.phones[0].snapshot().error,
        Some(omamic_state::types::Failure::ControlTimeout),
        "held reply's RPC must have timed out first"
    );
    sim.queue.push_back(held);
    sim.deliver_all();
    sim.quiescence_oracle();
    let snap = sim.phones[0].snapshot();
    assert!(snap.desktop_routes.is_some() || snap.ownership.is_some());
    assert_eq!(
        snap.mic,
        DirectionView::Running,
        "late Status must fold so the mic reads Running"
    );
}

#[test]
fn p_f5_forget_revokes_live_owner() {
    let mut sim = sim2();
    sim.start_phone(0);
    assert!(sim.desktop.snapshot().running.mic.is_some());
    let cert0 = sim.phone_certs[0].clone();
    sim.act(Action::DesktopForget { cert: cert0 });
    sim.deliver_all();
    assert!(sim.desktop.snapshot().running.mic.is_none());
    assert!(sim.desktop.snapshot().lease_owner.is_none());
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_all();
    assert!(
        sim.desktop.snapshot().running.mic.is_none(),
        "forgotten phone must never stream again"
    );
    assert_eq!(
        sim.phones[0].snapshot().connection,
        omamic_state::phone::ConnectionView::Revoked
    );
}

#[test]
fn ph_f2_stop_during_connecting_late_connected_starts_nothing() {
    let mut sim = sim2();
    sim.act(Action::UserStart {
        phone: 1,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_except(|d| matches!(d, Delivery::ToPhone(1, PhoneEvent::Connected { .. })));
    let log_at_stop = sim.wire_log.len();
    sim.act(Action::UserStop { phone: 1 });
    sim.deliver_all();
    sim.quiescence_oracle();
    let starts_after_stop = sim.wire_log[log_at_stop..]
        .iter()
        .filter(|(owner, message)| *owner == 1 && matches!(message, ClientMessage::Start { .. }))
        .count();
    assert_eq!(starts_after_stop, 0, "no Start may be sent after UserStop");
    assert!(!sim.phone_hw[1].open_mic);
}

#[test]
fn ph_f7_mute_stops_desktop_mic_without_closing_hardware() {
    let mut sim = sim2();
    sim.start_phone(0);
    assert!(sim.desktop.snapshot().running.mic.is_some());
    let open_audio_before = sim.open_audio_counts[0];
    let log_at_mute = sim.wire_log.len();
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: true,
        muted: true,
        playback: false,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert!(
        sim.phone_hw[0].open_mic,
        "mute toggles in place and keeps hardware open"
    );
    assert_eq!(sim.open_audio_counts[0], open_audio_before);
    assert!(
        sim.desktop.snapshot().running.mic.is_none(),
        "desktop mic must stop on mute"
    );
    let stops = sim.wire_log[log_at_mute..]
        .iter()
        .filter(|(owner, message)| {
            *owner == 0
                && matches!(
                    message,
                    ClientMessage::Stop {
                        stream: Stream::Mic
                    }
                )
        })
        .count();
    assert_eq!(stops, 1);
}

#[test]
fn t_f1_verified_endpoint_change_persists_monotonically() {
    let mut sim = sim2();
    sim.start_phone(0);
    sim.act(Action::DisconnectPhone { phone: 0 });
    sim.deliver_all();
    sim.act(Action::SetDesktopEndpoint {
        endpoint: addr("192.0.2.77:47165"),
    });
    sim.act(Action::Advance { ms: 2_000 });
    sim.deliver_all();
    let blob = sim.last_blob[0].clone().expect("registry blob");
    let registry: PhoneRegistry = serde_json::from_slice(&blob).unwrap();
    assert_eq!(
        registry.saved()[0].verified_endpoint(),
        addr("192.0.2.77:47165")
    );
    assert!(sim.persist_seqs[0].windows(2).all(|pair| pair[1] > pair[0]));
}

#[test]
fn t_f2_discovery_never_persists_and_never_resurrects() {
    let mut sim = sim2();
    sim.start_phone(0);
    let blob_before = sim.last_blob[0].clone();
    let seqs_before = sim.persist_seqs[0].len();
    sim.act(Action::Discover {
        phone: 0,
        fingerprint: sim.desktop_fp(),
        endpoint: addr("203.0.113.9:47165"),
    });
    sim.deliver_all();
    assert_eq!(
        sim.persist_seqs[0].len(),
        seqs_before,
        "discovery must not emit PersistRegistry"
    );
    assert_eq!(sim.last_blob[0], blob_before);
    let saved = sim.phones[0].snapshot().saved;
    assert_eq!(saved[0].endpoint, addr(DESKTOP_ADDR));
    // Forget + interleaved discovery must not resurrect.
    let fingerprint = sim.desktop_fp();
    sim.act(Action::UserForget {
        phone: 0,
        fingerprint,
    });
    sim.act(Action::Discover {
        phone: 0,
        fingerprint,
        endpoint: addr(DESKTOP_ADDR),
    });
    sim.deliver_all();
    assert!(sim.phones[0].snapshot().saved.is_empty());
    assert_eq!(sim.phones[0].snapshot().selected, None);
}

#[test]
fn t_f3_pairing_rate_limit_blocks_fourth_attempt() {
    let mut sim = Sim::new(3, &[false, false, false], 0);
    for _attempt in 0..3 {
        sim.act(Action::PairStart { phone: 2 });
        for _ in 0..40 {
            if matches!(sim.phones[2].snapshot().pairing, PairingView::AwaitingNonce) {
                break;
            }
            assert!(sim.deliver_one(), "pairing conn queue drained early");
        }
        assert!(matches!(
            sim.phones[2].snapshot().pairing,
            PairingView::AwaitingNonce
        ));
        sim.act(Action::DisconnectPhone { phone: 2 });
        sim.deliver_all();
    }
    sim.act(Action::PairStart { phone: 2 });
    sim.deliver_all();
    assert_eq!(
        sim.phones[2].snapshot().error,
        Some(omamic_state::types::Failure::ComputerRefused { code: Code::Busy }),
        "fourth same-source pairing attempt in the window must be Busy"
    );
}

#[test]
fn t_f4_f5_qr_token_not_consumed_on_busy_then_commits() {
    let mut sim = Sim::new(3, &[false, false, false], 0);
    let token = PairToken::new("0123456789abcdef0123456789abcdef").unwrap();
    sim.act(Action::QrIssue {
        token: token.clone(),
        expires_in_ms: 600_000,
    });
    sim.pair_tokens[2] = Some(token.clone());
    sim.fault_next_trust = true;
    sim.act(Action::PairStart { phone: 2 });
    sim.deliver_all();
    assert!(
        sim.phones[2].snapshot().saved.is_empty(),
        "busy persist must not commit on the phone"
    );
    // Same unspent token pairs again and auto-approves via the QR binding.
    sim.act(Action::PairStart { phone: 2 });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert_eq!(
        sim.phones[2].snapshot().saved.len(),
        1,
        "second attempt with the unspent token must commit"
    );
}

#[test]
fn t_f12_confirming_times_out_cleanly() {
    let mut sim = Sim::new(3, &[false, false, false], 0);
    sim.act(Action::PairStart { phone: 2 });
    for _ in 0..80 {
        if matches!(
            sim.phones[2].snapshot().pairing,
            PairingView::Confirming { .. }
        ) {
            break;
        }
        assert!(sim.deliver_one(), "pairing queue drained before Confirming");
    }
    assert!(matches!(
        sim.phones[2].snapshot().pairing,
        PairingView::Confirming { .. }
    ));
    sim.act(Action::Advance { ms: 61_000 });
    sim.deliver_all();
    assert_eq!(sim.phones[2].snapshot().pairing, PairingView::Idle);
    assert_eq!(
        sim.phones[2].snapshot().error,
        Some(omamic_state::types::Failure::PairingTimedOut)
    );
    assert!(
        !sim.desktop.snapshot().pairing_active,
        "desktop slot must abort on deadline"
    );
    assert!(sim.phones[2].snapshot().saved.is_empty());
}

#[test]
fn qr_expiry_falls_back_to_human_and_decline_persists_nothing() {
    let mut sim = Sim::new(3, &[false, false, false], 0);
    let token = PairToken::new("fedcba9876543210fedcba9876543210").unwrap();
    sim.act(Action::QrIssue {
        token: token.clone(),
        expires_in_ms: 1_000,
    });
    sim.act(Action::Advance { ms: 2_000 });
    sim.pair_tokens[2] = Some(token);
    sim.decline_next_human = true;
    sim.act(Action::PairStart { phone: 2 });
    sim.deliver_all();
    assert!(sim.phones[2].snapshot().saved.is_empty());
    assert!(sim.desktop.snapshot().peers.is_empty());
}

use proptest::prelude::*;

#[derive(Clone, Debug)]
enum FuzzAction {
    Start {
        phone: usize,
    },
    Stop {
        phone: usize,
    },
    SetMuted {
        phone: usize,
        muted: bool,
    },
    Connect {
        phone: usize,
    },
    UserDisconnect {
        phone: usize,
    },
    UserCancelPair {
        phone: usize,
    },
    AudioPathChange {
        phone: usize,
        input: i32,
        source: i32,
        output: i32,
        raw_supported: bool,
    },
    Select {
        phone: usize,
    },
    ForgetDesktop {
        phone: usize,
    },
    Discover {
        phone: usize,
        which: u8,
    },
    ApplyVoice {
        phone: usize,
        deep: bool,
    },
    ApplyRoute {
        phone: usize,
    },
    Refresh {
        phone: usize,
    },
    Advance {
        ms: u64,
    },
    Disconnect {
        phone: usize,
    },
    DesktopForget {
        which: u8,
    },
    Pair {
        phone: usize,
    },
    PairStartTofu {
        phone: usize,
    },
    PairConfirm {
        phone: usize,
        accepted: bool,
    },
    AudioFault {
        phone: usize,
        mic: bool,
    },
    DeviceChanged {
        phone: usize,
    },
    ConnFail {
        phone: usize,
    },
    HandoffFail {
        phone: usize,
    },
    DisconnectCode {
        phone: usize,
        kind: u8,
    },
    StorageFail,
    ForgetAll,
    QrClear,
    Rtt {
        phone: usize,
    },
    Outputs,
    MicAvail {
        available: bool,
    },
    VoiceRuntime {
        scenario: u8,
    },
    CaptureFault,
    MicStreamFail,
    PlaybackStreamFail,
    MicFault,
    AudioPumpFault,
    PowerSuspend,
    PowerResume,
    FaultSettings,
    FaultTrust,
    FaultWorker,
    DropOpened,
    DropClosed,
    PartialOpen,
    PairDeclineToggle,
}

fn phone_index() -> impl Strategy<Value = usize> {
    0usize..3
}

fn fuzz_action() -> impl Strategy<Value = FuzzAction> {
    prop_oneof![
        phone_index().prop_map(|phone| FuzzAction::Start { phone }),
        phone_index().prop_map(|phone| FuzzAction::Stop { phone }),
        (phone_index(), any::<bool>())
            .prop_map(|(phone, muted)| FuzzAction::SetMuted { phone, muted }),
        phone_index().prop_map(|phone| FuzzAction::Connect { phone }),
        phone_index().prop_map(|phone| FuzzAction::UserDisconnect { phone }),
        phone_index().prop_map(|phone| FuzzAction::UserCancelPair { phone }),
        (phone_index(), 0u8..2, 0u8..3, 0u8..2, any::<bool>()).prop_map(
            |(phone, input, source, output, raw_supported)| FuzzAction::AudioPathChange {
                phone,
                input: input as i32,
                source: [0, 6, 9][source as usize],
                output: output as i32,
                raw_supported,
            },
        ),
        phone_index().prop_map(|phone| FuzzAction::Select { phone }),
        phone_index().prop_map(|phone| FuzzAction::ForgetDesktop { phone }),
        (phone_index(), 0u8..2).prop_map(|(phone, which)| FuzzAction::Discover { phone, which }),
        (phone_index(), any::<bool>())
            .prop_map(|(phone, deep)| FuzzAction::ApplyVoice { phone, deep }),
        phone_index().prop_map(|phone| FuzzAction::ApplyRoute { phone }),
        phone_index().prop_map(|phone| FuzzAction::Refresh { phone }),
        prop_oneof![Just(0u64), Just(500), Just(6_000), Just(61_000)]
            .prop_map(|ms| FuzzAction::Advance { ms }),
        phone_index().prop_map(|phone| FuzzAction::Disconnect { phone }),
        (0u8..3).prop_map(|which| FuzzAction::DesktopForget { which }),
        Just(FuzzAction::Pair { phone: 2 }),
        phone_index().prop_map(|phone| FuzzAction::PairStartTofu { phone }),
        any::<bool>().prop_map(|accepted| FuzzAction::PairConfirm { phone: 2, accepted }),
        (phone_index(), any::<bool>())
            .prop_map(|(phone, mic)| FuzzAction::AudioFault { phone, mic }),
        phone_index().prop_map(|phone| FuzzAction::DeviceChanged { phone }),
        phone_index().prop_map(|phone| FuzzAction::ConnFail { phone }),
        phone_index().prop_map(|phone| FuzzAction::HandoffFail { phone }),
        (phone_index(), 0u8..5)
            .prop_map(|(phone, kind)| FuzzAction::DisconnectCode { phone, kind }),
        Just(FuzzAction::StorageFail),
        Just(FuzzAction::ForgetAll),
        Just(FuzzAction::QrClear),
        phone_index().prop_map(|phone| FuzzAction::Rtt { phone }),
        Just(FuzzAction::Outputs),
        any::<bool>().prop_map(|available| FuzzAction::MicAvail { available }),
        (0u8..7).prop_map(|scenario| FuzzAction::VoiceRuntime { scenario }),
        Just(FuzzAction::CaptureFault),
        Just(FuzzAction::MicStreamFail),
        Just(FuzzAction::PlaybackStreamFail),
        Just(FuzzAction::MicFault),
        Just(FuzzAction::AudioPumpFault),
        Just(FuzzAction::PowerSuspend),
        Just(FuzzAction::PowerResume),
        Just(FuzzAction::FaultSettings),
        Just(FuzzAction::FaultTrust),
        Just(FuzzAction::FaultWorker),
        Just(FuzzAction::DropOpened),
        Just(FuzzAction::DropClosed),
        Just(FuzzAction::PartialOpen),
        Just(FuzzAction::PairDeclineToggle),
    ]
}
fn run_fuzz_action(sim: &mut Sim, action: FuzzAction) {
    match action {
        FuzzAction::Start { phone } => {
            let takeover = match sim.rng_next() % 4 {
                0 => None,
                _ => Some(sim.desktop.snapshot().generation),
            };
            let mic = !sim.rng_next().is_multiple_of(4);
            let muted = sim.rng_next().is_multiple_of(4);
            let playback = sim.rng_next().is_multiple_of(3);
            sim.act(Action::UserStart {
                phone,
                takeover,
                mic,
                muted,
                playback,
            });
        }
        FuzzAction::Stop { phone } => sim.act(Action::UserStop { phone }),
        FuzzAction::SetMuted { phone, muted } => sim.act(Action::UserSetMuted { phone, muted }),
        FuzzAction::Connect { phone } => sim.act(Action::UserConnect { phone }),
        FuzzAction::UserDisconnect { phone } => sim.act(Action::UserDisconnect { phone }),
        FuzzAction::UserCancelPair { phone } => sim.act(Action::UserCancelPair { phone }),
        FuzzAction::AudioPathChange {
            phone,
            input,
            source,
            output,
            raw_supported,
        } => sim.act(Action::AudioPathChange {
            phone,
            input,
            source,
            output,
            raw_supported,
        }),
        FuzzAction::Select { phone } => {
            let fingerprint = sim.desktop_fp();
            sim.act(Action::UserSelect { phone, fingerprint });
        }
        FuzzAction::ForgetDesktop { phone } => {
            let fingerprint = sim.desktop_fp();
            sim.act(Action::UserForget { phone, fingerprint });
        }
        FuzzAction::Discover { phone, which } => {
            let endpoint = match which % 2 {
                0 => addr("203.0.113.5:47165"),
                _ => addr(DESKTOP_ADDR),
            };
            sim.act(Action::Discover {
                phone,
                fingerprint: sim.desktop_fp(),
                endpoint,
            });
        }
        FuzzAction::ApplyVoice { phone, deep } => {
            let voice = VoiceSettings {
                suppression: if deep {
                    Suppression::DeepFilterNet
                } else {
                    Suppression::Rnnoise
                },
                ..Default::default()
            };
            sim.act(Action::ApplyVoice { phone, voice });
        }
        FuzzAction::ApplyRoute { phone } => sim.act(Action::ApplyRoute { phone }),
        FuzzAction::Refresh { phone } => sim.act(Action::Refresh { phone }),
        FuzzAction::Advance { ms } => sim.act(Action::Advance { ms }),
        FuzzAction::Disconnect { phone } => sim.act(Action::DisconnectPhone { phone }),
        FuzzAction::DesktopForget { which } => {
            let cert = sim.phone_certs[(which as usize) % sim.phone_certs.len()].clone();
            sim.act(Action::DesktopForget { cert });
        }
        FuzzAction::Pair { phone } => sim.act(Action::PairStart { phone }),
        FuzzAction::PairStartTofu { phone } => sim.act(Action::PairStartTofu { phone }),
        FuzzAction::PairConfirm { phone, accepted } => {
            sim.act(Action::PairConfirm { phone, accepted })
        }
        FuzzAction::AudioFault { phone, mic } => sim.act(Action::AudioFault { phone, mic }),
        FuzzAction::DeviceChanged { phone } => sim.act(Action::AudioDeviceChanged { phone }),
        FuzzAction::ConnFail { phone } => sim.act(Action::ConnFail { phone }),
        FuzzAction::HandoffFail { phone } => sim.act(Action::HandoffFail { phone }),
        FuzzAction::DisconnectCode { phone, kind } => {
            sim.act(Action::DisconnectCode { phone, kind })
        }
        FuzzAction::StorageFail => sim.act(Action::DesktopStorageFailed),
        FuzzAction::ForgetAll => sim.act(Action::DesktopForgetAll),
        FuzzAction::QrClear => sim.act(Action::QrClear),
        FuzzAction::Rtt { phone } => sim.act(Action::RttUpdate { phone }),
        FuzzAction::Outputs => sim.act(Action::OutputsChanged),
        FuzzAction::MicAvail { available } => sim.act(Action::MicAvailability { available }),
        FuzzAction::VoiceRuntime { scenario } => sim.act(Action::VoiceRuntime { scenario }),
        FuzzAction::CaptureFault => sim.act(Action::CaptureFault),
        FuzzAction::MicStreamFail => sim.act(Action::MicStreamFailed),
        FuzzAction::PlaybackStreamFail => sim.act(Action::PlaybackStreamFailed),
        FuzzAction::MicFault => sim.act(Action::StreamFaultedMic),
        FuzzAction::AudioPumpFault => sim.act(Action::AudioPumpFailed),
        FuzzAction::PowerSuspend => sim.act(Action::PowerSuspend),
        FuzzAction::PowerResume => sim.act(Action::PowerResume),
        FuzzAction::FaultSettings => sim.fault_next_settings = true,
        FuzzAction::FaultTrust => sim.fault_next_trust = true,
        FuzzAction::FaultWorker => sim.fault_next_worker_failed = true,
        FuzzAction::DropOpened => sim.drop_next_audio_opened = true,
        FuzzAction::DropClosed => sim.drop_next_audio_closed = true,
        FuzzAction::PartialOpen => sim.partial_next_audio_open = true,
        FuzzAction::PairDeclineToggle => sim.decline_next_human = true,
    }
}

proptest! {
    #[test]
    fn randomized_action_sequences_preserve_invariants(
        actions in prop::collection::vec(fuzz_action(), 30..60),
        seed in any::<u64>()
    ) {
        let mut sim = Sim::new(3, &[true, true, false], 0);
        sim.rng = seed | 1;
        sim.pair_tokens[2] = Some(PairToken::new("0123456789abcdef0123456789abcdef").unwrap());
        for action in actions {
            run_fuzz_action(&mut sim, action);
            let steps = (sim.rng_next() % 5) as usize;
            for _ in 0..steps {
                if !sim.deliver_random_one() {
                    break;
                }
            }
            sim.oracle();
        }
        sim.deliver_all();
        sim.quiescence_oracle();
    }
}

#[test]
fn reveal_timeout_terminates_both_sides_immediately() {
    let mut sim = Sim::new(3, &[true, true, false], 0);
    sim.act(Action::PairStart { phone: 2 });
    for _ in 0..40 {
        if matches!(sim.phones[2].snapshot().pairing, PairingView::AwaitingNonce) {
            break;
        }
        assert!(sim.deliver_one(), "pairing conn queue drained early");
    }
    assert!(matches!(
        sim.phones[2].snapshot().pairing,
        PairingView::AwaitingNonce
    ));
    // Hold the PairNonce so the desktop is still in AwaitingReveal when
    // the reveal deadline passes.
    sim.deliver_except(|d| {
        matches!(
            d,
            Delivery::ToPhone(
                2,
                PhoneEvent::RpcReply {
                    record: ServerRecord::Reply {
                        message: ServerReply::PairNonce { .. },
                        ..
                    },
                    ..
                }
            )
        )
    });
    sim.act(Action::Advance { ms: 10_001 });
    sim.deliver_all();
    assert_eq!(sim.phones[2].snapshot().pairing, PairingView::Idle);
    // Both 10 s deadlines (desktop reveal window, phone nonce timeout)
    // fire in the same advance; the phone's local timeout may win the
    // race, but both sides must terminate with nothing trusted or saved.
    assert_eq!(
        sim.phones[2].snapshot().error,
        Some(omamic_state::types::Failure::PairingTimedOut)
    );
    assert!(
        !sim.desktop.snapshot().pairing_active,
        "desktop slot must abort at reveal deadline"
    );
    assert!(sim.phones[2].snapshot().saved.is_empty());
    assert!(
        !sim.desktop
            .snapshot()
            .trusted_fingerprints
            .contains(&sim.phone_certs[2].fingerprint())
    );
}

#[test]
fn confirm_false_terminates_both_sides_immediately() {
    let mut sim = Sim::new(3, &[true, true, false], 0);
    sim.act(Action::PairStart { phone: 2 });
    for _ in 0..80 {
        if matches!(
            sim.phones[2].snapshot().pairing,
            PairingView::Confirming { .. }
        ) {
            break;
        }
        assert!(sim.deliver_one(), "pairing queue drained before Confirming");
    }
    assert!(matches!(
        sim.phones[2].snapshot().pairing,
        PairingView::Confirming { .. }
    ));
    sim.act(Action::PairConfirm {
        phone: 2,
        accepted: false,
    });
    sim.deliver_all();
    assert_eq!(sim.phones[2].snapshot().pairing, PairingView::Idle);
    assert_eq!(
        sim.phones[2].snapshot().error,
        Some(omamic_state::types::Failure::PairingFailed {
            outcome: PairFinalOutcome::Declined,
        })
    );
    assert!(!sim.desktop.snapshot().pairing_active);
    assert!(sim.phones[2].snapshot().saved.is_empty());
    assert!(
        !sim.desktop
            .snapshot()
            .trusted_fingerprints
            .contains(&sim.phone_certs[2].fingerprint())
    );
}

#[test]
fn slow_trust_persist_crosses_60s_and_still_commits() {
    let mut sim = Sim::new(3, &[true, true, false], 0);
    sim.act(Action::PairStart { phone: 2 });
    for _ in 0..80 {
        if matches!(
            sim.phones[2].snapshot().pairing,
            PairingView::Confirming { .. }
        ) {
            break;
        }
        assert!(sim.deliver_one(), "pairing queue drained before Confirming");
    }
    // Confirm at +59.5s: inside the confirm window, persist lands after +60s.
    sim.act(Action::Advance { ms: 59_500 });
    sim.act(Action::PairConfirm {
        phone: 2,
        accepted: true,
    });
    sim.deliver_except(|d| matches!(d, Delivery::ToDesktop(DesktopEvent::TrustPersisted { .. })));
    assert!(
        sim.desktop.snapshot().pairing_active,
        "PersistingTrust must survive"
    );
    sim.act(Action::Advance { ms: 1_000 });
    sim.deliver_except(|d| matches!(d, Delivery::ToDesktop(DesktopEvent::TrustPersisted { .. })));
    assert!(
        sim.desktop.snapshot().pairing_active,
        "persisting trust must survive until PERSIST_TIMEOUT_MS"
    );
    sim.deliver_all();
    assert_eq!(
        sim.phones[2].snapshot().saved.len(),
        1,
        "slow commit must land Committed"
    );
    assert!(
        sim.desktop
            .snapshot()
            .trusted_fingerprints
            .contains(&sim.phone_certs[2].fingerprint())
    );
}

#[test]
fn handover_timeout_recovers_via_next_deadline() {
    let mut sim = sim2();
    sim.start_phone(0);
    let generation = sim.desktop.snapshot().generation;
    sim.act(Action::UserStart {
        phone: 1,
        takeover: Some(generation),
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_except(|d| {
        matches!(
            d,
            Delivery::ToDesktop(DesktopEvent::AudioHardwareReleased { .. })
        )
    });
    assert_eq!(
        sim.desktop.next_deadline(),
        Some(MonoMs(sim.now_ms + 3_000)),
        "next_deadline must surface the handover deadline"
    );
    sim.act(Action::Advance { ms: 3_001 });
    sim.deliver_all();
    assert_eq!(
        sim.phones[1].snapshot().error,
        Some(omamic_state::types::Failure::ComputerRefused { code: Code::Busy })
    );
    assert!(
        sim.desktop.snapshot().lease_owner.is_none(),
        "lease must recover to Free"
    );
    sim.act(Action::UserStart {
        phone: 1,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert!(
        sim.desktop.snapshot().running.mic.is_some(),
        "desktop must recover after handover timeout"
    );
}

#[test]
fn delayed_touch_after_forget_all_does_not_resurrect() {
    let mut sim = sim2();
    sim.start_phone(0);
    sim.act(Action::Advance { ms: 25 * 3_600_000 });
    sim.act(Action::DisconnectPhone { phone: 0 });
    sim.deliver_all();
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    // Hold every TrustPersisted ack (the touch persist among them).
    sim.deliver_except(|d| matches!(d, Delivery::ToDesktop(DesktopEvent::TrustPersisted { .. })));
    assert!(
        sim.desktop
            .snapshot()
            .trusted_fingerprints
            .contains(&sim.phone_certs[0].fingerprint())
    );
    sim.act(Action::DesktopForgetAll);
    sim.deliver_all();
    assert!(
        !sim.desktop
            .snapshot()
            .trusted_fingerprints
            .contains(&sim.phone_certs[0].fingerprint())
    );
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_all();
    assert!(sim.desktop.snapshot().running.mic.is_none());
    assert_eq!(
        sim.phones[0].snapshot().connection,
        omamic_state::phone::ConnectionView::Revoked
    );
}

#[test]
fn delayed_pairing_commit_after_forget_is_rejected_by_generation() {
    let mut sim = Sim::new(3, &[true, true, false], 0);
    sim.act(Action::PairStart { phone: 2 });
    for _ in 0..80 {
        if matches!(
            sim.phones[2].snapshot().pairing,
            PairingView::Confirming { .. }
        ) {
            break;
        }
        assert!(sim.deliver_one(), "pairing queue drained before Confirming");
    }
    sim.act(Action::PairConfirm {
        phone: 2,
        accepted: true,
    });
    sim.deliver_except(|d| matches!(d, Delivery::ToDesktop(DesktopEvent::TrustPersisted { .. })));
    assert!(sim.desktop.snapshot().pairing_active);
    let cert0 = sim.phone_certs[0].clone();
    sim.act(Action::DesktopForget { cert: cert0 });
    sim.deliver_all();
    assert_eq!(sim.phones[2].snapshot().pairing, PairingView::Idle);
    assert_eq!(
        sim.phones[2].snapshot().error,
        Some(omamic_state::types::Failure::PairingFailed {
            outcome: PairFinalOutcome::Busy,
        })
    );
    assert!(
        sim.phones[2].snapshot().saved.is_empty(),
        "stale commit must not resurrect on the phone"
    );
    assert!(
        !sim.desktop
            .snapshot()
            .trusted_fingerprints
            .contains(&sim.phone_certs[2].fingerprint())
    );
}

#[test]
fn second_user_start_during_handshake_never_starts_before_ownership() {
    let mut sim = sim2();
    sim.start_phone(0);
    sim.act(Action::UserStart {
        phone: 1,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_except(|d| {
        matches!(
            d,
            Delivery::ToPhone(
                1,
                PhoneEvent::RpcReply {
                    record: ServerRecord::Reply {
                        message: ServerReply::Ownership(_),
                        ..
                    },
                    ..
                }
            )
        )
    });
    assert_eq!(
        sim.open_audio_counts[1], 0,
        "hardware must not open before ownership"
    );
    sim.act(Action::UserStart {
        phone: 1,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    assert_eq!(
        sim.open_audio_counts[1], 0,
        "second start during acquiring must not open hardware"
    );
    assert_eq!(
        sim.wire_log
            .iter()
            .filter(|(owner, message)| *owner == 1 && matches!(message, ClientMessage::Start { .. }))
            .count(),
        0,
        "no Start may be sent before ownership"
    );
    sim.deliver_all();
    assert_eq!(sim.open_audio_counts[1], 0);
    assert_eq!(
        sim.wire_log
            .iter()
            .filter(|(owner, message)| *owner == 1 && matches!(message, ClientMessage::Start { .. }))
            .count(),
        0
    );
}

#[test]
fn muted_start_opens_mic_hardware_with_explicit_takeover_soft_muted() {
    let mut sim = sim2();
    sim.start_phone(0);
    let generation = sim.desktop.snapshot().generation;
    let acquires_before = sim
        .wire_log
        .iter()
        .filter(|(owner, message)| *owner == 1 && matches!(message, ClientMessage::Acquire { .. }))
        .count();
    sim.act(Action::UserStart {
        phone: 1,
        takeover: Some(generation),
        mic: true,
        muted: true,
        playback: false,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    let acquires = sim
        .wire_log
        .iter()
        .filter(|(owner, message)| *owner == 1 && matches!(message, ClientMessage::Acquire { .. }))
        .count();
    assert_eq!(
        acquires,
        acquires_before + 1,
        "muted start with explicit takeover acquires the lease for the open mic"
    );
    let owner_conn = sim
        .conn_phone
        .iter()
        .find(|(_, owner)| **owner == 1)
        .map(|(conn, _)| *conn)
        .expect("phone1 conn");
    assert_eq!(sim.desktop.snapshot().lease_owner, Some(owner_conn));
    assert_eq!(
        sim.phones[1].snapshot().hardware,
        HardwareAudioState::Open {
            has_mic: true,
            has_playback: false,
            path: AudioPathPrefs::default()
        }
    );
    assert!(sim.phone_hw[1].open_mic);
    assert!(
        sim.desktop.snapshot().running.mic.is_none(),
        "muted start keeps the desktop mic stream stopped"
    );
}

#[test]
fn pairfinal_committed_tears_down_prior_live_session() {
    let mut sim = sim2();
    sim.start_phone(1);
    let old_conn = sim
        .conn_phone
        .iter()
        .find(|(_, owner)| **owner == 1)
        .map(|(conn, _)| *conn)
        .expect("phone1 conn");
    assert!(sim.open_audio_counts[1] > 0);
    sim.act(Action::PairStart { phone: 1 });
    for _ in 0..80 {
        if matches!(
            sim.phones[1].snapshot().pairing,
            PairingView::Confirming { .. }
        ) {
            break;
        }
        assert!(sim.deliver_one(), "pairing queue drained before Confirming");
    }
    sim.act(Action::PairConfirm {
        phone: 1,
        accepted: true,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert!(
        !sim.conn_phone.contains_key(&old_conn),
        "prior connection must be torn down"
    );
    assert!(matches!(
        sim.phones[1].snapshot().hardware,
        HardwareAudioState::Closed
    ));
    assert_eq!(sim.phones[1].snapshot().saved.len(), 1);
    sim.act(Action::UserStart {
        phone: 1,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_all();
    assert!(
        sim.desktop.snapshot().running.mic.is_some(),
        "new session must stream again"
    );
}

#[test]
fn pairfinal_remember_error_fails_safely_without_touching_live_session() {
    let mut sim = Sim::new(3, &[true, true, false], 0);
    sim.act(Action::SetDesktopEndpoint {
        endpoint: addr("0.0.0.0:47165"),
    });
    sim.act(Action::PairStart { phone: 2 });
    for _ in 0..80 {
        if matches!(
            sim.phones[2].snapshot().pairing,
            PairingView::Confirming { .. }
        ) {
            break;
        }
        assert!(sim.deliver_one(), "pairing queue drained before Confirming");
    }
    sim.act(Action::PairConfirm {
        phone: 2,
        accepted: true,
    });
    sim.deliver_all();
    assert_eq!(sim.phones[2].snapshot().pairing, PairingView::Idle);
    assert_eq!(
        sim.phones[2].snapshot().error,
        Some(omamic_state::types::Failure::DesktopUnavailable)
    );
    assert!(sim.phones[2].snapshot().saved.is_empty());
    assert_eq!(
        sim.phones[2].snapshot().connection,
        omamic_state::phone::ConnectionView::NoDesktop
    );
    // The desktop commit is durable; only the phone-side remember failed.
    assert!(
        sim.desktop
            .snapshot()
            .trusted_fingerprints
            .contains(&sim.phone_certs[2].fingerprint())
    );
}

#[test]
fn dhcp_discovery_candidate_tried_before_persist_after_handshake() {
    let mut sim = sim2();
    sim.start_phone(0);
    // Force a registry persist so there is a blob to observe.
    let fingerprint = sim.desktop_fp();
    sim.act(Action::UserSelect {
        phone: 0,
        fingerprint,
    });
    sim.deliver_all();
    let seqs_before = sim.persist_seqs[0].len();
    sim.act(Action::DisconnectPhone { phone: 0 });
    sim.deliver_all();
    let new_addr = addr("192.0.2.77:47165");
    sim.act(Action::SetDesktopEndpoint { endpoint: new_addr });
    sim.act(Action::Discover {
        phone: 0,
        fingerprint,
        endpoint: new_addr,
    });
    assert_eq!(
        sim.persist_seqs[0].len(),
        seqs_before,
        "discovery alone must never persist"
    );
    sim.act(Action::Advance { ms: 2_000 });
    sim.deliver_except(|d| matches!(d, Delivery::ToPhone(0, PhoneEvent::Connected { .. })));
    assert_eq!(
        sim.persist_seqs[0].len(),
        seqs_before,
        "no persist before the pinned handshake succeeds"
    );
    assert_eq!(
        sim.open_connection_log
            .last()
            .map(|(_, endpoint)| *endpoint),
        Some(new_addr),
        "reconnect must try the discovered candidate first"
    );
    sim.deliver_all();
    sim.quiescence_oracle();
    let blob = sim.last_blob[0]
        .clone()
        .expect("blob after verified reconnect");
    let registry: PhoneRegistry = serde_json::from_slice(&blob).unwrap();
    assert_eq!(registry.saved()[0].verified_endpoint(), new_addr);
}

#[test]
fn wrong_connection_pair_reveal_does_not_abort_active_slot() {
    let mut sim = Sim::new(3, &[true, true, false], 0);
    sim.start_phone(0);
    sim.act(Action::PairStart { phone: 2 });
    for _ in 0..80 {
        if matches!(
            sim.phones[2].snapshot().pairing,
            PairingView::AwaitingApproval { .. }
        ) {
            break;
        }
        assert!(sim.deliver_one(), "pairing queue drained before approval");
    }
    sim.act(Action::ForgePairReveal {
        phone: 0,
        nonce: [7u8; 32],
    });
    sim.deliver_all();
    assert!(
        sim.desktop.snapshot().pairing_active,
        "forged reveal must not kill the active pairing slot"
    );
    for _ in 0..80 {
        if matches!(
            sim.phones[2].snapshot().pairing,
            PairingView::Confirming { .. }
        ) {
            break;
        }
        assert!(sim.deliver_one(), "pairing queue drained before Confirming");
    }
    sim.act(Action::PairConfirm {
        phone: 2,
        accepted: true,
    });
    sim.deliver_all();
    assert_eq!(
        sim.phones[2].snapshot().saved.len(),
        1,
        "real pairing must still complete"
    );
}

#[test]
fn wrong_phase_settings_persisted_grants_no_credit() {
    let mut sim = sim2();
    sim.start_phone(0);
    let before = sim.desktop.snapshot();
    sim.act(Action::ApplyVoice {
        phone: 0,
        voice: VoiceSettings {
            suppression: Suppression::DeepFilterNet,
            ..Default::default()
        },
    });
    sim.deliver_except(|d| matches!(d, Delivery::ToDesktop(DesktopEvent::MicWorkerReady { .. })));
    let op = *sim.prepare_ops.last().expect("prepare op");
    sim.act(Action::RawSettingsPersisted { op });
    let mid = sim.desktop.snapshot();
    assert_eq!(
        mid.voice, before.voice,
        "wrong-phase ack must not commit voice"
    );
    assert_eq!(
        mid.revision, before.revision,
        "wrong-phase ack must not advance revision"
    );
    sim.deliver_all();
    let after = sim.desktop.snapshot();
    assert_eq!(after.voice.suppression, Suppression::DeepFilterNet);
    assert_eq!(
        after.revision.0,
        before.revision.0 + 1,
        "exactly one real commit"
    );
}

#[test]
fn apply_route_conflicts_while_playback_running_then_succeeds_after_stop() {
    let mut sim = sim2();
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: false,
        muted: false,
        playback: true,
    });
    sim.deliver_all();
    assert!(sim.desktop.snapshot().running.playback.is_some());
    let before = sim.desktop.snapshot();
    sim.act(Action::ApplyRoute { phone: 0 });
    sim.deliver_all();
    assert_eq!(
        sim.phones[0].snapshot().error,
        Some(omamic_state::types::Failure::ComputerRefused {
            code: Code::RouteConflict
        })
    );
    assert_eq!(sim.desktop.snapshot().route, before.route);
    assert_eq!(sim.desktop.snapshot().revision, before.revision);
    // Stop playback (switch intent to mic-only), then the route applies.
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_all();
    assert!(sim.desktop.snapshot().running.playback.is_none());
    sim.act(Action::ApplyRoute { phone: 0 });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert_eq!(
        sim.desktop.snapshot().route,
        Route::Mirror {
            name: Some(endpoint_text("out"))
        }
    );
    assert_eq!(sim.desktop.snapshot().revision.0, before.revision.0 + 1);
}
fn rng_fuzz_action(sim: &mut Sim) -> FuzzAction {
    let phone = (sim.rng_next() % 3) as usize;
    match sim.rng_next() % 125 {
        0..=24 => FuzzAction::Start { phone },
        25..=27 => FuzzAction::Stop { phone },
        28..=30 => FuzzAction::SetMuted {
            phone,
            muted: sim.rng_next().is_multiple_of(2),
        },
        31..=40 => FuzzAction::Connect { phone },
        41..=42 => FuzzAction::UserDisconnect { phone },
        43 => FuzzAction::UserCancelPair { phone },
        44..=47 => FuzzAction::AudioPathChange {
            phone,
            input: (sim.rng_next() % 2) as i32,
            source: [0, 6, 9][(sim.rng_next() % 3) as usize],
            output: (sim.rng_next() % 2) as i32,
            raw_supported: sim.rng_next().is_multiple_of(2),
        },
        48 => FuzzAction::Select { phone },
        49 => FuzzAction::ForgetDesktop { phone },
        50 => FuzzAction::Discover {
            phone,
            which: (sim.rng_next() % 2) as u8,
        },
        51..=54 => FuzzAction::ApplyVoice {
            phone,
            deep: sim.rng_next().is_multiple_of(2),
        },
        55 => FuzzAction::ApplyRoute { phone },
        56 => FuzzAction::Refresh { phone },
        57..=68 => FuzzAction::Advance {
            ms: [0, 500, 6_000, 61_000][(sim.rng_next() % 4) as usize],
        },
        69..=70 => FuzzAction::Disconnect { phone },
        71 => FuzzAction::DesktopForget {
            which: (sim.rng_next() % 3) as u8,
        },
        72..=75 => FuzzAction::Pair { phone: 2 },
        76 => FuzzAction::PairStartTofu { phone: 2 },
        77..=80 => FuzzAction::PairConfirm {
            phone: 2,
            accepted: sim.rng_next().is_multiple_of(2),
        },
        81..=85 => FuzzAction::AudioFault {
            phone,
            mic: sim.rng_next().is_multiple_of(2),
        },
        86 => FuzzAction::DeviceChanged { phone },
        87 => FuzzAction::ConnFail { phone },
        88 => FuzzAction::HandoffFail { phone },
        89..=90 => FuzzAction::DisconnectCode {
            phone,
            kind: (sim.rng_next() % 5) as u8,
        },
        91 => FuzzAction::StorageFail,
        92 => FuzzAction::ForgetAll,
        93 => FuzzAction::QrClear,
        94 => FuzzAction::Rtt { phone },
        95 => FuzzAction::Outputs,
        96 => FuzzAction::MicAvail {
            available: sim.rng_next().is_multiple_of(2),
        },
        97 => FuzzAction::VoiceRuntime {
            scenario: (sim.rng_next() % 7) as u8,
        },
        98 => FuzzAction::CaptureFault,
        99 => FuzzAction::PowerSuspend,
        100 => FuzzAction::PowerResume,
        101..=104 => FuzzAction::FaultSettings,
        105..=108 => FuzzAction::FaultTrust,
        109 => FuzzAction::FaultWorker,
        110 => FuzzAction::DropOpened,
        111 => FuzzAction::DropClosed,
        112 => FuzzAction::PartialOpen,
        _ => FuzzAction::PairDeclineToggle,
    }
}

#[test]
fn coverage_counters_fire_across_seeded_runs() {
    let mut desktop_close_codes = BTreeSet::new();
    let mut audio_fault = false;
    let mut settings_err = false;
    let mut trust_err = false;
    let mut handover_timeout = false;
    let mut pairing_decline_or_expire = false;
    for seed in 1..=128u64 {
        let mut sim = Sim::new(3, &[true, true, false], 0);
        sim.rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        sim.pair_tokens[2] = Some(PairToken::new("0123456789abcdef0123456789abcdef").unwrap());
        for _ in 0..128 {
            let action = rng_fuzz_action(&mut sim);
            run_fuzz_action(&mut sim, action);
            for _ in 0..3 {
                if !sim.deliver_random_one() {
                    break;
                }
            }
        }
        sim.deliver_all();
        sim.quiescence_oracle();
        desktop_close_codes.extend(sim.desktop_close_codes_seen.iter().copied());
        audio_fault |= sim.saw_audio_fault;
        settings_err |= sim.saw_settings_persist_err;
        trust_err |= sim.saw_trust_persist_err;
        handover_timeout |= sim.saw_handover_timeout;
        pairing_decline_or_expire |= sim.saw_pairing_decline_or_expire;
    }
    // DesktopCore only emits CloseConnection with these four codes; CloseCode::Failed is
    // coordinator/transport-owned (stalled outbound queue or wire failure, covered by the
    // coordinator stalled-outbound test), never a DesktopEffect::CloseConnection code.
    let expected_core_codes: BTreeSet<u32> = [
        CloseCode::Ended,
        CloseCode::Moved,
        CloseCode::Forgotten,
        CloseCode::Storage,
    ]
    .into_iter()
    .map(CloseCode::wire_value)
    .collect();
    assert_eq!(
        desktop_close_codes, expected_core_codes,
        "coverage: DesktopCore CloseConnection codes diverged from the four core codes"
    );
    assert!(
        !desktop_close_codes.contains(&CloseCode::Failed.wire_value()),
        "coverage: CloseCode::Failed is coordinator-owned, not a DesktopCore CloseConnection code"
    );
    assert!(audio_fault, "coverage: AudioFault never fired");
    assert!(settings_err, "coverage: PersistSettings(Err) never fired");
    assert!(trust_err, "coverage: PersistTrust(Err) never fired");
    assert!(handover_timeout, "coverage: handover timeout never fired");
    assert!(
        pairing_decline_or_expire,
        "coverage: pairing decline/expire/cancel never fired"
    );
}

#[test]
fn dropped_pair_final_before_close_still_clears_pairing_and_trusts_nothing() {
    let mut sim = Sim::new(3, &[true, true, false], 0);
    sim.act(Action::PairStart { phone: 2 });
    for _ in 0..80 {
        if matches!(
            sim.phones[2].snapshot().pairing,
            PairingView::Confirming { .. }
        ) {
            break;
        }
        assert!(sim.deliver_one(), "pairing queue drained before Confirming");
    }
    assert!(matches!(
        sim.phones[2].snapshot().pairing,
        PairingView::Confirming { .. }
    ));
    sim.drop_next_pair_final = true;
    sim.act(Action::PairConfirm {
        phone: 2,
        accepted: false,
    });
    // Drop the PairFinal before the desktop's Ended disconnect arrives.
    sim.deliver_except(|delivery| {
        matches!(
            delivery,
            Delivery::ToPhone(2, PhoneEvent::Disconnected { .. })
        )
    });
    assert!(
        !sim.drop_next_pair_final,
        "PairFinal must have been dropped"
    );
    sim.deliver_all();
    assert_eq!(sim.phones[2].snapshot().pairing, PairingView::Idle);
    assert!(sim.phones[2].snapshot().saved.is_empty());
    assert!(
        !sim.desktop
            .snapshot()
            .trusted_fingerprints
            .contains(&sim.phone_certs[2].fingerprint()),
        "desktop must trust nothing after a lost declined PairFinal"
    );
    sim.quiescence_oracle();
}

fn manual_pair_request(trust: PairTrust, verified_cert: CertDer) -> Vec<PhoneEffect> {
    let registry = PhoneRegistry::new(cert(&[100]), vec![9]).unwrap();
    let mut phone = PhoneCore::new(0, registry, 0);
    let fx = phone.handle(
        MonoMs(0),
        PhoneEvent::UserPair {
            endpoint: addr(DESKTOP_ADDR),
            id: DeviceId([9; 16]),
            phone_name: display("Phone 2"),
            desktop_name: display("Studio PC"),
            trust,
            phone_nonce: [7u8; 32],
        },
    );
    let op = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::OpenConnection { op, .. } => Some(*op),
            _ => None,
        })
        .expect("pairing opens a connection");
    phone.handle(
        MonoMs(1),
        PhoneEvent::Connected {
            conn: ConnId(1),
            op,
            verified_cert,
            endpoint: addr(DESKTOP_ADDR),
        },
    )
}

fn start_streaming(
    core: &mut PhoneCore,
    now: MonoMs,
    conn: ConnId,
    cert_byte: u8,
    endpoint: SocketAddr,
) {
    let fx = core.handle(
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
    let op = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::OpenConnection { op, .. } => Some(*op),
            _ => None,
        })
        .expect("user start opens connection");
    let fx = core.handle(
        MonoMs(now.0 + 1),
        PhoneEvent::Connected {
            conn,
            op,
            verified_cert: cert(&[cert_byte]),
            endpoint,
        },
    );
    let (mut get_state, mut get_ownership) = (None, None);
    for effect in fx {
        if let PhoneEffect::SendWire { record, .. } = effect {
            match record.message {
                ClientMessage::GetState {} => get_state = Some(record.id),
                ClientMessage::GetOwnership {} => get_ownership = Some(record.id),
                _ => {}
            }
        }
    }
    let (get_state, get_ownership) = (
        get_state.expect("GetState sent"),
        get_ownership.expect("GetOwnership sent"),
    );
    core.handle(
        MonoMs(now.0 + 2),
        PhoneEvent::RpcReply {
            conn,
            record: ServerRecord::Reply {
                id: get_state,
                message: ServerReply::Status {
                    revision: Revision(1),
                    running: omamic_state::wire::RunningStreams::default(),
                },
            },
        },
    );
    let fx = core.handle(
        MonoMs(now.0 + 3),
        PhoneEvent::RpcReply {
            conn,
            record: ServerRecord::Reply {
                id: get_ownership,
                message: ServerReply::Ownership(omamic_state::wire::Ownership {
                    generation: Generation(1),
                    state: omamic_state::wire::OwnershipState::OwnedBySelf,
                }),
            },
        },
    );
    let open_op = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::OpenAudio { op, .. } => Some(*op),
            _ => None,
        })
        .expect("hardware opens after ownership");
    let fx = core.handle(
        MonoMs(now.0 + 4),
        PhoneEvent::AudioOpened {
            op: open_op,
            has_mic: true,
            has_playback: false,
        },
    );
    let (start_req, epoch) = fx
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
        .expect("mic start sent");
    core.handle(
        MonoMs(now.0 + 5),
        PhoneEvent::RpcReply {
            conn,
            record: ServerRecord::Reply {
                id: start_req,
                message: ServerReply::Status {
                    revision: Revision(1),
                    running: omamic_state::wire::RunningStreams {
                        mic: Some(epoch),
                        playback: None,
                    },
                },
            },
        },
    );
}

#[test]
fn forget_clears_intent_allows_selecting_other_desktop_and_repairing_same_desktop() {
    use omamic_state::phone::ConnectionView;

    let cert_a = cert(&[7]);
    let cert_b = cert(&[8]);
    let mut registry = PhoneRegistry::new(cert(&[200]), vec![9]).unwrap();
    registry
        .remember(
            SavedDesktop::new(display("Studio A"), cert_a.clone(), addr(DESKTOP_ADDR)).unwrap(),
        )
        .unwrap();
    registry
        .remember(
            SavedDesktop::new(display("Studio B"), cert_b.clone(), addr("192.0.2.2:47165"))
                .unwrap(),
        )
        .unwrap();
    registry.select(&cert_a.fingerprint()).unwrap();
    let mut core = PhoneCore::new(0, registry, 0);
    let conn_a = ConnId(1);
    start_streaming(&mut core, MonoMs(0), conn_a, 7, addr(DESKTOP_ADDR));
    assert_eq!(core.snapshot().mic, DirectionView::Running);

    // Populate desktop routes so forgetting can prove it clears them.
    let fx = core.handle(MonoMs(10), PhoneEvent::UserRefreshRoutes);
    let refresh_req = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::SendWire { record, .. }
                if matches!(record.message, ClientMessage::Capabilities {}) =>
            {
                Some(record.id)
            }
            _ => None,
        })
        .expect("capabilities requested");
    let routes = omamic_state::types::DesktopRoutes {
        voice_runtime: None,
        mic_available: Some(true),
        platform: PlatformText::new("Linux").unwrap(),
        name: endpoint_text("Studio A"),
        endpoints: EndpointList::new(Vec::new()).unwrap(),
        effective: None,
        resolved: None,
        revision: Revision(2),
        voice: VoiceSettings::default(),
        suppression_algorithms: SuppressionList::new(Vec::new()).unwrap(),
    };
    core.handle(
        MonoMs(11),
        PhoneEvent::RpcReply {
            conn: conn_a,
            record: ServerRecord::Reply {
                id: refresh_req,
                message: ServerReply::Capabilities {
                    desktop: Some(routes),
                },
            },
        },
    );
    assert!(core.snapshot().desktop_routes.is_some());

    let fx = core.handle(
        MonoMs(20),
        PhoneEvent::UserForgetDesktop {
            fingerprint: cert_a.fingerprint(),
        },
    );
    let snap = core.snapshot();
    assert_eq!(snap.intent, AudioIntent::Stopped);
    assert_eq!(snap.selected, None);
    assert_eq!(snap.connection, ConnectionView::NoDesktop);
    assert!(snap.desktop_routes.is_none());
    assert!(snap.ownership.is_none());
    assert_eq!(snap.error, None);
    assert!(fx.iter().any(|effect| matches!(
        effect,
        PhoneEffect::CloseConnection { conn } if *conn == conn_a
    )));
    let close_audio_op = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::CloseAudio { op } => Some(*op),
            _ => None,
        })
        .expect("forget closes audio hardware");
    core.handle(MonoMs(21), PhoneEvent::AudioClosed { op: close_audio_op });
    assert_eq!(core.snapshot().hardware, HardwareAudioState::Closed);

    // Selecting the other saved desktop transitions out of NoDesktop to Idle.
    core.handle(
        MonoMs(30),
        PhoneEvent::UserSelectDesktop {
            fingerprint: cert_b.fingerprint(),
        },
    );
    let snap = core.snapshot();
    assert_eq!(snap.selected, Some(cert_b.fingerprint()));
    assert_eq!(snap.connection, ConnectionView::Idle);
    assert_eq!(snap.error, None);
    let fx = core.handle(MonoMs(31), PhoneEvent::UserConnect);
    let op_b = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::OpenConnection { op, .. } => Some(*op),
            _ => None,
        })
        .expect("connect opens B");
    let conn_b = ConnId(2);
    core.handle(
        MonoMs(32),
        PhoneEvent::Connected {
            conn: conn_b,
            op: op_b,
            verified_cert: cert_b.clone(),
            endpoint: addr("192.0.2.2:47165"),
        },
    );
    assert_eq!(
        core.snapshot().connection,
        ConnectionView::Connected {
            endpoint: addr("192.0.2.2:47165"),
            fingerprint: cert_b.fingerprint(),
        }
    );

    // The same process can re-pair a desktop it previously forgot.
    let fx = core.handle(
        MonoMs(40),
        PhoneEvent::UserPair {
            endpoint: addr(DESKTOP_ADDR),
            id: DeviceId([3; 16]),
            phone_name: display("Phone 2"),
            desktop_name: display("Studio A"),
            trust: PairTrust::RequireUserConfirm {
                expected: Some(cert_a.fingerprint()),
            },
            phone_nonce: [5; 32],
        },
    );
    let op_pair = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::OpenConnection { op, .. } => Some(*op),
            _ => None,
        })
        .expect("repair opens provisional connection");
    let conn_pair = ConnId(3);
    let fx = core.handle(
        MonoMs(41),
        PhoneEvent::Connected {
            conn: conn_pair,
            op: op_pair,
            verified_cert: cert_a.clone(),
            endpoint: addr(DESKTOP_ADDR),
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
        .expect("repair sends PairRequest");
    let fx = core.handle(
        MonoMs(42),
        PhoneEvent::RpcReply {
            conn: conn_pair,
            record: ServerRecord::Reply {
                id: pair_req,
                message: ServerReply::PairNonce { nonce: [4; 32] },
            },
        },
    );
    let reveal_req = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::SendWire { record, .. } => match record.message {
                ClientMessage::PairReveal { .. } => Some(record.id),
                _ => None,
            },
            _ => None,
        })
        .expect("repair sends PairReveal");
    core.handle(
        MonoMs(43),
        PhoneEvent::RpcReply {
            conn: conn_pair,
            record: ServerRecord::Reply {
                id: reveal_req,
                message: ServerReply::PairAwaitingConfirm {
                    id: DeviceId([3; 16]),
                },
            },
        },
    );
    assert!(matches!(
        core.snapshot().pairing,
        PairingView::Confirming { .. }
    ));
    let fx = core.handle(MonoMs(44), PhoneEvent::UserPairConfirm { accepted: true });
    let confirm_req = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::SendWire { record, .. } => match record.message {
                ClientMessage::PairConfirm { .. } => Some(record.id),
                _ => None,
            },
            _ => None,
        })
        .expect("repair sends PairConfirm");
    core.handle(
        MonoMs(45),
        PhoneEvent::RpcReply {
            conn: conn_pair,
            record: ServerRecord::Reply {
                id: confirm_req,
                message: ServerReply::PairFinal {
                    id: DeviceId([3; 16]),
                    outcome: PairFinalOutcome::Committed,
                },
            },
        },
    );
    let snap = core.snapshot();
    assert_eq!(snap.pairing, PairingView::Idle);
    assert_eq!(snap.selected, Some(cert_a.fingerprint()));
    assert!(
        snap.saved
            .iter()
            .any(|saved| saved.fingerprint == cert_a.fingerprint())
    );
}

#[test]
fn user_start_both_false_stops_instead_of_zombie_muted_mic() {
    let mut sim = sim2();
    sim.start_phone(0);
    assert!(sim.desktop.snapshot().running.mic.is_some());
    let log_before = sim.wire_log.len();
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: false,
        muted: true,
        playback: false,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    let snap = sim.phones[0].snapshot();
    assert_eq!(snap.intent, AudioIntent::Stopped);
    assert_eq!(snap.mic, DirectionView::Stopped);
    assert!(!sim.phone_hw[0].open_mic);
    assert!(!sim.phone_hw[0].open_playback);
    assert!(sim.desktop.snapshot().running.mic.is_none());
    assert!(
        !sim.wire_log[log_before..].iter().any(|(owner, message)| {
            *owner == 0 && matches!(message, ClientMessage::Start { .. })
        })
    );
}

#[test]
fn pairing_disconnect_does_not_close_live_audio_hardware() {
    use omamic_state::phone::ConnectionView;

    let mut registry = PhoneRegistry::new(cert(&[200]), vec![9]).unwrap();
    registry
        .remember(SavedDesktop::new(display("Studio A"), cert(&[7]), addr(DESKTOP_ADDR)).unwrap())
        .unwrap();
    let mut core = PhoneCore::new(0, registry, 0);
    let live_conn = ConnId(1);
    start_streaming(&mut core, MonoMs(0), live_conn, 7, addr(DESKTOP_ADDR));
    assert_eq!(
        core.snapshot().hardware,
        HardwareAudioState::Open {
            has_mic: true,
            has_playback: false,
            path: AudioPathPrefs::default()
        }
    );
    let fx = core.handle(
        MonoMs(10),
        PhoneEvent::UserPair {
            endpoint: addr("192.0.2.2:47165"),
            id: DeviceId([3; 16]),
            phone_name: display("Phone 2"),
            desktop_name: display("Desktop B"),
            trust: PairTrust::RequireUserConfirm {
                expected: Some(cert(&[8]).fingerprint()),
            },
            phone_nonce: [5; 32],
        },
    );
    let pair_op = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::OpenConnection { op, .. } => Some(*op),
            _ => None,
        })
        .expect("pairing dials");
    let pair_conn = ConnId(2);
    let fx = core.handle(
        MonoMs(11),
        PhoneEvent::Connected {
            conn: pair_conn,
            op: pair_op,
            verified_cert: cert(&[8]),
            endpoint: addr("192.0.2.2:47165"),
        },
    );
    assert!(fx.iter().any(|effect| matches!(
        effect,
        PhoneEffect::SendWire { record, .. }
            if matches!(record.message, ClientMessage::PairRequest { .. })
    )));
    let fx = core.handle(
        MonoMs(12),
        PhoneEvent::Disconnected {
            conn: pair_conn,
            code: CloseCode::Ended,
        },
    );
    let snap = core.snapshot();
    assert_eq!(snap.pairing, PairingView::Idle);
    assert_eq!(
        snap.connection,
        ConnectionView::Connected {
            endpoint: addr(DESKTOP_ADDR),
            fingerprint: cert(&[7]).fingerprint(),
        }
    );
    assert!(snap.intent.is_active());
    assert_eq!(snap.mic, DirectionView::Running);
    assert_eq!(
        snap.hardware,
        HardwareAudioState::Open {
            has_mic: true,
            has_playback: false,
            path: AudioPathPrefs::default()
        }
    );
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, PhoneEffect::CloseAudio { .. })),
        "pairing disconnect must not close live audio hardware: {fx:?}"
    );
    assert!(!fx.iter().any(|effect| matches!(
        effect,
        PhoneEffect::CloseConnection { conn } if *conn == live_conn
    )));
    // A stale pairing RPC must not turn into ControlTimeout at the next sweep.
    core.handle(MonoMs(100_000), PhoneEvent::DeadlineReached);
    assert_eq!(
        core.snapshot().error,
        Some(Failure::PairingFailed {
            outcome: PairFinalOutcome::Cancelled,
        })
    );
}

#[test]
fn user_set_muted_toggles_without_closing_hardware_and_noop_when_stopped() {
    let mut sim = sim2();
    sim.start_phone(0);
    assert_eq!(sim.open_audio_counts[0], 1);
    assert!(sim.phone_hw[0].open_mic);
    sim.act(Action::UserSetMuted {
        phone: 0,
        muted: true,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert!(matches!(
        sim.phones[0].snapshot().intent,
        AudioIntent::Active {
            directions: ActiveDirections::MicOnly { muted: true },
            ..
        }
    ));
    assert!(sim.phone_hw[0].open_mic, "mute must keep hardware open");
    assert_eq!(sim.open_audio_counts[0], 1, "mute must not reopen audio");
    assert!(sim.desktop.snapshot().running.mic.is_none());
    sim.act(Action::UserSetMuted {
        phone: 0,
        muted: false,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert_eq!(sim.phones[0].snapshot().mic, DirectionView::Running);
    assert!(sim.phone_hw[0].open_mic);
    assert_eq!(sim.open_audio_counts[0], 1, "unmute must not reopen audio");
    assert!(sim.desktop.snapshot().running.mic.is_some());
    sim.act(Action::UserStop { phone: 0 });
    sim.deliver_all();
    sim.quiescence_oracle();
    let open_after_stop = sim.open_audio_counts[0];
    sim.act(Action::UserSetMuted {
        phone: 0,
        muted: false,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    let snap = sim.phones[0].snapshot();
    assert_eq!(snap.intent, AudioIntent::Stopped);
    assert_eq!(snap.mic, DirectionView::Stopped);
    assert!(!sim.phone_hw[0].open_mic);
    assert_eq!(sim.open_audio_counts[0], open_after_stop);
}

#[test]
fn manual_ip_tofu_requires_user_confirm_and_saves_desktop_name_not_phone_name() {
    let mut sim = Sim::new(3, &[true, true, false], 0);
    sim.act(Action::PairStartTofu { phone: 2 });
    sim.deliver_all();
    assert!(
        matches!(
            sim.phones[2].snapshot().pairing,
            PairingView::Confirming { .. }
        ),
        "TOFU pairing must wait for human confirmation: {:?}",
        sim.phones[2].snapshot().pairing
    );
    let pair_request = sim
        .wire_log
        .iter()
        .find_map(|(owner, message)| match message {
            ClientMessage::PairRequest { name, token, .. } if *owner == 2 => {
                Some((name.clone(), token.clone()))
            }
            _ => None,
        })
        .expect("PairRequest sent for TOFU");
    assert_eq!(pair_request.0, display("Phone 2"));
    assert_eq!(pair_request.1, None, "TOFU must not forward a token");
    assert!(
        sim.phones[2].snapshot().saved.is_empty(),
        "TOFU must not commit before confirmation"
    );
    sim.act(Action::PairConfirm {
        phone: 2,
        accepted: true,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    let snap = sim.phones[2].snapshot();
    assert_eq!(snap.pairing, PairingView::Idle);
    let saved = snap.saved.first().expect("desktop saved after confirm");
    assert_eq!(saved.name, display("Studio PC"));
    assert_ne!(saved.name, display("Phone 2"));
}

#[test]
fn audio_open_failed_does_not_hot_loop_reopen() {
    let mut registry = PhoneRegistry::new(cert(&[200]), vec![9]).unwrap();
    registry
        .remember(SavedDesktop::new(display("Studio A"), cert(&[7]), addr(DESKTOP_ADDR)).unwrap())
        .unwrap();
    let mut core = PhoneCore::new(0, registry, 0);
    let fx = core.handle(
        MonoMs(0),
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
    let op = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::OpenConnection { op, .. } => Some(*op),
            _ => None,
        })
        .expect("connect dials");
    let conn = ConnId(1);
    let fx = core.handle(
        MonoMs(1),
        PhoneEvent::Connected {
            conn,
            op,
            verified_cert: cert(&[7]),
            endpoint: addr(DESKTOP_ADDR),
        },
    );
    let (mut get_state, mut get_ownership) = (None, None);
    for effect in fx {
        if let PhoneEffect::SendWire { record, .. } = effect {
            match record.message {
                ClientMessage::GetState {} => get_state = Some(record.id),
                ClientMessage::GetOwnership {} => get_ownership = Some(record.id),
                _ => {}
            }
        }
    }
    let (get_state, get_ownership) = (get_state.unwrap(), get_ownership.unwrap());
    core.handle(
        MonoMs(2),
        PhoneEvent::RpcReply {
            conn,
            record: ServerRecord::Reply {
                id: get_state,
                message: ServerReply::Status {
                    revision: Revision(1),
                    running: omamic_state::wire::RunningStreams::default(),
                },
            },
        },
    );
    let fx = core.handle(
        MonoMs(3),
        PhoneEvent::RpcReply {
            conn,
            record: ServerRecord::Reply {
                id: get_ownership,
                message: ServerReply::Ownership(omamic_state::wire::Ownership {
                    generation: Generation(1),
                    state: omamic_state::wire::OwnershipState::OwnedBySelf,
                }),
            },
        },
    );
    let open_op = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::OpenAudio { op, .. } => Some(*op),
            _ => None,
        })
        .expect("audio opens");
    let fx = core.handle(
        MonoMs(4),
        PhoneEvent::AudioOpenFailed {
            op: open_op,
            failure: Failure::AudioUnavailable,
        },
    );
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, PhoneEffect::OpenAudio { .. }))
    );
    assert_eq!(core.snapshot().hardware, HardwareAudioState::Closed);
    assert_eq!(core.snapshot().error, Some(Failure::AudioUnavailable));
    for step in 1..=20u64 {
        let fx = core.handle(MonoMs(5 + step * 100), PhoneEvent::DeadlineReached);
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::OpenAudio { .. })),
            "AudioOpenFailed must not hot-loop reopen at step {step}: {fx:?}"
        );
    }
    // A fresh UserStart re-arms the open attempt.
    let fx = core.handle(
        MonoMs(3_000),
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
    let reopened = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::OpenAudio { op, .. } => Some(*op),
            _ => None,
        })
        .expect("fresh UserStart retries audio open");
    core.handle(
        MonoMs(3_001),
        PhoneEvent::AudioOpened {
            op: reopened,
            has_mic: true,
            has_playback: false,
        },
    );
    // A fault then close must also stay quiet until a fresh start/device event.
    let fx = core.handle(
        MonoMs(3_002),
        PhoneEvent::AudioFault {
            direction: Stream::Mic,
        },
    );
    let close_op = fx
        .iter()
        .find_map(|effect| match effect {
            PhoneEffect::CloseAudio { op } => Some(*op),
            _ => None,
        })
        .expect("fault closes hardware");
    let fx = core.handle(MonoMs(3_003), PhoneEvent::AudioClosed { op: close_op });
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, PhoneEffect::OpenAudio { .. }))
    );
    for step in 1..=10u64 {
        let fx = core.handle(MonoMs(3_100 + step * 100), PhoneEvent::DeadlineReached);
        assert!(
            !fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::OpenAudio { .. }))
        );
    }
    // AudioDeviceChanged clears the block and reopens.
    let fx = core.handle(MonoMs(5_000), PhoneEvent::AudioDeviceChanged);
    assert!(
        fx.iter()
            .any(|effect| matches!(effect, PhoneEffect::OpenAudio { .. }))
    );
}

#[test]
fn mitm_fingerprint_mismatch_rejected_before_pair_request() {
    let expected = cert(&[77]).fingerprint();
    let token_value = PairingToken::parse_hex("0123456789abcdef0123456789abcdef").unwrap();
    let fx = manual_pair_request(
        PairTrust::CameraQr {
            expected,
            token: token_value,
        },
        cert(&[99]),
    );
    assert!(
        fx.iter()
            .any(|effect| matches!(effect, PhoneEffect::CloseConnection { .. })),
        "mismatched fingerprint must close immediately, got {fx:?}"
    );
    assert!(
        !fx.iter().any(|effect| matches!(
            effect,
            PhoneEffect::SendWire {
                record: ClientRecord {
                    message: ClientMessage::PairRequest { .. },
                    ..
                },
                ..
            }
        )),
        "PairRequest must never be sent to an unverified peer, got {fx:?}"
    );
}

#[test]
fn deep_link_without_camera_qr_never_forwards_token() {
    let expected = cert(&[77]).fingerprint();
    let token = |trust: PairTrust| {
        let fx = manual_pair_request(trust, cert(&[77]));
        fx.iter().find_map(|effect| match effect {
            PhoneEffect::SendWire { record, .. } => match &record.message {
                ClientMessage::PairRequest { token: sent, .. } => Some(sent.clone()),
                _ => None,
            },
            _ => None,
        })
    };
    assert_eq!(
        token(PairTrust::RequireUserConfirm {
            expected: Some(expected)
        })
        .flatten(),
        None,
        "deep-link pairing must not forward any token"
    );
    assert_eq!(
        token(PairTrust::UserTrustedMode { expected }).flatten(),
        None,
        "trusted-mode pairing must not forward any token"
    );
    assert_eq!(
        token(PairTrust::CameraQr {
            expected,
            token: PairingToken::parse_hex("0123456789abcdef0123456789abcdef").unwrap(),
        })
        .flatten()
        .map(|sent| sent.as_str().to_string()),
        Some("0123456789abcdef0123456789abcdef".to_string()),
        "only a camera QR forwards its token"
    );
}

#[test]
fn epoch_max_exhaustion_does_not_deadlock() {
    // The true u32::MAX boundary is covered by the phone.rs unit test
    // (private counters); here repeated fault/restart cycles at the
    // reachable scale must keep epochs advancing with no wedge.
    let mut sim = sim2();
    sim.start_phone(0);
    let mut last_epoch = 0u32;
    for _ in 0..40 {
        sim.act(Action::AudioFault {
            phone: 0,
            mic: true,
        });
        sim.deliver_all();
        sim.act(Action::UserStart {
            phone: 0,
            takeover: None,
            mic: true,
            muted: false,
            playback: false,
        });
        sim.deliver_all();
        let epoch = sim
            .desktop
            .snapshot()
            .running
            .mic
            .expect("mic running after restart")
            .get()
            .get();
        assert!(epoch > last_epoch, "epoch must advance after fault restart");
        last_epoch = epoch;
        assert_ne!(
            sim.phones[0].snapshot().error,
            Some(Failure::EpochExhausted),
            "reachable-scale restarts must not exhaust"
        );
    }
    sim.quiescence_oracle();
}

#[test]
fn desktop_revision_rewind_across_reconnect_allows_apply_route() {
    let mut sim = sim2();
    sim.start_phone(0);
    sim.act(Action::ApplyRoute { phone: 0 });
    sim.deliver_all();
    sim.act(Action::ApplyRoute { phone: 0 });
    sim.deliver_all();
    assert_eq!(sim.desktop.snapshot().revision, Revision(2));
    sim.act(Action::DisconnectCode { phone: 0, kind: 0 });
    sim.deliver_all();
    sim.act(Action::Advance { ms: 2_000 });
    sim.deliver_except(|d| {
        matches!(
            d,
            Delivery::ToPhone(
                0,
                PhoneEvent::RpcReply {
                    record: ServerRecord::Reply {
                        message: ServerReply::Status { .. },
                        ..
                    },
                    ..
                }
            )
        )
    });
    let wire_before = sim.wire_log.len();
    sim.act(Action::ApplyRoute { phone: 0 });
    let expected_rewind = sim.wire_log[wire_before..].iter().any(|(owner, message)| {
        *owner == 0
            && matches!(
                message,
                ClientMessage::ApplyRoute {
                    expected_revision: Revision(0),
                    ..
                }
            )
    });
    assert!(
        expected_rewind,
        "fresh Connected must reset desktop-scoped revision to 0"
    );
    sim.deliver_all();
    sim.act(Action::ApplyRoute { phone: 0 });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert_eq!(
        sim.desktop.snapshot().revision,
        Revision(3),
        "apply after reconnect must succeed, not RevisionConflict forever"
    );
}

#[test]
fn stale_generation_after_release_cannot_reacquire() {
    let mut sim = sim2();
    sim.start_phone(0);
    let generation_at_acquire = sim.desktop.snapshot().generation;
    sim.act(Action::UserStop { phone: 0 });
    sim.deliver_all();
    assert_eq!(
        sim.desktop.snapshot().generation.0,
        generation_at_acquire.0 + 1,
        "Release must bump the lease generation"
    );
    assert!(sim.desktop.snapshot().lease_owner.is_none());
    sim.act(Action::UserStart {
        phone: 1,
        takeover: Some(generation_at_acquire),
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_all();
    assert!(
        sim.desktop.snapshot().lease_owner.is_none(),
        "stale generation must not reacquire the lease"
    );
    assert!(
        !sim.phones[1]
            .snapshot()
            .ownership
            .as_ref()
            .is_some_and(|ownership| ownership.owned_by_self()),
        "stale-generation phone must not own the lease"
    );
    let current = sim.desktop.snapshot().generation;
    sim.act(Action::UserStart {
        phone: 1,
        takeover: Some(current),
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_all();
    assert!(
        sim.phones[1]
            .snapshot()
            .ownership
            .as_ref()
            .is_some_and(|ownership| ownership.owned_by_self()),
        "current generation must acquire cleanly"
    );
}

#[test]
fn same_cert_reconnect_replaces_stale_self_cleanly() {
    let mut sim = sim2();
    sim.start_phone(0);
    let old_conn = sim
        .conn_phone
        .iter()
        .find(|(_, owner)| **owner == 0)
        .map(|(conn, _)| *conn)
        .expect("phone 0 connection");
    let generation_before = sim.desktop.snapshot().generation;
    let new_conn = sim.alloc_conn();
    sim.conn_phone.insert(new_conn, 0);
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::ConnectionOpened {
            conn: new_conn,
            cert: sim.phone_certs[0].clone(),
            source: PeerSourceId(99),
        }));
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::ConnectionAuthenticated {
            conn: new_conn,
        }));
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::WireIn {
            conn: new_conn,
            record: ClientRecord::new(
                ReqId::new(4242).unwrap(),
                ClientMessage::Acquire {
                    expected_generation: None,
                },
            ),
        }));
    sim.deliver_all();
    assert!(
        !sim.conn_phone.contains_key(&old_conn),
        "stale self connection must be deposed"
    );
    assert_eq!(
        sim.desktop.snapshot().lease_owner,
        Some(new_conn),
        "same-cert reconnect must take over cleanly"
    );
    assert!(
        sim.desktop.snapshot().generation.0 > generation_before.0,
        "takeover must bump the lease generation"
    );
    sim.quiescence_oracle();
}

#[test]
fn unauthenticated_message_closes_connection_immediately() {
    let mut sim = Sim::new(3, &[true, true, false], 0);
    let conn = sim.alloc_conn();
    sim.conn_phone.insert(conn, 2);
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::ConnectionOpened {
            conn,
            cert: sim.phone_certs[2].clone(),
            source: PeerSourceId(4242),
        }));
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::ConnectionAuthenticated {
            conn,
        }));
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::WireIn {
            conn,
            record: ClientRecord::new(ReqId::new(4242).unwrap(), ClientMessage::GetState {}),
        }));
    sim.deliver_all();
    assert!(
        sim.server_log.iter().any(|(phone, record)| {
            *phone == 2
                && matches!(
                    record,
                    ServerRecord::Reply {
                        message: ServerReply::Error {
                            code: Code::Unauthorized
                        },
                        ..
                    }
                )
        }),
        "unauthenticated GetState must get Unauthorized: {:?}",
        sim.server_log
    );
    assert!(
        sim.close_codes_seen
            .contains(&CloseCode::Ended.wire_value()),
        "unauthenticated connection must be closed with Ended"
    );
    assert!(
        !sim.conn_phone.contains_key(&conn),
        "unauthenticated connection must be dropped"
    );
    let replies_before = sim.server_log.len();
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::WireIn {
            conn,
            record: ClientRecord::new(ReqId::new(4243).unwrap(), ClientMessage::GetState {}),
        }));
    sim.deliver_all();
    assert_eq!(
        sim.server_log.len(),
        replies_before,
        "dropped connection must stay silent"
    );
}

#[test]
fn persisting_trust_watchdog_fails_closed_via_next_deadline() {
    let mut sim = Sim::new(3, &[true, true, false], 0);
    sim.act(Action::PairStart { phone: 2 });
    for _ in 0..80 {
        if matches!(
            sim.phones[2].snapshot().pairing,
            PairingView::Confirming { .. }
        ) {
            break;
        }
        assert!(sim.deliver_one(), "pairing queue drained before Confirming");
    }
    assert!(matches!(
        sim.phones[2].snapshot().pairing,
        PairingView::Confirming { .. }
    ));
    sim.act(Action::PairConfirm {
        phone: 2,
        accepted: true,
    });
    sim.deliver_except(|d| matches!(d, Delivery::ToDesktop(DesktopEvent::TrustPersisted { .. })));
    assert!(
        sim.desktop.snapshot().pairing_active,
        "PersistingTrust must be active while its ack is held"
    );
    assert_eq!(
        sim.desktop.next_deadline(),
        Some(MonoMs(sim.now_ms + PERSIST_TIMEOUT_MS)),
        "next_deadline must surface the persist deadline"
    );
    sim.act(Action::Advance {
        ms: PERSIST_TIMEOUT_MS + 1,
    });
    sim.deliver_except(|d| matches!(d, Delivery::ToDesktop(DesktopEvent::TrustPersisted { .. })));
    let snap = sim.desktop.snapshot();
    assert!(
        snap.failed,
        "watchdog expiry must fail closed, not return to Idle"
    );
    assert!(!snap.pairing_active, "pairing slot must be gone");
    assert!(
        snap.trusted_fingerprints.is_empty(),
        "in-memory trust must be cleared on fail-closed"
    );
    assert!(
        sim.close_codes_seen
            .contains(&CloseCode::Storage.wire_value()),
        "all connections must close with Storage on fail-closed"
    );
    sim.deliver_all();
    assert!(
        sim.desktop.snapshot().failed,
        "a late persist ack must not resurrect the core"
    );
    assert!(sim.phones[2].snapshot().saved.is_empty());
}

fn owner_core(mic_available: bool) -> (DesktopCore, ConnId) {
    let mut trust = TrustStore::new();
    trust = trust
        .approve(&cert(&[100]), &display("Phone 0"), UnixSecs(0), None)
        .expect("seed trust");
    let mut core = DesktopCore::new(
        DesktopConfig {
            desktop_cert: cert(&[77]),
            mic_available,
            voice_runtime: VoiceRuntime::Off,
            trusted_mode: false,
            platform: PlatformText::new("Linux").expect("platform"),
            name: endpoint_text("Studio PC"),
            endpoints: EndpointList::new(vec![]).expect("endpoints"),
            suppression_algorithms: SuppressionList::new(vec![Suppression::None])
                .expect("suppression list"),
            persisted: PersistedSettings::default(),
        },
        trust,
    );
    let conn = ConnId(1);
    core.handle(
        MonoMs(0),
        UnixSecs(0),
        DesktopEvent::ConnectionOpened {
            conn,
            cert: cert(&[100]),
            source: PeerSourceId(1),
        },
    );
    core.handle(
        MonoMs(0),
        UnixSecs(0),
        DesktopEvent::ConnectionAuthenticated { conn },
    );
    let fx = wire_effects(
        &mut core,
        conn,
        1,
        ClientMessage::Acquire {
            expected_generation: None,
        },
    );
    assert!(
        fx.iter()
            .any(|effect| matches!(effect, DesktopEffect::AcquireAudioHardware { .. })),
        "owner_core must hold the lease: {fx:?}"
    );
    (core, conn)
}

fn wire_effects(
    core: &mut DesktopCore,
    conn: ConnId,
    req: u32,
    message: ClientMessage,
) -> Vec<DesktopEffect> {
    core.handle(
        MonoMs(0),
        UnixSecs(0),
        DesktopEvent::WireIn {
            conn,
            record: ClientRecord::new(ReqId::new(req).expect("req id"), message),
        },
    )
}

fn rejected_code(effects: &[DesktopEffect]) -> Option<Code> {
    effects.iter().find_map(|effect| match effect {
        DesktopEffect::Send {
            record:
                ServerRecord::Reply {
                    message: ServerReply::Error { code },
                    ..
                },
            ..
        } => Some(*code),
        _ => None,
    })
}

#[test]
fn rejected_start_never_emits_start_mic_stream() {
    let epoch1 = Epoch::new(1).expect("epoch 1");
    let epoch2 = Epoch::new(2).expect("epoch 2");

    // Mic unavailable: RouteConflict, and no stream effect at all.
    let (mut core, conn) = owner_core(false);
    let fx = wire_effects(
        &mut core,
        conn,
        2,
        ClientMessage::Start {
            stream: Stream::Mic,
            epoch: epoch1,
        },
    );
    assert_eq!(rejected_code(&fx), Some(Code::RouteConflict), "{fx:?}");
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, DesktopEffect::StartMicStream { .. })),
        "rejected start emitted StartMicStream: {fx:?}"
    );
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, DesktopEffect::SpawnVoiceWorker { .. })),
        "rejected start spawned a worker: {fx:?}"
    );

    // Busy: a second Start while the first is Starting is rejected.
    let (mut core, conn) = owner_core(true);
    let fx = wire_effects(
        &mut core,
        conn,
        2,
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
        .expect("accepted start spawns a worker");
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, DesktopEffect::StartMicStream { .. })),
        "start must not emit StartMicStream before the worker is ready: {fx:?}"
    );
    let fx = wire_effects(
        &mut core,
        conn,
        3,
        ClientMessage::Start {
            stream: Stream::Mic,
            epoch: epoch2,
        },
    );
    assert_eq!(rejected_code(&fx), Some(Code::Busy), "{fx:?}");
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, DesktopEffect::StartMicStream { .. })),
        "busy start emitted StartMicStream: {fx:?}"
    );

    // Stale epoch: after a completed start/stop cycle, epoch 1 is replayed.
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
        .expect("worker-ready must emit StartMicStream");
    assert!(
        !fx.iter().any(|effect| matches!(
            effect,
            DesktopEffect::Send {
                record: ServerRecord::Reply { .. },
                ..
            }
        )),
        "worker-ready must not reply before the stream acks: {fx:?}"
    );
    let fx = core.handle(
        MonoMs(0),
        UnixSecs(0),
        DesktopEvent::MicStreamStarted {
            op: stream_op,
            result: Ok(()),
        },
    );
    assert!(
        fx.iter().any(|effect| matches!(
            effect,
            DesktopEffect::Send {
                record: ServerRecord::Reply {
                    message: ServerReply::Status { .. },
                    ..
                },
                ..
            }
        )),
        "stream-started ack must reply Status: {fx:?}"
    );
    let fx = wire_effects(
        &mut core,
        conn,
        4,
        ClientMessage::Stop {
            stream: Stream::Mic,
        },
    );
    assert!(
        fx.iter()
            .any(|effect| matches!(effect, DesktopEffect::StopMicStream)),
        "stop must emit StopMicStream: {fx:?}"
    );
    let fx = wire_effects(
        &mut core,
        conn,
        5,
        ClientMessage::Start {
            stream: Stream::Mic,
            epoch: epoch1,
        },
    );
    assert_eq!(rejected_code(&fx), Some(Code::Invalid), "{fx:?}");
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, DesktopEffect::StartMicStream { .. })),
        "stale start emitted StartMicStream: {fx:?}"
    );
}

#[test]
fn capture_faulted_stops_playback_without_touching_mic_or_availability() {
    let mut sim = sim2();
    let conn = sim.alloc_conn();
    sim.conn_phone.insert(conn, 0);
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::ConnectionOpened {
            conn,
            cert: sim.phone_certs[0].clone(),
            source: PeerSourceId(1),
        }));
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::ConnectionAuthenticated {
            conn,
        }));
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::WireIn {
            conn,
            record: ClientRecord::new(
                ReqId::new(10).unwrap(),
                ClientMessage::Acquire {
                    expected_generation: None,
                },
            ),
        }));
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::WireIn {
            conn,
            record: ClientRecord::new(
                ReqId::new(11).unwrap(),
                ClientMessage::Start {
                    stream: Stream::Mic,
                    epoch: Epoch::new(1).unwrap(),
                },
            ),
        }));
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::WireIn {
            conn,
            record: ClientRecord::new(
                ReqId::new(12).unwrap(),
                ClientMessage::Start {
                    stream: Stream::Playback,
                    epoch: Epoch::new(1).unwrap(),
                },
            ),
        }));
    sim.deliver_all();
    let running = sim.desktop.snapshot().running;
    assert!(
        running.mic.is_some(),
        "mic running before fault: {running:?}"
    );
    assert!(
        running.playback.is_some(),
        "playback running before fault: {running:?}"
    );

    let fx = sim.desktop.handle(
        sim.now(),
        sim.wall(),
        DesktopEvent::StreamFaulted {
            stream: Stream::Playback,
        },
    );
    assert!(
        fx.iter()
            .any(|effect| matches!(effect, DesktopEffect::StopPlaybackStream)),
        "capture fault must emit StopPlaybackStream: {fx:?}"
    );
    assert!(
        !fx.iter()
            .any(|effect| matches!(effect, DesktopEffect::StopMicStream)),
        "capture fault must not emit StopMicStream: {fx:?}"
    );
    sim.process_desktop_effects(fx);
    sim.deliver_all();

    let snap = sim.desktop.snapshot();
    assert!(
        snap.running.mic.is_some(),
        "mic must keep running after capture fault"
    );
    assert!(
        snap.running.playback.is_none(),
        "playback must stop after capture fault"
    );
    assert!(
        sim.server_log.iter().rev().any(|(_, record)| matches!(
            record,
            ServerRecord::Push {
                message: ServerPush::DesktopRoutes(routes)
            } if routes.mic_available == Some(true)
        )),
        "mic availability must stay true after capture fault"
    );
    sim.quiescence_oracle();
}

#[test]
fn mic_worker_failed_during_restart_emits_stop_mic_stream() {
    let mut sim = sim2();
    sim.start_phone(0);
    let previous_epoch = sim
        .desktop
        .snapshot()
        .running
        .mic
        .expect("mic running before restart");
    let conn = sim
        .conn_phone
        .iter()
        .find(|(_, owner)| **owner == 0)
        .map(|(conn, _)| *conn)
        .expect("phone 0 connection");
    sim.fault_next_worker_failed = true;
    sim.queue
        .push_back(Delivery::ToDesktop(DesktopEvent::WireIn {
            conn,
            record: ClientRecord::new(
                ReqId::new(777).unwrap(),
                ClientMessage::Start {
                    stream: Stream::Mic,
                    epoch: Epoch::new(2).unwrap(),
                },
            ),
        }));
    sim.deliver_all();
    let snap = sim.desktop.snapshot();
    assert_ne!(
        snap.running.mic,
        Some(previous_epoch),
        "failed restart must stop the previously running mic stream"
    );
    assert_eq!(
        snap.running.mic,
        Some(Epoch::new(2).expect("epoch 2")),
        "authoritative Status running None lets the phone restart cleanly"
    );
    assert!(
        sim.server_log.iter().any(|(phone, record)| {
            *phone == 0
                && matches!(
                    record,
                    ServerRecord::Reply {
                        id,
                        message: ServerReply::Error { code: Code::Busy }
                    } if id.get().get() == 777
                )
        }),
        "restart start must be answered Busy: {:?}",
        sim.server_log
    );
    sim.quiescence_oracle();
}

#[test]
fn user_cancel_pair_aborts_any_pairing_phase_without_touching_live_session() {
    use omamic_state::phone::ConnectionView;
    use omamic_state::wire::{Ownership, OwnershipState, RunningStreams};

    fn live_core() -> PhoneCore {
        let mut registry = PhoneRegistry::new(cert(&[200]), vec![9]).unwrap();
        registry
            .remember(
                SavedDesktop::new(display("Studio A"), cert(&[7]), addr("192.0.2.1:47165"))
                    .unwrap(),
            )
            .unwrap();
        let mut core = PhoneCore::new(0, registry, 0);
        core.handle(
            MonoMs(0),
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
        let fx = core.handle(
            MonoMs(1),
            PhoneEvent::Connected {
                conn: ConnId(1),
                op: OpId(1),
                verified_cert: cert(&[7]),
                endpoint: addr("192.0.2.1:47165"),
            },
        );
        let (mut get_state, mut get_ownership) = (None, None);
        for effect in &fx {
            if let PhoneEffect::SendWire { record, .. } = effect {
                match record.message {
                    ClientMessage::GetState {} => get_state = Some(record.id),
                    ClientMessage::GetOwnership {} => get_ownership = Some(record.id),
                    _ => {}
                }
            }
        }
        let (get_state, get_ownership) = (get_state.unwrap(), get_ownership.unwrap());
        core.handle(
            MonoMs(2),
            PhoneEvent::RpcReply {
                conn: ConnId(1),
                record: ServerRecord::Reply {
                    id: get_state,
                    message: ServerReply::Status {
                        revision: Revision(1),
                        running: RunningStreams::default(),
                    },
                },
            },
        );
        let fx = core.handle(
            MonoMs(3),
            PhoneEvent::RpcReply {
                conn: ConnId(1),
                record: ServerRecord::Reply {
                    id: get_ownership,
                    message: ServerReply::Ownership(Ownership {
                        generation: Generation(1),
                        state: OwnershipState::OwnedBySelf,
                    }),
                },
            },
        );
        let open_op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenAudio { op, .. } => Some(*op),
                _ => None,
            })
            .expect("hardware opens after ownership");
        let fx = core.handle(
            MonoMs(4),
            PhoneEvent::AudioOpened {
                op: open_op,
                has_mic: true,
                has_playback: false,
            },
        );
        let (start_req, epoch) = fx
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
            .expect("mic start is sent");
        core.handle(
            MonoMs(5),
            PhoneEvent::RpcReply {
                conn: ConnId(1),
                record: ServerRecord::Reply {
                    id: start_req,
                    message: ServerReply::Status {
                        revision: Revision(1),
                        running: RunningStreams {
                            mic: Some(epoch),
                            playback: None,
                        },
                    },
                },
            },
        );
        assert_eq!(core.snapshot().mic, DirectionView::Running);
        core
    }

    let mut core = live_core();
    let mut now = 10u64;
    for phase in 0..5 {
        let pair_conn = ConnId(10 + phase);
        let fx = core.handle(
            MonoMs(now),
            PhoneEvent::UserPair {
                endpoint: addr("192.0.2.2:47165"),
                id: DeviceId([3; 16]),
                phone_name: display("Phone 2"),
                desktop_name: display("Desktop B"),
                trust: PairTrust::RequireUserConfirm {
                    expected: Some(cert(&[8]).fingerprint()),
                },
                phone_nonce: [5; 32],
            },
        );
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, tls, .. } => {
                    assert!(matches!(tls, omamic_state::phone::ConnectTls::Provisional));
                    Some(*op)
                }
                _ => None,
            })
            .expect("pairing opens a provisional connection");
        if phase >= 1 {
            let fx = core.handle(
                MonoMs(now + 1),
                PhoneEvent::Connected {
                    conn: pair_conn,
                    op,
                    verified_cert: cert(&[8]),
                    endpoint: addr("192.0.2.2:47165"),
                },
            );
            if phase >= 2 {
                let pair_req = fx
                    .iter()
                    .find_map(|effect| match effect {
                        PhoneEffect::SendWire { record, .. } => match record.message {
                            ClientMessage::PairRequest { .. } => Some(record.id),
                            _ => None,
                        },
                        _ => None,
                    })
                    .expect("pair request sent after fingerprint match");
                let fx = core.handle(
                    MonoMs(now + 2),
                    PhoneEvent::RpcReply {
                        conn: pair_conn,
                        record: ServerRecord::Reply {
                            id: pair_req,
                            message: ServerReply::PairNonce { nonce: [4; 32] },
                        },
                    },
                );
                if phase >= 3 {
                    let reveal_req = fx
                        .iter()
                        .find_map(|effect| match effect {
                            PhoneEffect::SendWire { record, .. } => match record.message {
                                ClientMessage::PairReveal { .. } => Some(record.id),
                                _ => None,
                            },
                            _ => None,
                        })
                        .expect("pair reveal sent after nonce");
                    core.handle(
                        MonoMs(now + 3),
                        PhoneEvent::RpcReply {
                            conn: pair_conn,
                            record: ServerRecord::Reply {
                                id: reveal_req,
                                message: ServerReply::PairAwaitingConfirm {
                                    id: DeviceId([3; 16]),
                                },
                            },
                        },
                    );
                    if phase >= 4 {
                        core.handle(
                            MonoMs(now + 4),
                            PhoneEvent::UserPairConfirm { accepted: true },
                        );
                    }
                }
            }
        }
        assert_ne!(
            core.snapshot().pairing,
            PairingView::Idle,
            "phase {phase} must be active before cancel"
        );
        let fx = core.handle(MonoMs(now + 9), PhoneEvent::UserCancelPair);
        let snap = core.snapshot();
        assert_eq!(snap.pairing, PairingView::Idle, "phase {phase}");
        assert!(
            matches!(&snap.connection, ConnectionView::Connected { fingerprint, .. } if *fingerprint == cert(&[7]).fingerprint()),
            "live session must survive cancel at phase {phase}: {:?}",
            snap.connection
        );
        assert!(snap.intent.is_active(), "phase {phase}");
        assert_eq!(snap.mic, DirectionView::Running, "phase {phase}");
        assert!(
            !snap
                .saved
                .iter()
                .any(|d| d.fingerprint == cert(&[8]).fingerprint()),
            "cancelled pairing must not pin Desktop B at phase {phase}"
        );
        if phase >= 1 {
            assert!(
                fx.iter().any(|effect| matches!(
                    effect,
                    PhoneEffect::CloseConnection { conn } if *conn == pair_conn
                )),
                "cancel at phase {phase} closes the pairing connection: {fx:?}"
            );
        }
        now += 20;
    }
}

#[test]
fn terminal_pairing_decline_closes_both_phone_and_desktop_connections() {
    let mut sim = Sim::new(2, &[true, false], 0);
    for attempt in 0..17 {
        sim.decline_next_human = true;
        let closes_before = sim.desktop_closes.len();
        sim.act(Action::PairStart { phone: 1 });
        sim.deliver_all();
        assert_eq!(sim.phones[1].snapshot().pairing, PairingView::Idle);
        assert!(
            sim.desktop_closes[closes_before..]
                .iter()
                .any(|(_, code)| *code == CloseCode::Ended),
            "desktop must close the declined pairing connection (attempt {attempt})"
        );
        assert!(
            sim.phones[1].snapshot().saved.is_empty(),
            "declined pairing must persist nothing"
        );
        assert!(
            sim.conn_phone.values().all(|phone| *phone != 1),
            "phone connection leaked after decline attempt {attempt}"
        );
        assert!(
            sim.desktop.snapshot().peers.is_empty(),
            "desktop peer leaked after decline attempt {attempt}"
        );
        assert!(
            sim.desktop
                .snapshot()
                .trusted_fingerprints
                .iter()
                .all(|fp| *fp != sim.phone_certs[1].fingerprint()),
            "declined phone must not be trusted"
        );
        sim.act(Action::Advance { ms: 30_001 });
        sim.deliver_all();
    }
    sim.quiescence_oracle();
}

#[test]
fn playback_only_to_duplex_reopens_missing_mic_direction() {
    let mut sim = sim2();
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: false,
        muted: false,
        playback: true,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert_eq!(
        sim.phones[0].snapshot().hardware,
        HardwareAudioState::Open {
            has_mic: false,
            has_playback: true,
            path: AudioPathPrefs::default()
        }
    );
    let opens_before = sim.open_audio_counts[0];
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: true,
        muted: false,
        playback: true,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert_eq!(
        sim.phones[0].snapshot().hardware,
        HardwareAudioState::Open {
            has_mic: true,
            has_playback: true,
            path: AudioPathPrefs::default()
        }
    );
    assert!(
        sim.phone_hw[0].open_mic,
        "missing mic direction must reopen with mic enabled"
    );
    assert_eq!(
        sim.open_audio_counts[0],
        opens_before + 1,
        "missing mic direction requires exactly one close+reopen cycle"
    );
}

#[test]
fn muted_start_and_unmute_keep_hardware_open_without_reopen() {
    let mut sim = sim2();
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: true,
        muted: true,
        playback: false,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert_eq!(
        sim.phones[0].snapshot().hardware,
        HardwareAudioState::Open {
            has_mic: true,
            has_playback: false,
            path: AudioPathPrefs::default()
        },
        "Option A opens the mic hardware even when starting muted"
    );
    assert!(sim.phone_hw[0].open_mic);
    assert_eq!(sim.open_audio_counts[0], 1);
    assert!(sim.desktop.snapshot().running.mic.is_none());
    sim.act(Action::UserSetMuted {
        phone: 0,
        muted: false,
    });
    sim.deliver_all();
    sim.quiescence_oracle();
    assert_eq!(
        sim.phones[0].snapshot().hardware,
        HardwareAudioState::Open {
            has_mic: true,
            has_playback: false,
            path: AudioPathPrefs::default()
        }
    );
    assert!(sim.phone_hw[0].open_mic);
    assert_eq!(
        sim.open_audio_counts[0], 1,
        "unmuting must not reopen Oboe hardware"
    );
    assert_eq!(sim.phones[0].snapshot().mic, DirectionView::Running);
    assert!(sim.desktop.snapshot().running.mic.is_some());
}

#[test]
fn opening_timeout_latches_audio_failure_and_recovers_on_device_change() {
    let mut sim = sim2();
    sim.drop_next_audio_opened = true;
    sim.act(Action::UserStart {
        phone: 0,
        takeover: None,
        mic: true,
        muted: false,
        playback: false,
    });
    sim.deliver_all();
    assert_eq!(sim.open_audio_counts[0], 1);
    assert!(matches!(
        sim.phones[0].snapshot().hardware,
        HardwareAudioState::Opening { .. }
    ));
    sim.act(Action::Advance { ms: 2_001 });
    sim.deliver_all();
    let snap = sim.phones[0].snapshot();
    assert_eq!(
        snap.hardware,
        HardwareAudioState::Closed,
        "Opening timeout must close the hardware state"
    );
    assert_eq!(snap.error, Some(Failure::AudioUnavailable));
    assert_eq!(
        sim.open_audio_counts[0], 1,
        "Opening timeout must latch the failure instead of hot-looping"
    );
    for _ in 0..3 {
        sim.act(Action::Advance { ms: 2_000 });
        sim.deliver_all();
        assert_eq!(sim.open_audio_counts[0], 1);
    }
    sim.act(Action::AudioDeviceChanged { phone: 0 });
    sim.deliver_all();
    sim.quiescence_oracle();
    let snap = sim.phones[0].snapshot();
    assert_eq!(snap.error, None);
    assert_eq!(
        snap.hardware,
        HardwareAudioState::Open {
            has_mic: true,
            has_playback: false,
            path: AudioPathPrefs::default()
        }
    );
    assert_eq!(sim.open_audio_counts[0], 2);
}

#[test]
fn abandoning_connecting_dial_emits_cancel_dial() {
    fn pairing_core() -> PhoneCore {
        let mut registry = PhoneRegistry::new(cert(&[200]), vec![9]).unwrap();
        for (byte, name) in [(7u8, "Studio A"), (8u8, "Studio B")] {
            registry
                .remember(
                    SavedDesktop::new(
                        display(name),
                        cert(&[byte]),
                        addr(&format!("192.0.2.{}:47165", byte)),
                    )
                    .unwrap(),
                )
                .unwrap();
        }
        registry.select(&cert(&[7]).fingerprint()).unwrap();
        PhoneCore::new(0, registry, 0)
    }
    fn start_dial(core: &mut PhoneCore) -> OpId {
        let fx = core.handle(MonoMs(0), PhoneEvent::UserConnect);
        let op = fx
            .iter()
            .find_map(|effect| match effect {
                PhoneEffect::OpenConnection { op, .. } => Some(*op),
                _ => None,
            })
            .expect("UserConnect opens a dial");
        assert!(matches!(
            core.snapshot().connection,
            omamic_state::phone::ConnectionView::Connecting
        ));
        op
    }
    type DialAction = Box<dyn Fn(&mut PhoneCore) -> Vec<PhoneEffect>>;
    let cases: Vec<(&str, DialAction)> = vec![
        (
            "UserStop",
            Box::new(|core| core.handle(MonoMs(1), PhoneEvent::UserStop)),
        ),
        (
            "UserDisconnect",
            Box::new(|core| core.handle(MonoMs(1), PhoneEvent::UserDisconnect)),
        ),
        (
            "UserSelectDesktop",
            Box::new(|core| {
                core.handle(
                    MonoMs(1),
                    PhoneEvent::UserSelectDesktop {
                        fingerprint: cert(&[8]).fingerprint(),
                    },
                )
            }),
        ),
        (
            "UserForgetDesktop",
            Box::new(|core| {
                core.handle(
                    MonoMs(1),
                    PhoneEvent::UserForgetDesktop {
                        fingerprint: cert(&[7]).fingerprint(),
                    },
                )
            }),
        ),
        (
            "ConnectDeadline",
            Box::new(|core| core.handle(MonoMs(CONNECT_DEADLINE_MS), PhoneEvent::DeadlineReached)),
        ),
    ];
    for (name, action) in cases {
        let mut core = pairing_core();
        let op = start_dial(&mut core);
        let fx = action(&mut core);
        assert!(
            fx.iter()
                .any(|effect| matches!(effect, PhoneEffect::CancelDial { op: cancelled } if *cancelled == op)),
            "{name} must cancel the abandoned dial {op:?}: {fx:?}"
        );
    }
}
