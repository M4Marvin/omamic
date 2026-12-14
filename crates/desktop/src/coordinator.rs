//! Single-owner desktop coordinator: one actor owns DesktopCore and is
//! the only task that mutates it. Every slow effect (disk, audio hardware,
//! worker spawn/retire, human approval) runs in a spawned task owned by
//! the CoordinatorRuntime implementation and reports completion back
//! through the coordinator input channel, so the event loop never blocks
//! on I/O. Per-connection QUIC tasks feed WireIn events in and drain the
//! bounded outbound channel; an RAII guard reports disconnects even on
//! panic, and a stalled peer times out its own writes without stalling
//! the coordinator or any other phone.
use crate::log::warning;
use crate::persistence::PersistenceHandle;
use crate::ui_state::{PowerEvent, UiCommand, UiState};
use omamic_core::transport::{self, Control};
use omamic_state::desktop::{
    DesktopConfig, DesktopCore, DesktopEffect, DesktopEvent, PeerSourceId,
};
use omamic_state::trust::{SavedPeer, TrustStore};
use omamic_state::types::{
    CertDer, CloseCode, ConnId, DisplayName, EndpointList, EndpointText, Fingerprint, MonoMs, OpId,
    PairToken, Route, UnixSecs, VoiceRuntime, VoiceSettings,
};
use omamic_state::wire::{self, ServerRecord};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const QR_TTL_MS: u64 = 300_000;

/// Everything that can wake the coordinator event loop besides UI commands
/// and the deadline timer. Slow completions (disk, worker, approval)
/// arrive here as Desktop events.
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
    OutputsChanged {
        endpoints: EndpointList,
        resolved: Option<EndpointText>,
    },
    MicAvailabilityChanged(bool),
    VoiceRuntimeChanged(VoiceRuntime),
    CaptureFaulted,
    ListTrusted(oneshot::Sender<Vec<SavedPeer>>),
}

/// The hardware/worker boundary. Every DesktopEffect with a slow or
/// blocking completion is routed to exactly one of these methods (Send and
/// CloseConnection are handled inside the coordinator); implementations
/// must never block the caller and must report completion by sending the
/// documented DesktopEvent on `tx`.
pub trait CoordinatorRuntime: Send + Sync {
    /// Spawn the mic voice worker; send MicWorkerReady/MicWorkerFailed.
    fn spawn_voice_worker(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        voice: VoiceSettings,
    );
    /// Prepare a replacement worker for a pending voice change; send
    /// MicWorkerReady/MicWorkerFailed for the same op.
    fn prepare_voice_worker(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        voice: VoiceSettings,
    );
    /// Detach-drop the worker without joining it on this thread.
    fn retire_voice_worker(&self, op: OpId);
    /// Swap the prepared worker into the live mic chain.
    fn swap_voice_worker(&self, op: OpId);
    /// Open the output route; send RouteOpened.
    fn open_route(&self, tx: &mpsc::UnboundedSender<CoordinatorInput>, op: OpId, route: Route);
    /// Attach the per-session media pump; called only when DesktopCore
    /// transitions the lease to Owned for this session.
    fn attach_session_hardware(
        &self,
        conn: ConnId,
        session_op: OpId,
        quinn_conn: quinn::Connection,
    );
    /// Stop the per-session media pump (flushing the virtual mic ring so
    /// no stale samples leak), then send AudioHardwareReleased.
    fn release_session_hardware(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        session_op: OpId,
        force: bool,
    );
    /// Ask the person; send HumanApproved/HumanDeclined for the op.
    fn request_human_approval(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        op: OpId,
        code: String,
        name: DisplayName,
        replaces: Option<Fingerprint>,
    );
    fn cancel_human_approval(&self, op: OpId);
    /// Force-reset the audio hardware after a lost release ack; must also
    /// complete the release by sending AudioHardwareReleased.
    fn force_reset_audio_hardware(
        &self,
        tx: &mpsc::UnboundedSender<CoordinatorInput>,
        session_op: OpId,
    );
    /// Fresh pairing nonce entropy. The all-zero nonce is rejected.
    fn generate_nonce(&self) -> Result<[u8; 32], String> {
        let mut nonce = [0u8; 32];
        getrandom::fill(&mut nonce).map_err(|error| error.to_string())?;
        if nonce == [0u8; 32] {
            return Err("entropy source returned a zero nonce".into());
        }
        Ok(nonce)
    }
    /// Re-advertise discovery (QR changed or the machine woke).
    fn refresh_discovery(&self, pairing_uri: Option<String>);
}

/// Cloneable handle to the coordinator actor.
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

    /// Forget the trusted phone matching a name or fingerprint (prefix ok).
    /// Err when no phone matches or the name/query is ambiguous.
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

    pub fn on_voice_runtime_changed(&self, runtime: VoiceRuntime) -> bool {
        self.input_tx
            .send(CoordinatorInput::VoiceRuntimeChanged(runtime))
            .is_ok()
    }

    pub fn on_capture_faulted(&self) -> bool {
        self.input_tx.send(CoordinatorInput::CaptureFaulted).is_ok()
    }

    /// Graceful teardown: the loop stops accepting, releases active
    /// session hardware, flushes persistence, and closes every QUIC
    /// connection with CloseCode::Ended.
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }
}

/// Spawns the coordinator. `make_persistence` receives the coordinator
/// input sender so the persistence actor can report completions back in.
pub fn spawn(
    config: DesktopConfig,
    trust: TrustStore,
    ui: Arc<UiState>,
    make_persistence: impl FnOnce(mpsc::UnboundedSender<CoordinatorInput>) -> PersistenceHandle,
    runtime: Arc<dyn CoordinatorRuntime>,
) -> (CoordinatorHandle, JoinHandle<()>) {
    let (input_tx, input_rx) = mpsc::unbounded_channel();
    let persistence = make_persistence(input_tx.clone());
    let ui_rx = ui.bind_coordinator();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let handle = CoordinatorHandle {
        input_tx: input_tx.clone(),
        shutdown_tx: Arc::new(shutdown_tx),
    };
    let task = tokio::spawn(run(
        State {
            core: DesktopCore::new(config, trust.clone()),
            trust,
            ui,
            persistence,
            runtime,
            input_tx,
            connections: BTreeMap::new(),
            next_conn: 1,
            synced_names: BTreeMap::new(),
            active_session: None,
            workers: BTreeSet::new(),
            origin: tokio::time::Instant::now(),
        },
        input_rx,
        ui_rx,
        shutdown_rx,
    ));
    (handle, task)
}

struct ConnHandle {
    quinn: quinn::Connection,
    out_tx: mpsc::Sender<ServerRecord>,
    task: JoinHandle<()>,
}

struct State {
    core: DesktopCore,
    trust: TrustStore,
    ui: Arc<UiState>,
    persistence: PersistenceHandle,
    runtime: Arc<dyn CoordinatorRuntime>,
    input_tx: mpsc::UnboundedSender<CoordinatorInput>,
    connections: BTreeMap<ConnId, ConnHandle>,
    next_conn: u64,
    synced_names: BTreeMap<ConnId, String>,
    active_session: Option<OpId>,
    workers: BTreeSet<OpId>,
    origin: tokio::time::Instant,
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
                    if let Some(handle) = self.connections.get(&conn)
                        && handle.out_tx.try_send(record).is_err()
                    {
                        // Stalled/full outbound queue: close this one
                        // phone rather than blocking the coordinator.
                        warning!("outbound queue full for conn {}; closing it", conn.0);
                        if let Some(handle) = self.connections.remove(&conn) {
                            handle
                                .quinn
                                .close(CloseCode::Failed.wire_value().into(), b"stalled");
                            handle.task.abort();
                        }
                    }
                }
                DesktopEffect::CloseConnection { conn, code } => {
                    if let Some(handle) = self.connections.remove(&conn) {
                        handle.quinn.close(code.wire_value().into(), b"closed");
                        handle.task.abort();
                    }
                }
                DesktopEffect::RequestHumanApproval {
                    op,
                    code,
                    name,
                    replaces,
                } => {
                    self.runtime
                        .request_human_approval(&self.input_tx, op, code, name, replaces);
                }
                DesktopEffect::CancelHumanApproval { op } => {
                    self.runtime.cancel_human_approval(op);
                }
                DesktopEffect::PersistTrust { op, trust } => {
                    self.trust = trust.clone();
                    self.persistence.save_trust(op, trust);
                }
                DesktopEffect::PersistSettings { op, settings } => {
                    self.persistence.save_settings(op, settings);
                }
                DesktopEffect::OpenRoute { op, route } => {
                    self.runtime.open_route(&self.input_tx, op, route);
                }
                DesktopEffect::SpawnVoiceWorker { op, voice } => {
                    self.workers.insert(op);
                    self.runtime.spawn_voice_worker(&self.input_tx, op, voice);
                }
                DesktopEffect::PrepareVoiceWorker { op, voice } => {
                    self.workers.insert(op);
                    self.runtime.prepare_voice_worker(&self.input_tx, op, voice);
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
                    self.workers.remove(&op);
                    self.runtime.retire_voice_worker(op);
                }
                DesktopEffect::SwapVoiceWorker { op } => {
                    self.workers.insert(op);
                    self.runtime.swap_voice_worker(op);
                }
                DesktopEffect::AcquireAudioHardware { session_op } => {
                    self.active_session = Some(session_op);
                    if let Some(owner) = lease_owner
                        && let Some(handle) = self.connections.get(&owner)
                    {
                        self.runtime.attach_session_hardware(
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
            }
        }
    }

    fn handle_ui(&mut self, command: UiCommand) {
        match command {
            UiCommand::ActivateQr(reply) => {
                let mut bytes = [0u8; 16];
                if let Err(error) = getrandom::fill(&mut bytes) {
                    let _ = reply.send(Err(std::io::Error::other(error.to_string())));
                    return;
                }
                let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
                let Some(pair_token) = PairToken::new(token.clone()) else {
                    let _ = reply.send(Err(std::io::Error::other("invalid QR token")));
                    return;
                };
                let expires_at = MonoMs(self.now().0.saturating_add(QR_TTL_MS));
                self.step(DesktopEvent::ActivateQr {
                    token: pair_token,
                    expires_at,
                });
                self.ui.apply_qr_token(token.clone());
                self.runtime.refresh_discovery(self.ui.pairing_uri());
                let _ = reply.send(Ok(token));
            }
            UiCommand::DeactivateQr => {
                self.step(DesktopEvent::DeactivateQr);
                self.runtime.refresh_discovery(self.ui.pairing_uri());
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
        match input {
            CoordinatorInput::Desktop(event) => self.step(event),
            CoordinatorInput::NewConnection { conn, source } => {
                let conn_id = ConnId(self.next_conn);
                self.next_conn = self.next_conn.saturating_add(1).max(1);
                if let Ok(rtt) = u32::try_from(conn.rtt().as_millis()) {
                    self.ui.set_rtt_ms(Some(rtt));
                }
                let (out_tx, out_rx) = mpsc::channel(32);
                let task = tokio::spawn(run_connection(
                    conn_id,
                    conn.clone(),
                    source,
                    out_rx,
                    self.input_tx.clone(),
                ));
                self.connections.insert(
                    conn_id,
                    ConnHandle {
                        quinn: conn,
                        out_tx,
                        task,
                    },
                );
            }
            CoordinatorInput::ForgetPeer { query, reply } => {
                let lowered = query.to_lowercase();
                let matches: Vec<&SavedPeer> = self
                    .trust
                    .phones()
                    .iter()
                    .filter(|peer| {
                        peer.name().as_str().eq_ignore_ascii_case(&query)
                            || peer.fingerprint().to_string().starts_with(&lowered)
                    })
                    .collect();
                let _ = reply.send(match matches.as_slice() {
                    [] => Err(format!("no paired phone matches \u{201c}{query}\u{201d}")),
                    [peer] => {
                        let cert = peer.certificate().clone();
                        let name = peer.name().to_string();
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
                    .trust
                    .phones()
                    .iter()
                    .map(|peer| peer.name().to_string())
                    .collect();
                self.step(DesktopEvent::ForgetAllPhones);
                let _ = reply.send(Ok(names));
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
            CoordinatorInput::VoiceRuntimeChanged(runtime) => {
                self.step(DesktopEvent::VoiceRuntimeChanged(runtime));
            }
            CoordinatorInput::CaptureFaulted => self.step(DesktopEvent::CaptureFaulted),
            CoordinatorInput::ListTrusted(reply) => {
                let _ = reply.send(self.trust.phones().to_vec());
            }
        }
    }

    async fn teardown(&mut self) {
        if let Some(session_op) = self.active_session.take() {
            self.runtime
                .release_session_hardware(&self.input_tx, session_op, false);
        }
        let workers: Vec<OpId> = self.workers.iter().copied().collect();
        for op in workers {
            self.runtime.retire_voice_worker(op);
        }
        self.persistence.flush().await;
        for (_, handle) in std::mem::take(&mut self.connections) {
            handle
                .quinn
                .close(CloseCode::Ended.wire_value().into(), b"shutdown");
            handle.task.abort();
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
                        // UiState dropped: park this branch forever by
                        // replacing it with a pending receiver is not
                        // possible, so keep the (closed) receiver; recv on
                        // a closed channel returns None immediately and
                        // would spin. Exit instead: no UI, no coordinator.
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
    state.teardown().await;
}

/// Sends Disconnected when the connection task exits for any reason,
/// including panic unwind.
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
    tx: mpsc::UnboundedSender<CoordinatorInput>,
) {
    let _guard = DisconnectGuard {
        tx: tx.clone(),
        conn: conn_id,
    };
    // Register with DesktopCore as soon as the peer certificate is known,
    // before waiting for a stream or the first frame: an idle post-TLS
    // peer then counts against MAX_CONNECTIONS from the start and the
    // disconnect guard cleans it up on the handshake timeout below.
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
    // DesktopCore ignores this unless the certificate is trusted.
    let _ = tx.send(CoordinatorInput::Desktop(
        DesktopEvent::ConnectionAuthenticated { conn: conn_id },
    ));
    let Ok(Ok(streams)) = tokio::time::timeout(WRITE_TIMEOUT, conn.accept_bi()).await else {
        conn.close(CloseCode::Failed.wire_value().into(), b"handshake");
        return;
    };
    let mut control = Control::new(streams);
    // First-frame handshake deadline: a peer that opens the control
    // stream but never sends a frame is closed after WRITE_TIMEOUT.
    let first_frame_deadline = tokio::time::Instant::now() + WRITE_TIMEOUT;
    let mut first_frame = true;
    loop {
        tokio::select! {
            biased;
            record = out_rx.recv() => {
                let Some(record) = record else { break };
                let framed = match wire::encode_server(&record) {
                    Ok(framed) => framed,
                    Err(_) => continue,
                };
                match tokio::time::timeout(WRITE_TIMEOUT, control.write_frame(&framed[4..])).await {
                    Ok(Ok(())) => {}
                    _ => {
                        conn.close(CloseCode::Failed.wire_value().into(), b"write");
                        break;
                    }
                }
            }
            frame = control.read_frame() => {
                match frame {
                    Ok(payload) => {
                        first_frame = false;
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
            _ = tokio::time::sleep_until(first_frame_deadline), if first_frame => {
                conn.close(CloseCode::Failed.wire_value().into(), b"handshake");
                break;
            }
            _reason = conn.closed() => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::{PersistenceHandle, load_settings};
    use omamic_core::transport::{client_endpoint_v3, client_v3, server_endpoint_v3, server_v3};
    use omamic_state::types::{
        Code, EndpointList, Epoch, PersistedSettings, PlatformText, ReqId, Revision, Stream,
        Suppression, SuppressionList,
    };
    use omamic_state::wire::{
        ClientMessage, ClientRecord, OwnershipState, RunningStreams, ServerReply,
    };
    use std::net::SocketAddr;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Mutex, MutexGuard};

    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    // -- controllable fake runtime -------------------------------------

    struct Gate {
        open: AtomicBool,
    }

    impl Gate {
        fn new(open: bool) -> Self {
            Self {
                open: AtomicBool::new(open),
            }
        }
        fn open(&self) {
            self.open.store(true, Ordering::Release);
        }
        async fn wait(&self) {
            while !self.open.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
    }

    #[derive(Default, Debug)]
    struct Records {
        spawned: Vec<OpId>,
        acquired: Vec<OpId>,
        released: Vec<OpId>,
        retired: Vec<OpId>,
        refreshes: usize,
    }

    struct FakeRuntime {
        records: Arc<Mutex<Records>>,
        mic_gate: Arc<Gate>,
        release_gate: Arc<Gate>,
    }

    impl FakeRuntime {
        fn new(mic_open: bool, release_open: bool) -> Arc<Self> {
            Arc::new(Self {
                records: Arc::new(Mutex::new(Records::default())),
                mic_gate: Arc::new(Gate::new(mic_open)),
                release_gate: Arc::new(Gate::new(release_open)),
            })
        }
        fn snapshot(&self) -> Records {
            let records = lock(&self.records);
            Records {
                spawned: records.spawned.clone(),
                acquired: records.acquired.clone(),
                released: records.released.clone(),
                retired: records.retired.clone(),
                refreshes: records.refreshes,
            }
        }
    }

    impl CoordinatorRuntime for FakeRuntime {
        fn spawn_voice_worker(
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

        fn retire_voice_worker(&self, op: OpId) {
            lock(&self.records).retired.push(op);
        }

        fn swap_voice_worker(&self, _op: OpId) {}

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
            lock(&self.records).released.push(session_op);
            if force {
                let _ = tx.send(CoordinatorInput::Desktop(
                    DesktopEvent::AudioHardwareReleased { session_op },
                ));
                return;
            }
            let tx = tx.clone();
            let gate = self.release_gate.clone();
            tokio::spawn(async move {
                gate.wait().await;
                let _ = tx.send(CoordinatorInput::Desktop(
                    DesktopEvent::AudioHardwareReleased { session_op },
                ));
            });
        }

        fn request_human_approval(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            op: OpId,
            _code: String,
            _name: DisplayName,
            _replaces: Option<Fingerprint>,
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
            let _ = tx.send(CoordinatorInput::Desktop(
                DesktopEvent::AudioHardwareReleased { session_op },
            ));
        }

        fn refresh_discovery(&self, _pairing_uri: Option<String>) {
            lock(&self.records).refreshes += 1;
        }
    }

    // -- real QUIC harness ----------------------------------------------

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
        ui.set_pairing_info("omamic://pair#v=1".into(), server_addr.to_string());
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
        let trust_path = dir.join("identity.json");
        let dyn_runtime: Arc<dyn CoordinatorRuntime> = runtime;
        let (handle, task) = spawn(
            config,
            trust,
            ui.clone(),
            |tx| PersistenceHandle::spawn(settings_path.clone(), trust_path, tx),
            dyn_runtime,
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

    // -- tests ------------------------------------------------------------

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

        // While A streams, B's control plane answers immediately.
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
        // CAS takeover with the observed generation succeeds.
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
        // A real phone opens with GetState (a bare open_bi sends no QUIC
        // packet, so the server only sees the stream once it writes).
        let _ = phone_a.call(ClientMessage::GetState {}).await;
        // Connect sequentially so B deterministically gets the higher
        // connection id (accept tasks race otherwise).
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
        phone_a.close(0);
        // Give the disconnect guard time to reach the coordinator.
        tokio::time::sleep(Duration::from_secs(1)).await;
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
        // A is deposed immediately (Moved), but B's grant waits on the
        // hardware release gate.
        phone_a.wait_closed(0x20).await;
        assert_eq!(
            phone_b
                .try_reply(acquire_id, Duration::from_millis(400))
                .await,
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
            load_settings(&settings_path),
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
        let loaded = load_settings(&settings_path);
        assert_eq!(loaded.revision, Revision(1));
        assert_eq!(loaded.voice, voice);
        assert!(
            !loaded.check_updates,
            "check_updates preserved by the single writer"
        );
        harness.finish().await;

        // A failed save must not advance the revision.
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
                message:
                    ServerReply::Error {
                        code: Code::Invalid,
                    },
                ..
            } => {}
            other => panic!("expected Invalid error after failed save, got {other:?}"),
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
        // B now observes the lease free (poll through the handover).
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
}
