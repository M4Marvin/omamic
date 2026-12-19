use crate::log::warning;
use crate::persistence::PersistenceHandle;
use crate::ui_state::{PowerEvent, UiCommand, UiState};
use omamic_core::transport::{self, Control};
use omamic_state::desktop::{
    DesktopConfig, DesktopCore, DesktopEffect, DesktopEvent, MAX_CONNECTIONS, PeerSourceId,
};
use omamic_state::trust::{SavedPeer, TrustStore};
use omamic_state::types::{
    CertDer, CloseCode, Code, ConnId, DisplayName, EndpointList, EndpointText, Epoch, Fingerprint,
    MonoMs, OpId, PairToken, Route, Stream, UnixSecs, VoiceSettings,
};
use omamic_state::wire::{self, ServerPush, ServerRecord, ServerReply};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const QR_TTL_MS: u64 = 300_000;

fn log_desktop_event(event: &DesktopEvent) {
    use crate::log::debug;
    match event {
        DesktopEvent::MicStreamStarted { op, result } => {
            debug!("mic stream started op={op:?} result={result:?}");
        }
        DesktopEvent::PlaybackStreamStarted { op, result } => {
            debug!("playback stream started op={op:?} result={result:?}");
        }
        DesktopEvent::VoiceRuntimeChanged {
            session_op,
            worker_op,
            runtime,
        } => {
            debug!(
                "voice runtime changed session={session_op:?} worker={worker_op:?} runtime={runtime:?}"
            );
        }
        DesktopEvent::RouteOpened { op, result } => match result {
            Ok(()) => debug!("route opened op={op:?} result=ok"),
            Err(code) => warning!("route open failed op={op:?} code={code:?}"),
        },
        _ => {}
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairSnapshot {
    pub uri: Option<String>,
    pub endpoint: Option<String>,
    pub verification_code: Option<String>,
    pub connected_phone: Option<String>,
}

pub enum CoordinatorInput {
    Desktop(DesktopEvent),
    NewConnection {
        conn: quinn::Connection,
        source: PeerSourceId,
    },
    ForgetPeer {
        query: String,
        reply: oneshot::Sender<Result<String, String>>,
    },
    ForgetAll {
        reply: oneshot::Sender<Result<Vec<String>, String>>,
    },
    PairStart(oneshot::Sender<PairSnapshot>),
    PairStop,
    OutputsChanged {
        endpoints: EndpointList,
        resolved: Option<EndpointText>,
    },
    MicAvailabilityChanged(bool),
    VoiceRuntimeChanged {
        session_op: OpId,
        worker_op: Option<OpId>,
        runtime: omamic_state::types::VoiceRuntime,
    },
    PumpFault {
        session_op: OpId,
        fault: crate::media_pump::PumpFault,
    },
    ListTrusted(oneshot::Sender<Vec<SavedPeer>>),
}

pub trait CoordinatorRuntime: Send + Sync {
    fn spawn_voice_worker(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        voice: VoiceSettings,
        epoch: Epoch,
    );
    fn start_mic_stream(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        worker_op: OpId,
        epoch: Epoch,
    );
    fn stop_mic_stream(&self);
    fn start_playback_stream(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        epoch: Epoch,
    );
    fn stop_playback_stream(&self);
    fn prepare_voice_worker(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        voice: VoiceSettings,
    );
    fn configure_voice_worker(&self, op: OpId, voice: VoiceSettings);
    fn retire_voice_worker(&self, op: OpId);
    fn swap_voice_worker(&self, op: OpId);
    fn open_route(&self, tx: &mpsc::UnboundedSender<CoordinatorInput>, op: OpId, route: Route);
    fn attach_session_hardware(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        conn: ConnId,
        session_op: OpId,
        quinn_conn: quinn::Connection,
    );
    fn release_session_hardware(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        session_op: OpId,
        force: bool,
    );
    fn request_human_approval(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        code: String,
        name: DisplayName,
        replaces: Option<(String, u64)>,
    );
    fn request_human_approval_from(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        code: String,
        name: DisplayName,
        replaces: Option<(String, u64)>,
        remote_addr: std::net::SocketAddr,
    ) {
        let _ = remote_addr;
        self.request_human_approval(tx, op, code, name, replaces);
    }
    fn cancel_human_approval(&self, op: OpId);
    fn force_reset_audio_hardware(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        session_op: OpId,
    );
    fn generate_nonce(&self) -> Result<[u8; 32], String> {
        let mut nonce = [0u8; 32];
        getrandom::fill(&mut nonce).map_err(|error| error.to_string())?;
        if nonce == [0u8; 32] {
            return Err("entropy source returned a zero nonce".into());
        }
        Ok(nonce)
    }
    fn refresh_discovery(&self, pairing_uri: Option<String>);
    fn on_power_resume(&self);
    fn await_in_flight_release(&self) -> Pin<Box<dyn Future<Output = ()> + Send>>;
    fn escalate_in_flight_release_for_shutdown(&self);
}

#[derive(Clone)]
pub struct CoordinatorHandle {
    input_tx: mpsc::UnboundedSender<CoordinatorInput>,
    shutdown_tx: Arc<watch::Sender<bool>>,
}

impl CoordinatorHandle {
    pub fn accept_connection(&self, conn: quinn::Connection, source: PeerSourceId) -> bool {
        self.input_tx
            .send(CoordinatorInput::NewConnection { conn, source })
            .is_ok()
    }

    pub async fn list_trusted(&self) -> Result<Vec<SavedPeer>, String> {
        let (reply, rx) = oneshot::channel();
        self.input_tx
            .send(CoordinatorInput::ListTrusted(reply))
            .map_err(|_| "coordinator is gone".to_string())?;
        rx.await
            .map_err(|_| "coordinator dropped the reply".to_string())
    }

    pub async fn forget_peer(&self, query: &str) -> Result<String, String> {
        let (reply, rx) = oneshot::channel();
        self.input_tx
            .send(CoordinatorInput::ForgetPeer {
                query: query.to_string(),
                reply,
            })
            .map_err(|_| "coordinator is gone".to_string())?;
        rx.await
            .map_err(|_| "coordinator dropped the reply".to_string())?
    }

    pub async fn forget_all(&self) -> Result<Vec<String>, String> {
        let (reply, rx) = oneshot::channel();
        self.input_tx
            .send(CoordinatorInput::ForgetAll { reply })
            .map_err(|_| "coordinator is gone".to_string())?;
        rx.await
            .map_err(|_| "coordinator dropped the reply".to_string())?
    }

    pub async fn pair_start(&self) -> Result<PairSnapshot, String> {
        let (reply, rx) = oneshot::channel();
        self.input_tx
            .send(CoordinatorInput::PairStart(reply))
            .map_err(|_| "coordinator is gone".to_string())?;
        rx.await
            .map_err(|_| "coordinator dropped the reply".to_string())
    }

    pub fn pair_stop(&self) -> bool {
        self.input_tx.send(CoordinatorInput::PairStop).is_ok()
    }

    pub fn on_outputs_changed(
        &self,
        endpoints: EndpointList,
        resolved: Option<EndpointText>,
    ) -> bool {
        self.input_tx
            .send(CoordinatorInput::OutputsChanged {
                endpoints,
                resolved,
            })
            .is_ok()
    }

    pub fn on_mic_availability_changed(&self, available: bool) -> bool {
        self.input_tx
            .send(CoordinatorInput::MicAvailabilityChanged(available))
            .is_ok()
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }
}

#[cfg(all(test, target_os = "linux"))]
pub fn spawn(
    config: DesktopConfig,
    trust: TrustStore,
    ui: Arc<UiState>,
    make_persistence: impl FnOnce(mpsc::UnboundedSender<CoordinatorInput>) -> PersistenceHandle,
    runtime: Arc<dyn CoordinatorRuntime>,
) -> (CoordinatorHandle, JoinHandle<()>) {
    spawn_with_shutdown(
        config,
        trust,
        ui,
        make_persistence,
        runtime,
        Arc::new(AtomicBool::new(false)),
    )
}

pub fn spawn_with_shutdown(
    config: DesktopConfig,
    trust: TrustStore,
    ui: Arc<UiState>,
    make_persistence: impl FnOnce(mpsc::UnboundedSender<CoordinatorInput>) -> PersistenceHandle,
    runtime: Arc<dyn CoordinatorRuntime>,
    shutting_down: Arc<AtomicBool>,
) -> (CoordinatorHandle, JoinHandle<()>) {
    let (input_tx, input_rx) = mpsc::unbounded_channel();
    let persistence = make_persistence(input_tx.clone());
    let ui_rx = ui
        .take_command_rx()
        .expect("UiState command receiver taken twice");
    let desktop_fingerprint = config.desktop_cert.fingerprint();
    let desktop_name = DisplayName::new(config.name.as_str())
        .unwrap_or_else(|| DisplayName::new("Phone").expect("static valid display name"));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let handle = CoordinatorHandle {
        input_tx: input_tx.clone(),
        shutdown_tx: Arc::new(shutdown_tx),
    };
    let task = tokio::spawn(run(
        State {
            core: DesktopCore::new(config, trust),
            ui,
            persistence,
            runtime,
            input_tx,
            connections: BTreeMap::new(),
            closing_connections: BTreeMap::new(),
            next_conn: 1,
            synced_names: BTreeMap::new(),
            active_session: None,
            workers: BTreeSet::new(),
            desktop_fingerprint,
            desktop_name,
            active_verification_code: None,
            origin: tokio::time::Instant::now(),
            shutting_down,
        },
        input_rx,
        ui_rx,
        shutdown_rx,
    ));
    (handle, task)
}

struct ConnHandle {
    quinn: quinn::Connection,
    remote_addr: std::net::SocketAddr,
    out_tx: Option<mpsc::Sender<ServerRecord>>,
    preempt_tx: Option<oneshot::Sender<CloseCode>>,
    task: JoinHandle<()>,
}

fn is_terminal_record(record: &ServerRecord) -> bool {
    match record {
        ServerRecord::Reply { message, .. } => matches!(
            message,
            ServerReply::PairFinal { .. }
                | ServerReply::Error {
                    code: Code::Unauthorized
                }
        ),
        ServerRecord::Push { message } => matches!(message, ServerPush::PairFinal { .. }),
    }
}

struct State {
    core: DesktopCore,
    desktop_fingerprint: Fingerprint,
    desktop_name: DisplayName,
    ui: Arc<UiState>,
    persistence: PersistenceHandle,
    runtime: Arc<dyn CoordinatorRuntime>,
    input_tx: mpsc::UnboundedSender<CoordinatorInput>,
    connections: BTreeMap<ConnId, ConnHandle>,
    closing_connections: BTreeMap<ConnId, ConnHandle>,
    next_conn: u64,
    synced_names: BTreeMap<ConnId, String>,
    active_session: Option<OpId>,
    workers: BTreeSet<OpId>,
    active_verification_code: Option<String>,
    origin: tokio::time::Instant,
    shutting_down: Arc<AtomicBool>,
}

impl State {
    fn now(&self) -> MonoMs {
        MonoMs(self.origin.elapsed().as_millis() as u64)
    }

    fn wall(&self) -> UnixSecs {
        UnixSecs(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
        )
    }

    fn step(&mut self, event: DesktopEvent) {
        log_desktop_event(&event);
        let effects = self.core.handle(self.now(), self.wall(), event);
        self.dispatch(effects);
        self.sync_ui();
    }

    fn sync_ui(&mut self) {
        let snapshot = self.core.snapshot();
        let current: BTreeMap<ConnId, String> = snapshot
            .peers
            .iter()
            .map(|(conn, phone)| (*conn, phone.name.to_string()))
            .collect();
        let gone: Vec<ConnId> = self
            .synced_names
            .keys()
            .filter(|conn| !current.contains_key(conn))
            .copied()
            .collect();
        for conn in gone {
            self.ui.clear_connected_conn(conn.0);
        }
        for (conn, phone) in &snapshot.peers {
            if self.synced_names.get(conn) != Some(&phone.name.to_string()) {
                self.ui.set_connected_conn(conn.0, phone.name.to_string());
            }
            if phone.rtt_ms > 0 {
                self.ui.set_rtt_ms(Some(phone.rtt_ms));
            }
        }
        self.synced_names = current;
        self.ui
            .set_paired_empty(snapshot.trusted_fingerprints.is_empty());
        self.ui.set_muted(snapshot.muted);
    }

    fn dispatch(&mut self, effects: Vec<DesktopEffect>) {
        let lease_owner = self.core.snapshot().lease_owner;
        for effect in effects {
            match effect {
                DesktopEffect::Send { conn, record } => {
                    let terminal = is_terminal_record(&record);
                    let stalled = match self.connections.get_mut(&conn) {
                        Some(handle) => match handle.out_tx.as_ref() {
                            Some(out_tx) if !terminal && out_tx.capacity() <= 1 => true,
                            Some(out_tx) => out_tx.try_send(record).is_err(),
                            None => false,
                        },
                        None => false,
                    };
                    if stalled {
                        warning!("outbound queue full for conn {}; closing it", conn.0);
                        if let Some(mut handle) = self.connections.remove(&conn) {
                            if let Some(preempt) = handle.preempt_tx.take() {
                                let _ = preempt.send(CloseCode::Failed);
                            }
                            handle
                                .quinn
                                .close(CloseCode::Failed.wire_value().into(), b"stalled");
                            handle.task.abort();
                        }
                    }
                }
                DesktopEffect::CloseConnection { conn, code } => {
                    if let Some(handle) = self.connections.remove(&conn) {
                        if code == CloseCode::Ended {
                            let mut handle = handle;
                            handle.out_tx.take();
                            handle.preempt_tx.take();
                            self.closing_connections.insert(conn, handle);
                        } else {
                            let mut handle = handle;
                            if let Some(tx) = handle.preempt_tx.take() {
                                let _ = tx.send(code);
                            }
                            handle.quinn.close(code.wire_value().into(), b"closed");
                            handle.task.abort();
                        }
                    }
                }
                DesktopEffect::RequestHumanApproval {
                    op,
                    conn,
                    code,
                    name,
                    replaces,
                } => {
                    self.active_verification_code = Some(code.clone());
                    let replaces = replaces.and_then(|fingerprint| {
                        self.core
                            .trust()
                            .phones()
                            .iter()
                            .find(|peer| peer.fingerprint() == fingerprint)
                            .map(|peer| (peer.name().to_string(), peer.last_seen().0))
                    });
                    let remote_addr = self
                        .connections
                        .get(&conn)
                        .map(|handle| handle.remote_addr)
                        .unwrap_or_else(|| {
                            std::net::SocketAddr::new(
                                std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                                0,
                            )
                        });
                    self.runtime.request_human_approval_from(
                        &self.input_tx,
                        op,
                        code,
                        name,
                        replaces,
                        remote_addr,
                    );
                }
                DesktopEffect::CancelHumanApproval { op } => {
                    self.active_verification_code = None;
                    self.runtime.cancel_human_approval(op);
                }
                DesktopEffect::PersistTrust { op, trust } => {
                    self.persistence.save_trust(op, trust);
                }
                DesktopEffect::PersistSettings { op, settings } => {
                    self.persistence.save_settings(op, settings);
                }
                DesktopEffect::OpenRoute { op, route } => {
                    crate::log::debug!("open route op={op:?} route={route:?}");
                    self.runtime.open_route(&self.input_tx, op, route);
                }
                DesktopEffect::SpawnVoiceWorker { op, voice, epoch } => {
                    self.workers.insert(op);
                    self.runtime
                        .spawn_voice_worker(&self.input_tx, op, voice, epoch);
                }
                DesktopEffect::PrepareVoiceWorker { op, voice } => {
                    crate::log::debug!("prepare voice worker op={op:?} voice={voice:?}");
                    self.workers.insert(op);
                    self.runtime.prepare_voice_worker(&self.input_tx, op, voice);
                }
                DesktopEffect::ConfigureVoiceWorker { op, voice } => {
                    crate::log::debug!("configure voice worker op={op:?} voice={voice:?}");
                    self.runtime.configure_voice_worker(op, voice);
                }
                DesktopEffect::GenerateServerNonce { op } => match self.runtime.generate_nonce() {
                    Ok(nonce) => {
                        let _ = self.input_tx.send(CoordinatorInput::Desktop(
                            DesktopEvent::ServerNonceGenerated { op, nonce },
                        ));
                    }
                    Err(error) => {
                        warning!(
                            "pairing nonce generation failed ({error}); pairing will time out"
                        );
                    }
                },
                DesktopEffect::ForceResetAudioHardware { session_op } => {
                    if self.active_session == Some(session_op) {
                        self.active_session = None;
                    }
                    self.runtime
                        .force_reset_audio_hardware(&self.input_tx, session_op);
                }
                DesktopEffect::RetireVoiceWorker { op } => {
                    crate::log::debug!("retire voice worker op={op:?}");
                    self.workers.remove(&op);
                    self.runtime.retire_voice_worker(op);
                }
                DesktopEffect::SwapVoiceWorker { op } => {
                    crate::log::debug!("swap voice worker op={op:?}");
                    self.workers.insert(op);
                    self.runtime.swap_voice_worker(op);
                }
                DesktopEffect::AcquireAudioHardware { session_op } => {
                    self.active_session = Some(session_op);
                    if let Some(owner) = lease_owner
                        && let Some(handle) = self.connections.get(&owner)
                    {
                        self.runtime.attach_session_hardware(
                            &self.input_tx,
                            owner,
                            session_op,
                            handle.quinn.clone(),
                        );
                    }
                }
                DesktopEffect::ReleaseAudioHardware { session_op } => {
                    if self.active_session == Some(session_op) {
                        self.active_session = None;
                    }
                    self.runtime
                        .release_session_hardware(&self.input_tx, session_op, false);
                }
                DesktopEffect::StartMicStream {
                    op,
                    worker_op,
                    epoch,
                } => {
                    self.runtime
                        .start_mic_stream(&self.input_tx, op, worker_op, epoch);
                }
                DesktopEffect::StopMicStream => {
                    self.runtime.stop_mic_stream();
                }
                DesktopEffect::StartPlaybackStream { op, epoch } => {
                    self.runtime
                        .start_playback_stream(&self.input_tx, op, epoch);
                }
                DesktopEffect::StopPlaybackStream => {
                    self.runtime.stop_playback_stream();
                }
                DesktopEffect::ResumeNetworkAndAudio => {
                    self.runtime.on_power_resume();
                }
            }
        }
    }

    fn activate_qr(&mut self) -> PairSnapshot {
        self.active_verification_code = None;
        let mut bytes = [0u8; 16];
        if let Err(error) = getrandom::fill(&mut bytes) {
            warning!("QR token generation failed: {error}");
            return PairSnapshot {
                uri: self.ui.pairing_uri(),
                endpoint: self.ui.pairing_endpoint(),
                verification_code: None,
                connected_phone: self.ui.connected_phone(),
            };
        }
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let Some(pair_token) = PairToken::new(token) else {
            warning!("generated QR token was rejected");
            return PairSnapshot {
                uri: self.ui.pairing_uri(),
                endpoint: self.ui.pairing_endpoint(),
                verification_code: None,
                connected_phone: self.ui.connected_phone(),
            };
        };
        let expires_at = MonoMs(self.now().0.saturating_add(QR_TTL_MS));
        self.step(DesktopEvent::ActivateQr {
            token: pair_token,
            expires_at,
        });
        let endpoint = self.ui.pairing_endpoint();
        let uri = endpoint
            .as_deref()
            .and_then(|e| e.parse::<std::net::SocketAddr>().ok())
            .and_then(|addr| match addr {
                std::net::SocketAddr::V4(v4) => omamic_state::pairing_uri::PairingUri::new(
                    *v4.ip(),
                    v4.port(),
                    self.desktop_fingerprint,
                    self.desktop_name.clone(),
                    Some(omamic_state::pairing_uri::PairingToken::from_bytes(bytes)),
                ),
                std::net::SocketAddr::V6(_) => None,
            })
            .map(|uri| uri.format());
        self.ui.set_pairing_info(uri.clone(), endpoint.clone());
        self.ui.notify_ui();
        self.runtime.refresh_discovery(self.ui.pairing_uri());
        PairSnapshot {
            uri,
            endpoint,
            verification_code: self.active_verification_code.clone(),
            connected_phone: self.ui.connected_phone(),
        }
    }

    fn deactivate_qr(&mut self) {
        self.active_verification_code = None;
        self.step(DesktopEvent::DeactivateQr);
        let endpoint = self.ui.pairing_endpoint();
        self.ui.set_pairing_info(None, endpoint);
        self.runtime.refresh_discovery(self.ui.pairing_uri());
    }

    fn handle_ui(&mut self, command: UiCommand) {
        match command {
            UiCommand::ActivateQr => {
                let _ = self.activate_qr();
            }
            UiCommand::DeactivateQr => {
                self.deactivate_qr();
            }
            UiCommand::ToggleMute => {
                self.step(DesktopEvent::ToggleMute);
            }
            UiCommand::Power(PowerEvent::Suspend) => {
                self.step(DesktopEvent::PowerSuspended);
            }
            UiCommand::Power(PowerEvent::Resume) => {
                self.step(DesktopEvent::PowerResumed);
                self.runtime.refresh_discovery(self.ui.pairing_uri());
            }
        }
    }

    fn handle_input(&mut self, input: CoordinatorInput) {
        if self.shutting_down.load(Ordering::Acquire)
            && matches!(
                &input,
                CoordinatorInput::MicAvailabilityChanged(_)
                    | CoordinatorInput::NewConnection { .. }
                    | CoordinatorInput::OutputsChanged { .. }
            )
        {
            return;
        }
        match input {
            CoordinatorInput::Desktop(event) => {
                if let DesktopEvent::MicWorkerFailed { op } = &event {
                    self.workers.remove(op);
                }
                if let DesktopEvent::Disconnected { conn } = event
                    && let Some(handle) = self.connections.remove(&conn)
                {
                    handle.task.abort();
                }
                if let DesktopEvent::Disconnected { conn } = event
                    && let Some(handle) = self.closing_connections.remove(&conn)
                {
                    handle.task.abort();
                }
                self.step(event);
            }
            CoordinatorInput::NewConnection { conn, source } => {
                if self.connections.len() >= MAX_CONNECTIONS {
                    conn.close(CloseCode::Ended.wire_value().into(), b"max connections");
                    return;
                }
                let conn_id = ConnId(self.next_conn);
                let remote_addr = conn.remote_address();
                self.next_conn = self.next_conn.saturating_add(1).max(1);
                if let Ok(rtt) = u32::try_from(conn.rtt().as_millis()) {
                    self.ui.set_rtt_ms(Some(rtt));
                }
                let (out_tx, out_rx) = mpsc::channel::<ServerRecord>(33);
                let (preempt_tx, preempt_rx) = oneshot::channel::<CloseCode>();
                let task = tokio::spawn(run_connection(
                    conn_id,
                    conn.clone(),
                    source,
                    out_rx,
                    preempt_rx,
                    self.input_tx.clone(),
                ));
                self.connections.insert(
                    conn_id,
                    ConnHandle {
                        quinn: conn,
                        remote_addr,
                        out_tx: Some(out_tx),
                        preempt_tx: Some(preempt_tx),
                        task,
                    },
                );
            }
            CoordinatorInput::ForgetPeer { query, reply } => {
                let lowered = query.to_lowercase();
                let matches: Vec<(CertDer, String)> = self
                    .core
                    .trust()
                    .phones()
                    .iter()
                    .filter(|peer| {
                        peer.name().as_str().eq_ignore_ascii_case(&query)
                            || peer.fingerprint().to_string().starts_with(&lowered)
                    })
                    .map(|peer| (peer.certificate().clone(), peer.name().to_string()))
                    .collect();
                let _ = reply.send(match matches.as_slice() {
                    [] => Err(format!("no paired phone matches \u{201c}{query}\u{201d}")),
                    [(cert, name)] => {
                        let cert = cert.clone();
                        let name = name.clone();
                        self.step(DesktopEvent::ForgetPhone { cert });
                        Ok(name)
                    }
                    _ => Err(
                        "several phones have that name; use the ID from 'omamic devices'".into(),
                    ),
                });
            }
            CoordinatorInput::ForgetAll { reply } => {
                let names: Vec<String> = self
                    .core
                    .trust()
                    .phones()
                    .iter()
                    .map(|peer| peer.name().to_string())
                    .collect();
                self.step(DesktopEvent::ForgetAllPhones);
                let _ = reply.send(Ok(names));
            }
            CoordinatorInput::PairStart(reply) => {
                let snapshot = self.activate_qr();
                let _ = reply.send(snapshot);
            }
            CoordinatorInput::PairStop => {
                self.deactivate_qr();
            }
            CoordinatorInput::OutputsChanged {
                endpoints,
                resolved,
            } => {
                self.step(DesktopEvent::OutputsChanged {
                    endpoints,
                    resolved,
                });
            }
            CoordinatorInput::MicAvailabilityChanged(available) => {
                self.step(DesktopEvent::MicAvailabilityChanged(available));
            }
            CoordinatorInput::VoiceRuntimeChanged {
                session_op,
                worker_op,
                runtime,
            } => {
                self.step(DesktopEvent::VoiceRuntimeChanged {
                    session_op,
                    worker_op,
                    runtime,
                });
            }
            CoordinatorInput::PumpFault { session_op, fault } => match fault {
                crate::media_pump::PumpFault::CaptureFault => {
                    warning!("media pump capture fault; stopping playback");
                    self.step(DesktopEvent::StreamFaulted {
                        stream: Stream::Playback,
                    });
                }
                crate::media_pump::PumpFault::WakeListener => {
                    warning!("media pump wake listener failed; resetting session {session_op:?}");
                    self.step(DesktopEvent::AudioPumpFailed { session_op });
                }
            },
            CoordinatorInput::ListTrusted(reply) => {
                let _ = reply.send(self.core.trust().phones().to_vec());
            }
        }
    }

    async fn teardown(&mut self) {
        self.runtime.escalate_in_flight_release_for_shutdown();
        for (_, handle) in std::mem::take(&mut self.connections) {
            handle
                .quinn
                .close(CloseCode::Ended.wire_value().into(), b"shutdown");
            handle.task.abort();
        }
        for (_, handle) in std::mem::take(&mut self.closing_connections) {
            handle
                .quinn
                .close(CloseCode::Ended.wire_value().into(), b"shutdown");
            handle.task.abort();
        }
        if let Some(session_op) = self.active_session.take() {
            self.runtime
                .release_session_hardware(&self.input_tx, session_op, true);
        }
        if tokio::time::timeout(
            Duration::from_secs(6),
            self.runtime.await_in_flight_release(),
        )
        .await
        .is_err()
        {
            warning!("timed out waiting for in-flight audio hardware release during shutdown");
        }
        let workers: Vec<OpId> = self.workers.iter().copied().collect();
        for op in workers {
            self.runtime.retire_voice_worker(op);
        }
        if let Err(error) = self.persistence.flush().await {
            warning!("persistence flush failed during shutdown: {error}");
        }
    }
}

async fn run(
    mut state: State,
    mut input_rx: mpsc::UnboundedReceiver<CoordinatorInput>,
    mut ui_rx: mpsc::UnboundedReceiver<UiCommand>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    loop {
        let deadline = state
            .core
            .next_deadline()
            .map(|d| tokio::time::sleep_until(state.origin + Duration::from_millis(d.0)));
        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                match changed {
                    Ok(()) if *shutdown_rx.borrow() => break,
                    Ok(()) => {}
                    Err(_) => break,
                }
            }
            command = ui_rx.recv() => {
                match command {
                    Some(command) => state.handle_ui(command),
                    None => {
                        break;
                    }
                }
            }
            () = async move { match deadline { Some(sleep) => sleep.await, None => std::future::pending().await } } => {
                state.step(DesktopEvent::DeadlineReached);
            }
            input = input_rx.recv() => {
                match input {
                    Some(input) => state.handle_input(input),
                    None => break,
                }
            }
        }
    }
    drop(ui_rx);
    state.teardown().await;
}

struct DisconnectGuard {
    tx: mpsc::UnboundedSender<CoordinatorInput>,
    conn: ConnId,
}

impl Drop for DisconnectGuard {
    fn drop(&mut self) {
        let _ = self
            .tx
            .send(CoordinatorInput::Desktop(DesktopEvent::Disconnected {
                conn: self.conn,
            }));
    }
}

fn frame_payload(payload: &[u8]) -> Vec<u8> {
    let mut framed = Vec::with_capacity(payload.len() + 4);
    framed.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    framed.extend_from_slice(payload);
    framed
}

async fn run_connection(
    conn_id: ConnId,
    conn: quinn::Connection,
    source: PeerSourceId,
    mut out_rx: mpsc::Receiver<ServerRecord>,
    preempt_rx: oneshot::Receiver<CloseCode>,
    tx: mpsc::UnboundedSender<CoordinatorInput>,
) {
    let mut preempt_open = true;
    let mut preempt_rx = std::pin::pin!(preempt_rx);
    let _guard = DisconnectGuard {
        tx: tx.clone(),
        conn: conn_id,
    };
    let Ok(cert_bytes) = transport::peer_certificate(&conn) else {
        conn.close(CloseCode::Failed.wire_value().into(), b"identity");
        return;
    };
    let Some(cert) = CertDer::new(cert_bytes) else {
        conn.close(CloseCode::Failed.wire_value().into(), b"certificate");
        return;
    };
    let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::ConnectionOpened {
        conn: conn_id,
        cert,
        source,
    }));
    let _ = tx.send(CoordinatorInput::Desktop(
        DesktopEvent::ConnectionAuthenticated { conn: conn_id },
    ));
    let handshake_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let Ok(Ok(streams)) = tokio::time::timeout_at(handshake_deadline, conn.accept_bi()).await
    else {
        conn.close(CloseCode::Failed.wire_value().into(), b"handshake");
        return;
    };
    let mut control = Control::new(streams);
    let first_payload =
        match tokio::time::timeout_at(handshake_deadline, control.read_frame()).await {
            Ok(Ok(payload)) => payload,
            Ok(Err(_)) => return,
            Err(_) => {
                conn.close(CloseCode::Failed.wire_value().into(), b"handshake");
                return;
            }
        };
    match wire::decode_client(&frame_payload(&first_payload)) {
        Ok(record) => {
            if tx
                .send(CoordinatorInput::Desktop(DesktopEvent::WireIn {
                    conn: conn_id,
                    record,
                }))
                .is_err()
            {
                return;
            }
        }
        Err(_) => {
            conn.close(CloseCode::Failed.wire_value().into(), b"decode");
            return;
        }
    }
    loop {
        tokio::select! {
            biased;
            res = &mut preempt_rx, if preempt_open => {
                match res {
                    Ok(code) => {
                        conn.close(code.wire_value().into(), b"closed");
                        break;
                    }
                    Err(_) => preempt_open = false,
                }
            }
            record = out_rx.recv() => {
                let Some(record) = record else {
                    let _ = control.send.finish();
                    let _ = tokio::time::timeout(
                        Duration::from_millis(250),
                        control.send.stopped(),
                    )
                    .await;
                    conn.close(CloseCode::Ended.wire_value().into(), b"closed");
                    break;
                };
                let framed = match wire::encode_server(&record) {
                    Ok(framed) => framed,
                    Err(_) => continue,
                };
                let write_outcome = tokio::select! {
                    biased;
                    res = &mut preempt_rx, if preempt_open => {
                        match res {
                            Ok(code) => {
                                conn.close(code.wire_value().into(), b"closed");
                                break;
                            }
                            Err(_) => {
                                preempt_open = false;
                                tokio::time::timeout(
                                    WRITE_TIMEOUT,
                                    control.write_frame(&framed[4..]),
                                )
                                .await
                            }
                        }
                    }
                    w = tokio::time::timeout(
                        WRITE_TIMEOUT,
                        control.write_frame(&framed[4..]),
                    ) => w,
                };
                if !matches!(write_outcome, Ok(Ok(()))) {
                    conn.close(CloseCode::Failed.wire_value().into(), b"write");
                    break;
                }
            }
            frame = control.read_frame() => {
                match frame {
                    Ok(payload) => {
                        match wire::decode_client(&frame_payload(&payload)) {
                            Ok(record) => {
                                if tx.send(CoordinatorInput::Desktop(DesktopEvent::WireIn { conn: conn_id, record })).is_err() {
                                    break;
                                }
                            }
                            Err(_) => {
                                conn.close(CloseCode::Failed.wire_value().into(), b"decode");
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            _reason = conn.closed() => break,
        }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::{CoordinatorInput, CoordinatorRuntime};
    use omamic_state::desktop::DesktopEvent;
    use omamic_state::types::{ConnId, DisplayName, Epoch, OpId, Route, VoiceSettings};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex, MutexGuard};
    use tokio::sync::mpsc;

    pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) struct Gate {
        open: tokio::sync::watch::Sender<bool>,
    }

    impl Gate {
        fn new(open: bool) -> Self {
            let (tx, _) = tokio::sync::watch::channel(open);
            Self { open: tx }
        }
        pub(crate) fn open(&self) {
            let _ = self.open.send(true);
        }
        async fn wait(&self) {
            let mut rx = self.open.subscribe();
            if *rx.borrow() {
                return;
            }
            while rx.changed().await.is_ok() {
                if *rx.borrow() {
                    return;
                }
            }
        }
    }

    #[derive(Default, Debug)]
    pub(crate) struct Records {
        pub(crate) spawned: Vec<OpId>,
        pub(crate) acquired: Vec<OpId>,
        pub(crate) released: Vec<OpId>,
        pub(crate) force_resets: Vec<OpId>,
        pub(crate) retired: Vec<OpId>,
        pub(crate) mic_starts: Vec<Epoch>,
        pub(crate) mic_stops: usize,
        pub(crate) playback_starts: Vec<Epoch>,
        pub(crate) playback_stops: usize,
        pub(crate) refreshes: usize,
        pub(crate) resumes: usize,
        pub(crate) escalated: usize,
        pub(crate) events: Vec<String>,
    }

    pub(crate) struct FakeRuntime {
        pub(crate) records: Arc<Mutex<Records>>,
        connections: Arc<Mutex<Vec<(String, quinn::Connection)>>>,
        pub(crate) mic_gate: Arc<Gate>,
        pub(crate) release_gate: Arc<Gate>,
        pub(crate) release_entered: Arc<tokio::sync::Notify>,
        pub(crate) release_sent: Arc<tokio::sync::Notify>,
    }

    impl FakeRuntime {
        pub(crate) fn new(mic_open: bool, release_open: bool) -> Arc<Self> {
            Arc::new(Self {
                records: Arc::new(Mutex::new(Records::default())),
                connections: Arc::new(Mutex::new(Vec::new())),
                mic_gate: Arc::new(Gate::new(mic_open)),
                release_gate: Arc::new(Gate::new(release_open)),
                release_entered: Arc::new(tokio::sync::Notify::new()),
                release_sent: Arc::new(tokio::sync::Notify::new()),
            })
        }
        pub(crate) fn snapshot(&self) -> Records {
            let records = lock(&self.records);
            Records {
                spawned: records.spawned.clone(),
                acquired: records.acquired.clone(),
                released: records.released.clone(),
                force_resets: records.force_resets.clone(),
                retired: records.retired.clone(),
                mic_starts: records.mic_starts.clone(),
                mic_stops: records.mic_stops,
                playback_starts: records.playback_starts.clone(),
                playback_stops: records.playback_stops,
                refreshes: records.refreshes,
                resumes: records.resumes,
                escalated: records.escalated,
                events: records.events.clone(),
            }
        }
        pub(crate) fn watch_connection(&self, name: &str, conn: quinn::Connection) {
            lock(&self.connections).push((name.to_string(), conn));
        }
    }

    impl CoordinatorRuntime for FakeRuntime {
        fn spawn_voice_worker(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            op: OpId,
            _voice: VoiceSettings,
            _epoch: Epoch,
        ) {
            lock(&self.records).spawned.push(op);
            let tx = tx.clone();
            let gate = self.mic_gate.clone();
            tokio::spawn(async move {
                gate.wait().await;
                let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicWorkerReady {
                    op,
                }));
            });
        }

        fn prepare_voice_worker(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            op: OpId,
            _voice: VoiceSettings,
        ) {
            lock(&self.records).spawned.push(op);
            let tx = tx.clone();
            let gate = self.mic_gate.clone();
            tokio::spawn(async move {
                gate.wait().await;
                let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicWorkerReady {
                    op,
                }));
            });
        }

        fn configure_voice_worker(&self, _op: OpId, _voice: VoiceSettings) {}

        fn retire_voice_worker(&self, op: OpId) {
            lock(&self.records).retired.push(op);
        }

        fn swap_voice_worker(&self, _op: OpId) {}

        fn start_mic_stream(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            op: OpId,
            _worker_op: OpId,
            epoch: Epoch,
        ) {
            lock(&self.records).mic_starts.push(epoch);
            let tx = tx.clone();
            let gate = self.mic_gate.clone();
            tokio::spawn(async move {
                gate.wait().await;
                let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicStreamStarted {
                    op,
                    result: Ok(()),
                }));
            });
        }

        fn stop_mic_stream(&self) {
            lock(&self.records).mic_stops += 1;
        }

        fn start_playback_stream(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            op: OpId,
            epoch: Epoch,
        ) {
            lock(&self.records).playback_starts.push(epoch);
            let tx = tx.clone();
            tokio::spawn(async move {
                let _ = tx.send(CoordinatorInput::Desktop(
                    DesktopEvent::PlaybackStreamStarted { op, result: Ok(()) },
                ));
            });
        }

        fn stop_playback_stream(&self) {
            lock(&self.records).playback_stops += 1;
        }

        fn open_route(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            op: OpId,
            _route: Route,
        ) {
            let tx = tx.clone();
            tokio::spawn(async move {
                let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::RouteOpened {
                    op,
                    result: Ok(()),
                }));
            });
        }

        fn attach_session_hardware(
            &self,
            _tx: &mpsc::UnboundedSender<CoordinatorInput>,
            _conn: ConnId,
            session_op: OpId,
            _quinn_conn: quinn::Connection,
        ) {
            lock(&self.records).acquired.push(session_op);
        }

        fn release_session_hardware(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            session_op: OpId,
            force: bool,
        ) {
            let closed: Vec<String> = lock(&self.connections)
                .iter()
                .filter(|(_, conn)| conn.close_reason().is_some())
                .map(|(name, _)| format!("ConnClosed({name})"))
                .collect();
            {
                let mut records = lock(&self.records);
                records.released.push(session_op);
                records.events.extend(closed);
                records.events.push("ReleaseHardware".into());
            }
            if force {
                let _ = tx.send(CoordinatorInput::Desktop(
                    DesktopEvent::AudioHardwareReleased { session_op },
                ));
                self.release_sent.notify_one();
                return;
            }
            let tx = tx.clone();
            let gate = self.release_gate.clone();
            let sent = self.release_sent.clone();
            tokio::spawn(async move {
                gate.wait().await;
                let _ = tx.send(CoordinatorInput::Desktop(
                    DesktopEvent::AudioHardwareReleased { session_op },
                ));
                sent.notify_one();
            });
        }

        fn request_human_approval(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            op: OpId,
            _code: String,
            _name: DisplayName,
            _replaces: Option<(String, u64)>,
        ) {
            let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::HumanApproved {
                op,
            }));
        }

        fn cancel_human_approval(&self, _op: OpId) {}

        fn force_reset_audio_hardware(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            session_op: OpId,
        ) {
            lock(&self.records).force_resets.push(session_op);
            let tx = tx.clone();
            let gate = self.release_gate.clone();
            let sent = self.release_sent.clone();
            tokio::spawn(async move {
                gate.wait().await;
                let _ = tx.send(CoordinatorInput::Desktop(
                    DesktopEvent::AudioHardwareReleased { session_op },
                ));
                sent.notify_one();
            });
        }

        fn refresh_discovery(&self, _pairing_uri: Option<String>) {
            lock(&self.records).refreshes += 1;
        }

        fn on_power_resume(&self) {
            lock(&self.records).resumes += 1;
        }

        fn await_in_flight_release(&self) -> Pin<Box<dyn Future<Output = ()> + Send>> {
            let gate = self.release_gate.clone();
            let entered = self.release_entered.clone();
            Box::pin(async move {
                entered.notify_one();
                gate.wait().await;
            })
        }

        fn escalate_in_flight_release_for_shutdown(&self) {
            let mut records = lock(&self.records);
            records.escalated += 1;
            records.events.push("EscalateShutdown".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordinator::test_support::FakeRuntime;
    use crate::persistence::{DesktopStore, PersistenceHandle};
    use omamic_core::transport::{client_endpoint_v3, client_v3, server_endpoint_v3, server_v3};
    use omamic_state::types::{
        Code, DeviceId, EndpointList, Epoch, PairToken, PersistedSettings, PlatformText, ReqId,
        Revision, Stream, Suppression, SuppressionList, VoiceRuntime,
    };
    use omamic_state::wire::{
        ClientMessage, ClientRecord, OwnershipState, PairFinalOutcome, RunningStreams, ServerPush,
        ServerReply,
    };
    use std::net::SocketAddr;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn identity() -> (Vec<u8>, Vec<u8>) {
        let generated =
            rcgen::generate_simple_self_signed(vec!["omamic.local".to_string()]).expect("identity");
        (
            generated.cert.der().to_vec(),
            generated.signing_key.serialize_der(),
        )
    }

    fn trusted(cert: &[u8], name: &str) -> SavedPeer {
        SavedPeer::new(
            CertDer::new(cert.to_vec()).expect("peer cert"),
            DisplayName::new(name).expect("peer name"),
            UnixSecs(0),
        )
    }

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn scratch(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "omamic-coord-{name}-{}-{stamp}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    struct Harness {
        handle: CoordinatorHandle,
        task: Option<JoinHandle<()>>,
        accept_task: Option<JoinHandle<()>>,
        ui: Arc<UiState>,
        shutting_down: Arc<AtomicBool>,
        server_addr: SocketAddr,
        desktop_cert: Vec<u8>,
        dir: PathBuf,
    }

    impl Harness {
        async fn finish(mut self) {
            self.handle.shutdown();
            if let Some(task) = self.task.take() {
                let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
            }
            if let Some(accept) = self.accept_task.take() {
                accept.abort();
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    async fn spawn_harness(
        trusted_peers: Vec<SavedPeer>,
        persisted: PersistedSettings,
        settings_path: PathBuf,
        runtime: Arc<FakeRuntime>,
    ) -> Harness {
        let dir = settings_path
            .parent()
            .expect("settings parent")
            .to_path_buf();
        let (desktop_cert, desktop_key) = identity();
        let server_config = server_v3(desktop_cert.clone(), desktop_key).expect("server config");
        let server_ep = server_endpoint_v3(server_config, "127.0.0.1:0".parse().expect("addr"))
            .expect("server endpoint");
        let server_addr = server_ep.local_addr().expect("server addr");
        let ui = UiState::new(true);
        ui.set_pairing_info(None, Some(server_addr.to_string()));
        let trust = TrustStore::from_persisted(trusted_peers).expect("trust store");
        let config = DesktopConfig {
            desktop_cert: CertDer::new(desktop_cert.clone()).expect("desktop cert"),
            trusted_mode: false,
            mic_available: true,
            voice_runtime: VoiceRuntime::Off,
            platform: PlatformText::new("Linux").expect("platform"),
            name: EndpointText::new("Test PC").expect("name"),
            endpoints: EndpointList::new(Vec::new()).expect("endpoints"),
            suppression_algorithms: SuppressionList::new(vec![
                Suppression::None,
                Suppression::Rnnoise,
            ])
            .expect("suppression list"),
            persisted,
        };
        let dyn_runtime: Arc<dyn CoordinatorRuntime> = runtime;
        let shutting_down = Arc::new(AtomicBool::new(false));
        let (handle, task) = spawn_with_shutdown(
            config,
            trust,
            ui.clone(),
            |tx| PersistenceHandle::spawn(DesktopStore::open(dir.clone()), tx),
            dyn_runtime,
            shutting_down.clone(),
        );
        let accept_handle = handle.clone();
        let accept_task = tokio::spawn(async move {
            while let Some(incoming) = server_ep.accept().await {
                let accept_handle = accept_handle.clone();
                tokio::spawn(async move {
                    if let Ok(conn) = incoming.await {
                        accept_handle.accept_connection(conn, PeerSourceId(1));
                    }
                });
            }
        });
        Harness {
            handle,
            task: Some(task),
            accept_task: Some(accept_task),
            ui,
            shutting_down,
            server_addr,
            desktop_cert,
            dir,
        }
    }

    struct TestPhone {
        conn: quinn::Connection,
        control: Control,
        next_id: u32,
        _endpoint: quinn::Endpoint,
    }

    impl TestPhone {
        async fn connect(harness: &Harness, cert: Vec<u8>, key: Vec<u8>) -> Self {
            let mut endpoint =
                client_endpoint_v3("127.0.0.1:0".parse().expect("addr")).expect("client endpoint");
            endpoint.set_default_client_config(
                client_v3(harness.desktop_cert.clone(), cert, key).expect("client config"),
            );
            let connecting = endpoint
                .connect(harness.server_addr, "omamic.local")
                .expect("connecting");
            let conn = tokio::time::timeout(Duration::from_secs(5), connecting)
                .await
                .expect("connect in time")
                .expect("connect");
            let streams = tokio::time::timeout(Duration::from_secs(5), conn.open_bi())
                .await
                .expect("open bi in time")
                .expect("open_bi");
            Self {
                conn,
                control: Control::new(streams),
                next_id: 1,
                _endpoint: endpoint,
            }
        }

        async fn send_msg(&mut self, message: ClientMessage) -> u32 {
            let id = self.next_id;
            self.next_id += 1;
            let record = ClientRecord::new(ReqId::new(id).expect("req id"), message);
            let framed = wire::encode_client(&record).expect("encode client");
            self.control
                .write_frame(&framed[4..])
                .await
                .expect("write frame");
            id
        }

        async fn recv(&mut self, within: Duration) -> Option<ServerRecord> {
            let payload = tokio::time::timeout(within, self.control.read_frame())
                .await
                .ok()?
                .ok()?;
            wire::decode_server(&super::frame_payload(&payload)).ok()
        }

        async fn await_reply(&mut self, id: u32) -> ServerRecord {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                assert!(!remaining.is_zero(), "reply {id} in time");
                let record = self.recv(remaining).await.expect("server record");
                match record {
                    ServerRecord::Reply { id: rid, .. } if rid.get().get() == id => return record,
                    _ => continue,
                }
            }
        }

        async fn try_reply(&mut self, id: u32, within: Duration) -> Option<ServerRecord> {
            let deadline = tokio::time::Instant::now() + within;
            loop {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    return None;
                }
                match self.recv(remaining).await {
                    Some(record @ ServerRecord::Reply { id: rid, .. }) if rid.get().get() == id => {
                        return Some(record);
                    }
                    Some(_) => continue,
                    None => return None,
                }
            }
        }

        async fn call(&mut self, message: ClientMessage) -> ServerRecord {
            let id = self.send_msg(message).await;
            self.await_reply(id).await
        }

        fn close(&self, code: u32) {
            self.conn.close(code.into(), b"bye");
        }

        fn close_code(&self) -> Option<u32> {
            match self.conn.close_reason() {
                Some(quinn::ConnectionError::ApplicationClosed(closed)) => {
                    u32::try_from(closed.error_code.into_inner()).ok()
                }
                _ => None,
            }
        }

        async fn wait_closed(&self, expected: u32) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                if self.close_code() == Some(expected) {
                    return;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "closed with {expected}, actual {:?}",
                    self.close_code()
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }

    fn ownership_of(record: &ServerRecord) -> omamic_state::wire::Ownership {
        match record {
            ServerRecord::Reply {
                message: ServerReply::Ownership(ownership),
                ..
            } => ownership.clone(),
            other => panic!("expected Ownership reply, got {other:?}"),
        }
    }

    fn status_of(record: &ServerRecord) -> (Revision, RunningStreams) {
        match record {
            ServerRecord::Reply {
                message: ServerReply::Status { revision, running },
                ..
            } => (*revision, *running),
            other => panic!("expected Status reply, got {other:?}"),
        }
    }

    async fn wait_until(description: &str, condition: impl Fn() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if condition() {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out: {description}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn acquire_and_start_a(phone_a: &mut TestPhone) {
        let record = phone_a
            .call(ClientMessage::Acquire {
                expected_generation: None,
            })
            .await;
        assert!(ownership_of(&record).owned_by_self(), "A owns: {record:?}");
        let record = phone_a
            .call(ClientMessage::Start {
                stream: Stream::Mic,
                epoch: Epoch::new(1).expect("epoch"),
            })
            .await;
        let (_revision, running) = status_of(&record);
        assert_eq!(running.mic, Epoch::new(1), "A mic running");
    }

    #[tokio::test]
    async fn s1_second_phone_control_plane_never_blocks_while_first_streams() {
        let (cert_a, key_a) = identity();
        let (cert_b, key_b) = identity();
        let runtime = FakeRuntime::new(true, true);
        let dir = scratch("s1");
        let harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A"), trusted(&cert_b, "Phone B")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime.clone(),
        )
        .await;
        let mut phone_a = TestPhone::connect(&harness, cert_a, key_a).await;
        acquire_and_start_a(&mut phone_a).await;

        let mut phone_b = TestPhone::connect(&harness, cert_b, key_b).await;
        let record = phone_b.call(ClientMessage::GetState {}).await;
        let _ = status_of(&record);
        let record = phone_b.call(ClientMessage::Capabilities {}).await;
        match &record {
            ServerRecord::Reply {
                message:
                    ServerReply::Capabilities {
                        desktop: Some(routes),
                    },
                ..
            } => assert_eq!(routes.mic_available, Some(true)),
            other => panic!("expected Capabilities with routes, got {other:?}"),
        }
        let record = phone_b.call(ClientMessage::GetOwnership {}).await;
        let ownership = ownership_of(&record);
        assert_eq!(
            ownership.state,
            OwnershipState::OwnedByOther {
                owner: DisplayName::new("Phone A").expect("name")
            }
        );
        let record = phone_b
            .call(ClientMessage::Acquire {
                expected_generation: Some(ownership.generation),
            })
            .await;
        assert!(
            ownership_of(&record).owned_by_self(),
            "B took over: {record:?}"
        );
        harness.finish().await;
    }

    #[tokio::test]
    async fn s2_disconnecting_first_phone_preserves_second_phone_ui_state() {
        let (cert_a, key_a) = identity();
        let (cert_b, key_b) = identity();
        let runtime = FakeRuntime::new(true, true);
        let dir = scratch("s2");
        let harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A"), trusted(&cert_b, "Phone B")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime.clone(),
        )
        .await;
        let mut phone_a = TestPhone::connect(&harness, cert_a, key_a).await;
        let _ = phone_a.call(ClientMessage::GetState {}).await;
        wait_until("first phone projected", || {
            harness.ui.connected_phone().as_deref() == Some("Phone A")
        })
        .await;
        let mut phone_b = TestPhone::connect(&harness, cert_b, key_b).await;
        let _ = phone_b.call(ClientMessage::GetState {}).await;
        wait_until("both phones projected", || {
            harness.ui.connected_phone().as_deref() == Some("Phone B")
        })
        .await;
        let refreshed = Arc::new(tokio::sync::Notify::new());
        let refreshes = Arc::new(AtomicU64::new(0));
        harness.ui.set_refresh_callback({
            let refreshed = refreshed.clone();
            let refreshes = refreshes.clone();
            move || {
                refreshes.fetch_add(1, Ordering::SeqCst);
                refreshed.notify_one();
            }
        });
        let baseline = refreshes.load(Ordering::SeqCst);
        phone_a.close(0);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while refreshes.load(Ordering::SeqCst) <= baseline {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(
                !remaining.is_zero(),
                "disconnect of A was never projected to the UI"
            );
            let _ = tokio::time::timeout(remaining, refreshed.notified()).await;
        }
        assert_eq!(
            harness.ui.connected_phone().as_deref(),
            Some("Phone B"),
            "disconnecting A must not clear B"
        );
        let record = phone_b.call(ClientMessage::GetState {}).await;
        let _ = status_of(&record);
        phone_b.close(0);
        wait_until("no phones projected", || {
            harness.ui.connected_phone().is_none()
        })
        .await;
        harness.finish().await;
    }

    #[tokio::test]
    async fn s3_takeover_waits_for_hardware_release_before_granting_owned_by_self() {
        let (cert_a, key_a) = identity();
        let (cert_b, key_b) = identity();
        let runtime = FakeRuntime::new(true, false);
        let dir = scratch("s3");
        let harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A"), trusted(&cert_b, "Phone B")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime.clone(),
        )
        .await;
        let mut phone_a = TestPhone::connect(&harness, cert_a, key_a).await;
        acquire_and_start_a(&mut phone_a).await;
        let mut phone_b = TestPhone::connect(&harness, cert_b, key_b).await;
        let record = phone_b.call(ClientMessage::GetOwnership {}).await;
        let generation = ownership_of(&record).generation;

        let acquire_id = phone_b
            .send_msg(ClientMessage::Acquire {
                expected_generation: Some(generation),
            })
            .await;
        phone_a.wait_closed(0x20).await;
        wait_until("hardware release invoked for A", || {
            !runtime.snapshot().released.is_empty()
        })
        .await;
        assert_eq!(
            phone_b.try_reply(acquire_id, Duration::ZERO).await,
            None,
            "B must not be granted before hardware release"
        );
        runtime.release_gate.open();
        let record = phone_b.await_reply(acquire_id).await;
        assert!(
            ownership_of(&record).owned_by_self(),
            "B granted after release: {record:?}"
        );
        harness.finish().await;
    }

    #[tokio::test]
    async fn s4_single_writer_settings_persist_preserves_check_updates_and_rejects_failed_save() {
        let (cert_a, key_a) = identity();
        let seed = PersistedSettings {
            check_updates: false,
            ..Default::default()
        };
        let dir = scratch("s4");
        let settings_path = dir.join("settings.json");
        std::fs::write(
            &settings_path,
            serde_json::to_vec(&seed).expect("seed json"),
        )
        .expect("write seed settings");
        let runtime = FakeRuntime::new(true, true);
        let harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A")],
            DesktopStore::open(dir.clone()).load_settings(),
            settings_path.clone(),
            runtime.clone(),
        )
        .await;
        let mut phone_a = TestPhone::connect(&harness, cert_a.clone(), key_a.clone()).await;
        let record = phone_a
            .call(ClientMessage::Acquire {
                expected_generation: None,
            })
            .await;
        assert!(ownership_of(&record).owned_by_self());
        let voice = VoiceSettings {
            suppression: Suppression::Rnnoise,
            ..Default::default()
        };
        let record = phone_a
            .call(ClientMessage::ApplyVoice {
                expected_revision: Revision(0),
                voice,
            })
            .await;
        let (revision, _running) = status_of(&record);
        assert_eq!(revision, Revision(1), "voice commit advances revision");
        let loaded = DesktopStore::open(dir.clone()).load_settings();
        assert_eq!(loaded.revision, Revision(1));
        assert_eq!(loaded.voice, voice);
        assert!(
            !loaded.check_updates,
            "check_updates preserved by the single writer"
        );
        harness.finish().await;

        let bad_dir = scratch("s4bad");
        let bad_path = bad_dir.join("missing").join("settings.json");
        let runtime2 = FakeRuntime::new(true, true);
        let harness2 = spawn_harness(
            vec![trusted(&cert_a, "Phone A")],
            PersistedSettings::default(),
            bad_path.clone(),
            runtime2,
        )
        .await;
        let mut phone_a2 = TestPhone::connect(&harness2, cert_a, key_a).await;
        let record = phone_a2
            .call(ClientMessage::Acquire {
                expected_generation: None,
            })
            .await;
        assert!(ownership_of(&record).owned_by_self());
        let record = phone_a2
            .call(ClientMessage::ApplyVoice {
                expected_revision: Revision(0),
                voice,
            })
            .await;
        match &record {
            ServerRecord::Reply {
                message: ServerReply::Error { code: Code::Busy },
                ..
            } => {}
            other => panic!("expected Busy error after failed save, got {other:?}"),
        }
        let record = phone_a2.call(ClientMessage::GetState {}).await;
        let (revision, _running) = status_of(&record);
        assert_eq!(
            revision,
            Revision(0),
            "failed save does not advance revision"
        );
        assert!(!bad_path.exists());
        harness2.finish().await;
        let _ = std::fs::remove_dir_all(&bad_dir);
    }

    #[tokio::test]
    async fn p_f1_stop_during_pending_mic_start_retires_late_worker() {
        let (cert_a, key_a) = identity();
        let runtime = FakeRuntime::new(false, true);
        let dir = scratch("pf1");
        let harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime.clone(),
        )
        .await;
        let mut phone_a = TestPhone::connect(&harness, cert_a, key_a).await;
        let record = phone_a
            .call(ClientMessage::Acquire {
                expected_generation: None,
            })
            .await;
        assert!(ownership_of(&record).owned_by_self());
        let _start_id = phone_a
            .send_msg(ClientMessage::Start {
                stream: Stream::Mic,
                epoch: Epoch::new(1).expect("epoch"),
            })
            .await;
        let stop_id = phone_a
            .send_msg(ClientMessage::Stop {
                stream: Stream::Mic,
            })
            .await;
        let record = phone_a.await_reply(stop_id).await;
        let (_revision, running) = status_of(&record);
        assert_eq!(running.mic, None, "stop during pending start stops the mic");

        let spawned = runtime.snapshot().spawned.clone();
        assert_eq!(spawned.len(), 1, "one worker spawned: {spawned:?}");
        let worker_op = spawned[0];
        runtime.mic_gate.open();
        wait_until("late worker retired", || {
            runtime.snapshot().retired.contains(&worker_op)
        })
        .await;
        harness.finish().await;
    }

    #[tokio::test]
    async fn p_f5_forget_mid_stream_immediately_closes_owner_and_blocks_next_command() {
        let (cert_a, key_a) = identity();
        let (cert_b, key_b) = identity();
        let fingerprint_a = CertDer::new(cert_a.clone())
            .expect("cert a")
            .fingerprint()
            .to_string();
        let runtime = FakeRuntime::new(true, true);
        let dir = scratch("pf5");
        let harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A"), trusted(&cert_b, "Phone B")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime.clone(),
        )
        .await;
        let mut phone_a = TestPhone::connect(&harness, cert_a, key_a).await;
        acquire_and_start_a(&mut phone_a).await;
        let mut phone_b = TestPhone::connect(&harness, cert_b, key_b).await;
        let _ = phone_b.call(ClientMessage::GetState {}).await;

        assert!(
            harness.handle.forget_peer(&fingerprint_a).await.is_ok(),
            "forget queued"
        );
        phone_a.wait_closed(0x21).await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let record = phone_b.call(ClientMessage::GetOwnership {}).await;
            if ownership_of(&record).state == OwnershipState::Free {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "lease returns to Free"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        harness.finish().await;
    }

    #[tokio::test]
    async fn s5_graceful_shutdown_mid_stream_releases_hardware_and_closes_connections() {
        let (cert_a, key_a) = identity();
        let runtime = FakeRuntime::new(true, true);
        let dir = scratch("s5");
        let harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime.clone(),
        )
        .await;
        let mut phone_a = TestPhone::connect(&harness, cert_a, key_a).await;
        acquire_and_start_a(&mut phone_a).await;
        let records = runtime.snapshot();
        let session_op = *records.acquired.first().expect("hardware attached");
        let worker_op = *records.spawned.first().expect("worker spawned");

        harness.handle.shutdown();
        let task = harness.task.expect("coordinator task");
        let _ = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("coordinator exits cleanly");
        phone_a.wait_closed(0).await;
        let records = runtime.snapshot();
        assert!(
            records.released.contains(&session_op),
            "hardware released: {records:?}"
        );
        assert!(
            records.retired.contains(&worker_op),
            "worker retired: {records:?}"
        );
    }

    #[tokio::test]
    async fn unauthorized_peer_is_closed_and_pruned_from_connections_map() {
        let (cert_trusted, key_trusted) = identity();
        let (cert_bad, key_bad) = identity();
        let runtime = FakeRuntime::new(true, true);
        let dir = scratch("unauth");
        let harness = spawn_harness(
            vec![trusted(&cert_trusted, "Trusted")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime.clone(),
        )
        .await;
        for _ in 0..20 {
            let mut peer = TestPhone::connect(&harness, cert_bad.clone(), key_bad.clone()).await;
            let record = peer.call(ClientMessage::GetState {}).await;
            match &record {
                ServerRecord::Reply {
                    message:
                        ServerReply::Error {
                            code: Code::Unauthorized,
                        },
                    ..
                } => {}
                other => panic!("expected Unauthorized reply, got {other:?}"),
            }
            peer.wait_closed(0).await;
        }
        let mut trusted_phone = TestPhone::connect(&harness, cert_trusted, key_trusted).await;
        let record = trusted_phone
            .call(ClientMessage::Acquire {
                expected_generation: None,
            })
            .await;
        assert!(
            ownership_of(&record).owned_by_self(),
            "trusted phone acquires after unauthorized flood: {record:?}"
        );
        harness.finish().await;
    }

    #[tokio::test]
    async fn rejected_start_when_mic_unavailable_never_starts_media_pump() {
        let (cert_a, key_a) = identity();
        let runtime = FakeRuntime::new(true, true);
        let dir = scratch("rejected-start");
        let harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime.clone(),
        )
        .await;
        harness.handle.on_mic_availability_changed(false);
        let mut phone_a = TestPhone::connect(&harness, cert_a, key_a).await;
        let record = phone_a
            .call(ClientMessage::Acquire {
                expected_generation: None,
            })
            .await;
        assert!(
            ownership_of(&record).owned_by_self(),
            "phone owns the lease: {record:?}"
        );
        let record = phone_a
            .call(ClientMessage::Start {
                stream: Stream::Mic,
                epoch: Epoch::new(1).expect("epoch"),
            })
            .await;
        match &record {
            ServerRecord::Reply {
                message:
                    ServerReply::Error {
                        code: Code::RouteConflict,
                    },
                ..
            } => {}
            other => panic!("expected RouteConflict for unavailable mic, got {other:?}"),
        }
        let records = runtime.snapshot();
        assert!(
            records.mic_starts.is_empty(),
            "rejected start must never start the media pump mic: {records:?}"
        );
        harness.finish().await;
    }

    async fn local_connection() -> (
        quinn::Connection,
        quinn::Endpoint,
        quinn::Endpoint,
        quinn::Connection,
    ) {
        let (server_cert, server_key) = identity();
        let (phone_cert, phone_key) = identity();
        let server = server_endpoint_v3(
            server_v3(server_cert.clone(), server_key).expect("server config"),
            "127.0.0.1:0".parse().expect("addr"),
        )
        .expect("server endpoint");
        let mut client =
            client_endpoint_v3("127.0.0.1:0".parse().expect("addr")).expect("client endpoint");
        client.set_default_client_config(
            client_v3(server_cert, phone_cert, phone_key).expect("client config"),
        );
        let addr = server.local_addr().expect("server addr");
        let (incoming, outgoing) = tokio::join!(
            async {
                server
                    .accept()
                    .await
                    .expect("accept")
                    .await
                    .expect("server handshake")
            },
            client.connect(addr, "omamic.local").expect("connect"),
        );
        let client_conn = outgoing.expect("client handshake");
        (incoming, server, client, client_conn)
    }

    fn dispatch_state() -> State {
        dispatch_state_with(FakeRuntime::new(true, true))
    }

    fn dispatch_state_with(runtime: Arc<dyn CoordinatorRuntime>) -> State {
        let (desktop_cert, _) = identity();
        let desktop_cert = CertDer::new(desktop_cert).expect("desktop cert");
        let desktop_fingerprint = desktop_cert.fingerprint();
        let config = DesktopConfig {
            desktop_cert,
            trusted_mode: false,
            mic_available: true,
            voice_runtime: VoiceRuntime::Off,
            platform: PlatformText::new("Linux").expect("platform"),
            name: EndpointText::new("Test PC").expect("name"),
            endpoints: EndpointList::new(Vec::new()).expect("endpoints"),
            suppression_algorithms: SuppressionList::new(vec![Suppression::None])
                .expect("suppression"),
            persisted: PersistedSettings::default(),
        };
        let (input_tx, _input_rx) = mpsc::unbounded_channel();
        let dir = scratch("state-dispatch");
        let persistence = PersistenceHandle::spawn(DesktopStore::open(dir), input_tx.clone());
        State {
            core: DesktopCore::new(config, TrustStore::new()),
            desktop_fingerprint,
            desktop_name: DisplayName::new("Test PC").expect("name"),
            ui: UiState::new(true),
            persistence,
            runtime,
            input_tx,
            connections: BTreeMap::new(),
            closing_connections: BTreeMap::new(),
            next_conn: 1,
            synced_names: BTreeMap::new(),
            active_session: None,
            workers: BTreeSet::new(),
            active_verification_code: None,
            origin: tokio::time::Instant::now(),
            shutting_down: Arc::new(AtomicBool::new(false)),
        }
    }

    fn status_push() -> ServerRecord {
        ServerRecord::Push {
            message: ServerPush::Status {
                revision: Revision(0),
                running: RunningStreams::default(),
            },
        }
    }

    fn terminal_pair_final() -> ServerRecord {
        ServerRecord::Push {
            message: ServerPush::PairFinal {
                id: DeviceId([1; 16]),
                outcome: PairFinalOutcome::Busy,
            },
        }
    }

    #[tokio::test]
    async fn teardown_escalates_then_closes_connections_then_releases_hardware() {
        let runtime = FakeRuntime::new(true, true);
        let mut state = dispatch_state_with(runtime.clone());
        let (active_conn, _active_server, _active_client_ep, active_client) =
            local_connection().await;
        let (closing_conn, _closing_server, _closing_client_ep, closing_client) =
            local_connection().await;
        runtime.watch_connection("active", active_conn.clone());
        runtime.watch_connection("closing", closing_conn.clone());
        let (out_tx, _out_rx) = mpsc::channel::<ServerRecord>(33);
        let (preempt_tx, _preempt_rx) = oneshot::channel::<CloseCode>();
        state.connections.insert(
            ConnId(1),
            ConnHandle {
                quinn: active_conn,
                remote_addr: "127.0.0.1:1".parse().expect("addr"),
                out_tx: Some(out_tx),
                preempt_tx: Some(preempt_tx),
                task: tokio::spawn(std::future::pending::<()>()),
            },
        );
        state.closing_connections.insert(
            ConnId(2),
            ConnHandle {
                quinn: closing_conn,
                remote_addr: "127.0.0.1:2".parse().expect("addr"),
                out_tx: None,
                preempt_tx: None,
                task: tokio::spawn(std::future::pending::<()>()),
            },
        );
        state.active_session = Some(OpId(9));
        state.teardown().await;
        assert_eq!(
            runtime.snapshot().events,
            vec![
                "EscalateShutdown",
                "ConnClosed(active)",
                "ConnClosed(closing)",
                "ReleaseHardware"
            ]
        );
        assert!(state.connections.is_empty());
        assert!(state.closing_connections.is_empty());
        let active_error = tokio::time::timeout(Duration::from_secs(5), active_client.closed())
            .await
            .expect("active peer closed");
        assert!(
            matches!(
                active_error,
                quinn::ConnectionError::ApplicationClosed(ref closed)
                    if closed.error_code.into_inner()
                        == u64::from(CloseCode::Ended.wire_value())
            ),
            "active connection must close with CloseCode::Ended (0): {active_error:?}"
        );
        let closing_error = tokio::time::timeout(Duration::from_secs(5), closing_client.closed())
            .await
            .expect("closing peer closed");
        assert!(
            matches!(
                closing_error,
                quinn::ConnectionError::ApplicationClosed(ref closed)
                    if closed.error_code.into_inner()
                        == u64::from(CloseCode::Ended.wire_value())
            ),
            "closing connection must close with CloseCode::Ended (0): {closing_error:?}"
        );
    }

    #[tokio::test]
    async fn mic_availability_false_queued_during_shutdown_is_dropped_before_push_routes() {
        let (cert_a, key_a) = identity();
        let runtime = FakeRuntime::new(true, true);
        let dir = scratch("shutdown-mic");
        let mut harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime,
        )
        .await;
        let mut phone = TestPhone::connect(&harness, cert_a, key_a).await;
        let record = phone.call(ClientMessage::GetState {}).await;
        let _ = status_of(&record);
        harness.shutting_down.store(true, Ordering::Release);
        harness
            .handle
            .input_tx
            .send(CoordinatorInput::MicAvailabilityChanged(false))
            .expect("enqueue mic unavailable");
        let id = phone.send_msg(ClientMessage::GetState {}).await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut false_routes = 0usize;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(!remaining.is_zero(), "reply in time");
            let record = phone.recv(remaining).await.expect("server record");
            match record {
                ServerRecord::Reply { id: rid, .. } if rid.get().get() == id => break,
                ServerRecord::Push {
                    message: ServerPush::DesktopRoutes(routes),
                } if routes.mic_available == Some(false) => false_routes += 1,
                _ => {}
            }
        }
        assert_eq!(
            false_routes, 0,
            "shutdown must drop a queued mic unavailable before pushing routes"
        );
        harness.handle.shutdown();
        let task = harness.task.take().expect("coordinator task");
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("coordinator exits cleanly")
            .expect("coordinator task");
        phone.wait_closed(CloseCode::Ended.wire_value()).await;
        assert_eq!(
            phone.close_code(),
            Some(CloseCode::Ended.wire_value()),
            "peer must close with CloseCode::Ended (0)"
        );
        harness.finish().await;
    }

    #[tokio::test]
    async fn graceful_ended_close_flushes_final_record_even_when_32_records_queued() {
        let mut state = dispatch_state();
        let (conn, _server_ep, _client_ep, _client_conn) = local_connection().await;
        let conn_id = ConnId(1);
        let (out_tx, mut out_rx) = mpsc::channel::<ServerRecord>(33);
        let (preempt_tx, preempt_rx) = oneshot::channel::<CloseCode>();
        let (gate_tx, gate_rx) = oneshot::channel::<()>();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let _ = gate_rx.await;
            let _ = done_tx.send(());
        });
        state.connections.insert(
            conn_id,
            ConnHandle {
                quinn: conn,
                remote_addr: "127.0.0.1:1".parse().expect("addr"),
                out_tx: Some(out_tx),
                preempt_tx: Some(preempt_tx),
                task,
            },
        );
        for _ in 0..32 {
            state.dispatch(vec![DesktopEffect::Send {
                conn: conn_id,
                record: status_push(),
            }]);
        }
        state.dispatch(vec![DesktopEffect::Send {
            conn: conn_id,
            record: terminal_pair_final(),
        }]);
        state.dispatch(vec![DesktopEffect::CloseConnection {
            conn: conn_id,
            code: CloseCode::Ended,
        }]);
        assert!(state.connections.is_empty());
        assert!(state.closing_connections.contains_key(&conn_id));
        let mut drained = Vec::new();
        while let Some(record) = out_rx.recv().await {
            drained.push(record);
        }
        assert_eq!(
            drained.len(),
            33,
            "32 queued records plus the reserved terminal record must drain"
        );
        assert!(is_terminal_record(drained.last().expect("last record")));
        assert!(
            preempt_rx.await.is_err(),
            "graceful close drops preempt sender without signaling"
        );
        let _ = gate_tx.send(());
        assert!(
            done_rx.await.is_ok(),
            "graceful close must not abort the connection task"
        );
    }

    #[tokio::test]
    async fn stalled_outbound_queue_closes_with_failed() {
        let mut state = dispatch_state();
        let (conn, _server_ep, _client_ep, _client_conn) = local_connection().await;
        let conn_id = ConnId(1);
        let (out_tx, _out_rx) = mpsc::channel::<ServerRecord>(33);
        let (preempt_tx, preempt_rx) = oneshot::channel::<CloseCode>();
        let (gate_tx, gate_rx) = oneshot::channel::<()>();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let _ = gate_rx.await;
            let _ = done_tx.send(());
        });
        state.connections.insert(
            conn_id,
            ConnHandle {
                quinn: conn,
                remote_addr: "127.0.0.1:1".parse().expect("addr"),
                out_tx: Some(out_tx),
                preempt_tx: Some(preempt_tx),
                task,
            },
        );
        for _ in 0..32 {
            state.dispatch(vec![DesktopEffect::Send {
                conn: conn_id,
                record: status_push(),
            }]);
        }
        state.dispatch(vec![DesktopEffect::Send {
            conn: conn_id,
            record: status_push(),
        }]);
        assert_eq!(
            preempt_rx.await.expect("stalled outbound preempt signal"),
            CloseCode::Failed
        );
        assert!(state.connections.is_empty());
        let _ = gate_tx.send(());
        assert!(
            done_rx.await.is_err(),
            "stalled close aborts the connection task"
        );
    }

    #[tokio::test]
    async fn preemptive_forgotten_close_preempts_queued_records() {
        let mut state = dispatch_state();
        let (conn, _server_ep, _client_ep, _client_conn) = local_connection().await;
        let conn_id = ConnId(1);
        let (out_tx, _out_rx) = mpsc::channel::<ServerRecord>(33);
        let (preempt_tx, preempt_rx) = oneshot::channel::<CloseCode>();
        let (gate_tx, gate_rx) = oneshot::channel::<()>();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let _ = gate_rx.await;
            let _ = done_tx.send(());
        });
        state.connections.insert(
            conn_id,
            ConnHandle {
                quinn: conn,
                remote_addr: "127.0.0.1:1".parse().expect("addr"),
                out_tx: Some(out_tx),
                preempt_tx: Some(preempt_tx),
                task,
            },
        );
        for _ in 0..32 {
            state.dispatch(vec![DesktopEffect::Send {
                conn: conn_id,
                record: status_push(),
            }]);
        }
        state.dispatch(vec![DesktopEffect::CloseConnection {
            conn: conn_id,
            code: CloseCode::Forgotten,
        }]);
        assert_eq!(
            preempt_rx.await.expect("preemptive close signal"),
            CloseCode::Forgotten
        );
        assert!(state.connections.is_empty());
        let _ = gate_tx.send(());
        assert!(
            done_rx.await.is_err(),
            "preemptive close aborts the connection task"
        );
    }

    #[tokio::test]
    async fn failed_trust_persist_does_not_leak_phone_into_list_trusted_or_forget() {
        let (cert_phone, key_phone) = identity();
        let runtime = FakeRuntime::new(true, true);
        let dir = scratch("trust-fail");
        std::fs::create_dir(dir.join("trust.json")).expect("block trust.json");
        let harness = spawn_harness(
            Vec::new(),
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime,
        )
        .await;
        harness.ui.activate_qr_pairing();
        wait_until("pairing URI minted", || {
            harness
                .ui
                .pairing_uri()
                .as_deref()
                .is_some_and(|uri| uri.contains("&t="))
        })
        .await;
        let uri = harness.ui.pairing_uri().expect("pairing uri");
        let parsed = omamic_state::pairing_uri::parse(&uri).expect("valid pairing uri");
        let token = PairToken::new(parsed.token().expect("token").to_hex()).expect("token");
        let mut phone = TestPhone::connect(&harness, cert_phone, key_phone).await;
        let id = DeviceId([7; 16]);
        let phone_nonce = [9u8; 32];
        let record = phone
            .call(ClientMessage::PairRequest {
                id,
                name: DisplayName::new("Phone").expect("name"),
                commitment: omamic_state::sas::commitment(&phone_nonce),
                token: Some(token),
            })
            .await;
        match &record {
            ServerRecord::Reply {
                message: ServerReply::PairNonce { nonce },
                ..
            } => assert_ne!(*nonce, [0u8; 32]),
            other => panic!("expected PairNonce, got {other:?}"),
        }
        let record = phone
            .call(ClientMessage::PairReveal { nonce: phone_nonce })
            .await;
        match &record {
            ServerRecord::Reply {
                message: ServerReply::PairAwaitingConfirm { id: confirmed },
                ..
            } => assert_eq!(*confirmed, id),
            other => panic!("expected PairAwaitingConfirm, got {other:?}"),
        }
        let record = phone
            .call(ClientMessage::PairConfirm { id, accepted: true })
            .await;
        match &record {
            ServerRecord::Reply {
                message:
                    ServerReply::PairFinal {
                        id: final_id,
                        outcome,
                    },
                ..
            } => {
                assert_eq!(*final_id, id);
                assert_eq!(*outcome, PairFinalOutcome::Busy);
            }
            other => panic!("expected PairFinal Busy after persist failure, got {other:?}"),
        }
        assert!(
            harness
                .handle
                .list_trusted()
                .await
                .expect("list trusted")
                .is_empty(),
            "failed trust persist must not leak the phone into ListTrusted"
        );
        assert!(
            harness.handle.forget_peer("Phone").await.is_err(),
            "failed trust persist must not make the phone forgettable"
        );
        harness.finish().await;
    }

    #[tokio::test]
    async fn handover_timeout_keeps_lease_resetting_until_force_reset_ack() {
        let (cert_a, key_a) = identity();
        let (cert_b, key_b) = identity();
        let runtime = FakeRuntime::new(true, false);
        let dir = scratch("handover-timeout");
        let harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A"), trusted(&cert_b, "Phone B")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime.clone(),
        )
        .await;
        let mut phone_a = TestPhone::connect(&harness, cert_a, key_a).await;
        acquire_and_start_a(&mut phone_a).await;
        let session_op = *runtime
            .snapshot()
            .acquired
            .first()
            .expect("A acquired hardware");
        let mut phone_b = TestPhone::connect(&harness, cert_b, key_b).await;
        let record = phone_b.call(ClientMessage::GetOwnership {}).await;
        let generation = ownership_of(&record).generation;
        let acquire_id = phone_b
            .send_msg(ClientMessage::Acquire {
                expected_generation: Some(generation),
            })
            .await;
        phone_a.wait_closed(0x20).await;
        wait_until("force reset issued after handover timeout", || {
            runtime.snapshot().force_resets.contains(&session_op)
        })
        .await;
        let record = phone_b.await_reply(acquire_id).await;
        match &record {
            ServerRecord::Reply {
                message: ServerReply::Error { code: Code::Busy },
                ..
            } => {}
            other => panic!("expected Busy after handover timeout, got {other:?}"),
        }
        let record = phone_b
            .call(ClientMessage::Acquire {
                expected_generation: None,
            })
            .await;
        match &record {
            ServerRecord::Reply {
                message: ServerReply::Error { code: Code::Busy },
                ..
            } => {}
            other => panic!("expected Busy while Resetting, got {other:?}"),
        }
        runtime.release_gate.open();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let record = phone_b
                .call(ClientMessage::Acquire {
                    expected_generation: None,
                })
                .await;
            match &record {
                ServerRecord::Reply {
                    message: ServerReply::Ownership(ownership),
                    ..
                } if ownership.owned_by_self() => break,
                ServerRecord::Reply {
                    message: ServerReply::Error { code: Code::Busy },
                    ..
                } => {}
                other => panic!("expected Busy or OwnedBySelf while settling, got {other:?}"),
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "B acquires after force-reset ack"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(runtime.snapshot().force_resets, vec![session_op]);
        harness.finish().await;
    }

    #[tokio::test]
    async fn pump_wake_listener_fault_fails_owner_and_returns_lease_free() {
        let (cert_a, key_a) = identity();
        let (cert_b, key_b) = identity();
        let runtime = FakeRuntime::new(true, true);
        let dir = scratch("pump-wake-fault");
        let harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A"), trusted(&cert_b, "Phone B")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime.clone(),
        )
        .await;
        let mut phone_a = TestPhone::connect(&harness, cert_a, key_a).await;
        let record = phone_a
            .call(ClientMessage::Acquire {
                expected_generation: None,
            })
            .await;
        assert!(ownership_of(&record).owned_by_self());
        let session_op = *runtime
            .snapshot()
            .acquired
            .last()
            .expect("session acquired");

        let released = runtime.release_sent.notified();
        tokio::pin!(released);
        harness
            .handle
            .input_tx
            .send(CoordinatorInput::PumpFault {
                session_op,
                fault: crate::media_pump::PumpFault::WakeListener,
            })
            .expect("send pump fault");
        phone_a.wait_closed(CloseCode::Failed.wire_value()).await;
        tokio::time::timeout(Duration::from_secs(5), released)
            .await
            .expect("release event sent");
        assert!(runtime.snapshot().released.contains(&session_op));

        let mut phone_b = TestPhone::connect(&harness, cert_b, key_b).await;
        let record = phone_b
            .call(ClientMessage::Acquire {
                expected_generation: None,
            })
            .await;
        assert!(
            ownership_of(&record).owned_by_self(),
            "lease must return Free after the release ack: {record:?}"
        );
        harness.finish().await;
    }

    #[tokio::test]
    async fn shutdown_escalates_already_in_flight_non_forced_release() {
        let (cert_a, key_a) = identity();
        let runtime = FakeRuntime::new(true, false);
        let dir = scratch("shutdown-escalate");
        let mut harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime.clone(),
        )
        .await;
        let mut phone_a = TestPhone::connect(&harness, cert_a, key_a).await;
        let record = phone_a
            .call(ClientMessage::Acquire {
                expected_generation: None,
            })
            .await;
        assert!(ownership_of(&record).owned_by_self());
        let session_op = *runtime
            .snapshot()
            .acquired
            .last()
            .expect("session acquired");
        let _ = phone_a.call(ClientMessage::Release {}).await;
        assert!(
            runtime.snapshot().released.contains(&session_op),
            "normal release started"
        );

        let task = harness.task.take().expect("coordinator task");
        let entered = runtime.release_entered.notified();
        harness.handle.shutdown();
        tokio::time::timeout(Duration::from_secs(5), entered)
            .await
            .expect("teardown reached in-flight release wait");
        assert_eq!(
            runtime.snapshot().escalated,
            1,
            "teardown must escalate the in-flight release before waiting"
        );
        runtime.release_gate.open();
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("coordinator shutdown in time")
            .expect("coordinator task");
        if let Some(accept) = harness.accept_task.take() {
            accept.abort();
        }
        let _ = std::fs::remove_dir_all(&harness.dir);
        drop(phone_a);
    }

    #[tokio::test]
    async fn shutdown_awaits_in_flight_release_task() {
        let (cert_a, key_a) = identity();
        let runtime = FakeRuntime::new(true, false);
        let dir = scratch("shutdown-release");
        let mut harness = spawn_harness(
            vec![trusted(&cert_a, "Phone A")],
            PersistedSettings::default(),
            dir.join("settings.json"),
            runtime.clone(),
        )
        .await;
        let mut phone_a = TestPhone::connect(&harness, cert_a, key_a).await;
        let record = phone_a
            .call(ClientMessage::Acquire {
                expected_generation: None,
            })
            .await;
        assert!(ownership_of(&record).owned_by_self());
        let session_op = *runtime
            .snapshot()
            .acquired
            .last()
            .expect("session acquired");

        let task = harness.task.take().expect("coordinator task");
        let entered = runtime.release_entered.notified();
        harness.handle.shutdown();
        tokio::time::timeout(Duration::from_secs(5), entered)
            .await
            .expect("teardown reached in-flight release wait");
        assert!(
            runtime.snapshot().released.contains(&session_op),
            "teardown released the active session"
        );
        assert!(
            !task.is_finished(),
            "teardown must await the in-flight release completion"
        );
        runtime.release_gate.open();
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("coordinator shutdown in time")
            .expect("coordinator task");
        if let Some(accept) = harness.accept_task.take() {
            accept.abort();
        }
        let _ = std::fs::remove_dir_all(&harness.dir);
        drop(phone_a);
    }
}
