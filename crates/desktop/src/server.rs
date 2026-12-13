use crate::approval::Answer;
use crate::identity::Identity;
use crate::log::{debug, error, info, warning};
use crate::pairing::{Hub, phone_id};
use crate::stream::Exit;
use omamic_core::{
    pcm::PcmProducer,
    protocol::{
        Code, DesktopRoutes, DeviceId, Endpoint, Message, PairOutcome, Record, Route,
        VoiceSettings, close,
    },
    transport::{self, Control},
    wake::Wake,
};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn computer_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| fs::read_to_string("/proc/sys/kernel/hostname").ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty() && name.len() <= 63 && !name.chars().any(char::is_control))
        .unwrap_or_else(|| "omamic computer".into())
}
#[derive(Clone, Copy)]
pub struct Demand {
    pub frames: usize,
    pub at: Instant,
    pub reset: bool,
}
pub enum CaptureOperation {
    Active(bool, oneshot::Sender<bool>),
    Inventory(oneshot::Sender<std::result::Result<Vec<Endpoint>, String>>),
    Route(Route, oneshot::Sender<Option<CaptureRoute>>),
}
pub type Resolved = tokio::sync::watch::Receiver<Option<String>>;
pub struct CaptureRoute {
    pub samples: rtrb::Consumer<crate::audio::Captured>,
    pub fault: Arc<AtomicBool>,
    pub resolved: Resolved,
}
pub type CaptureCommand = (CaptureOperation, tokio::sync::OwnedSemaphorePermit);
pub struct Ports {
    pub mic: PcmProducer,
    pub mic_available: Arc<AtomicBool>,
    /// `None` while the chosen output is gone.
    pub capture: Option<CaptureRoute>,
    pub demand: rtrb::Consumer<Demand>,
    pub wake: Wake,
    pub reset: Arc<AtomicBool>,
    pub route: Route,
    /// The chosen output's label, to name it while it is gone.
    pub label: Option<String>,
    /// Marked changed whenever an output appears or goes away.
    pub outputs: tokio::sync::watch::Receiver<()>,
    pub revision: u64,
    pub voice: VoiceSettings,
    pub commands: crate::audio::CommandSender,
    pub command_slots: Arc<tokio::sync::Semaphore>,
    /// Pair phones without asking; from the saved settings or `--trusted`.
    pub trusted: bool,
    pub ui: Arc<crate::ui_state::UiState>,
}
impl Ports {
    pub fn output(&self) -> Option<String> {
        self.capture
            .as_ref()
            .and_then(|capture| capture.resolved.borrow().clone())
    }
}
pub struct Network {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<transport::Result<()>>>,
}
impl Network {
    /// Stops the engine and returns why it ended, if it failed first.
    pub fn finish(mut self) -> Result<()> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        match self.thread.take().map(std::thread::JoinHandle::join) {
            None | Some(Ok(Ok(()))) => Ok(()),
            Some(Ok(Err(error))) => Err(error),
            Some(Err(_)) => Err("the secure engine panicked".into()),
        }
    }
}
impl Drop for Network {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Calls `failed` unless the engine exits successfully. The drop guard also
/// runs while a panic unwinds out of `Runtime::block_on`.
struct FailureCallback<F: FnOnce()> {
    callback: Option<F>,
}
impl<F: FnOnce()> FailureCallback<F> {
    fn new(callback: F) -> Self {
        Self {
            callback: Some(callback),
        }
    }

    fn disarm(&mut self) {
        self.callback = None;
    }
}
impl<F: FnOnce()> Drop for FailureCallback<F> {
    fn drop(&mut self) {
        if let Some(callback) = self.callback.take() {
            callback();
        }
    }
}

/// The right to serve phones, which one omamic holds for its whole life.
pub struct Claim {
    _lock: fs::File,
    path: PathBuf,
}

/// Taken before touching the sound server, whose leftovers from an earlier
/// omamic are removed on start.
pub fn claim() -> Result<Claim> {
    let directory = crate::identity::directory()?;
    fs::create_dir_all(&directory)?;
    let lock = crate::identity::agent_lock(&directory)?.ok_or("omamic is already running")?;
    Ok(Claim {
        _lock: lock,
        path: directory.join("identity.json"),
    })
}

/// Starts the engine that serves phones; `failed` asks the audio loop to stop
/// if the engine ends with an error.
pub fn start(
    claim: &Claim,
    ports: Ports,
    failed: impl FnOnce() + Send + 'static,
) -> Result<Network> {
    let path = claim.path.clone();
    let identity = crate::identity::load_or_create(&path)?;
    ports.ui.set_paired_empty(identity.trust.phones.is_empty());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (stop, stopped) = oneshot::channel();
    let thread = std::thread::Builder::new()
        .name("omamic-engine".into())
        .spawn(move || {
            let mut failure = FailureCallback::new(failed);
            let result = runtime.block_on(listen(path, identity, ports, stopped));
            if result.is_ok() {
                failure.disarm();
            }
            result
        })?;
    Ok(Network {
        stop: Some(stop),
        thread: Some(thread),
    })
}

async fn listen(
    path: PathBuf,
    identity: Identity,
    ports: Ports,
    mut stop: oneshot::Receiver<()>,
) -> transport::Result<()> {
    crate::platform::raise_thread_priority().await;
    let config = transport::server(identity.certificate.clone(), identity.private_key.clone())?;
    let endpoint = transport::server_endpoint(config, identity.bind)
        .map_err(|error| format!("cannot listen on {}: {error}", identity.bind))?;
    info!(
        "version {} listening on {} (UDP)",
        env!("CARGO_PKG_VERSION"),
        identity.bind
    );
    let identity = Arc::new(std::sync::Mutex::new(identity));
    let trusted = ports.trusted;
    let hub = Hub::new(identity.clone(), path.clone(), trusted);
    let commands = tokio::spawn({
        let hub = hub.clone();
        async move {
            if let Err(error) = crate::devices::serve(hub).await {
                error!("omamic devices/forget unavailable: {error}");
            }
        }
    });
    let service_name = computer_name();
    let device_id =
        omamic_core::session::fingerprint(&identity.lock().unwrap().certificate).to_string();
    let local_port = endpoint.local_addr()?.port();
    refresh_pairing_uri(&ports.ui, &service_name, &device_id, local_port);
    let bind_addr = identity.lock().unwrap().bind;
    let mut power_rx = ports.ui.take_power_rx();
    let mut discovery =
        Some(crate::discovery::Publisher::start(&service_name, &device_id, local_port).await?);
    // The daemon is listening and discoverable; a first install must not go
    // unnoticed.
    #[cfg(target_os = "linux")]
    tokio::spawn(crate::notification::welcome());
    let ports = Arc::new(tokio::sync::Mutex::new(ports));
    let mut workers = tokio::task::JoinSet::new();
    let mut window = Instant::now();
    let mut count = 0;
    let result = loop {
        tokio::select! {
            _ = &mut stop => break Ok(()),
            _ = hub.storage_failed() => {
                break Err("identity storage requires restart".into());
            }
            Some(power_ev) = async {
                match &mut power_rx {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                match power_ev {
                    crate::ui_state::PowerEvent::Suspend => {
                        info!("system suspending; pausing streams cleanly");
                    }
                    crate::ui_state::PowerEvent::Resume => {
                        info!("system resumed; recovering socket, mDNS, and audio endpoints");
                        let mut backoff = Duration::from_millis(100);
                        let mut rebound = false;
                        for _ in 0..5 {
                            match omamic_core::transport::bind_udp(bind_addr) {
                                Ok(sock) => {
                                    if let Err(err) = endpoint.rebind(sock) {
                                        warning!("UDP socket rebind failed: {err}");
                                    } else {
                                        rebound = true;
                                        break;
                                    }
                                }
                                Err(err) => {
                                    warning!("UDP bind on resume failed ({err}); retrying");
                                }
                            }
                            tokio::time::sleep(backoff).await;
                            backoff *= 2;
                        }
                        if rebound {
                            // DHCP may have handed out a new lease while the
                            // machine slept; the QR code must point at it.
                            refresh_pairing_uri(&ports.lock().await.ui, &service_name, &device_id, local_port);
                            drop(discovery.take());
                            match crate::discovery::Publisher::start(
                                &service_name,
                                &device_id,
                                local_port,
                            )
                            .await
                            {
                                Ok(next) => discovery = Some(next),
                                Err(err) => warning!("mDNS re-register on resume failed: {err}"),
                            }
                        }
                        #[cfg(windows)]
                        ports.lock().await.commands.notify_power_resume();
                    }
                }
            }
            Some(_) = workers.join_next(), if !workers.is_empty() => {},
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { break Ok(()); };
                if window.elapsed() >= Duration::from_secs(1) {
                    window = Instant::now();
                    count = 0;
                }
                count += 1;
                if count > 8 || workers.len() >= 16 {
                    incoming.refuse();
                    continue;
                }
                if !incoming.remote_address_validated() {
                    let _ = incoming.retry();
                    continue;
                }
                workers.spawn(serve_incoming(incoming, hub.clone(), ports.clone()));
            }
        }
    };
    commands.abort();
    endpoint.close(close::ENDED, b"shutdown");
    workers.shutdown().await;

    result
}

async fn serve_incoming(
    incoming: quinn::Incoming,
    hub: Arc<Hub>,
    ports: Arc<tokio::sync::Mutex<Ports>>,
) {
    let Ok(Ok(c)) = tokio::time::timeout(Duration::from_secs(5), incoming).await else {
        return;
    };
    let result = match hub.register(&c) {
        Ok(()) => serve_connection(&c, &hub, &ports).await,
        Err(error) => Err(error),
    };
    if let Err(error) = &result {
        debug!("connection from {} closed: {error}", c.remote_address());
    }
    hub.release(&c);
    hub.unregister(&c);
    let code = if result.is_ok() {
        close::ENDED
    } else {
        close::FAILED
    };
    c.close(code, b"session ended");
}

async fn serve_connection(
    c: &quinn::Connection,
    hub: &Arc<Hub>,
    ports: &tokio::sync::Mutex<Ports>,
) -> transport::Result<()> {
    let mut control =
        Control::new(tokio::time::timeout(Duration::from_secs(5), c.accept_bi()).await??);
    let first = tokio::time::timeout(Duration::from_secs(5), control.read()).await??;
    let cert = transport::peer_certificate(c)?;
    if matches!(first.message, Message::PairRequest { .. }) {
        let ui = ports.lock().await.ui.clone();
        return pair(c, &mut control, hub, &ui, first, cert).await;
    }
    if !matches!(first.message, Message::GetState {}) || !hub.trusted(&cert) {
        info!(
            "refused {} from {}: not paired",
            hub.describe(&cert),
            c.remote_address().ip()
        );
        control
            .write(&Record::new(
                first.request_id,
                Message::Error {
                    code: Code::Unauthorized,
                },
            ))
            .await?;
        control.send.finish()?;
        let _ = tokio::time::timeout(Duration::from_secs(2), control.send.stopped()).await;
        return Err("pair again".into());
    }
    if let Err(error) = hub.touch(&cert).await {
        warning!("could not record phone activity: {error}");
    }
    let who = hub.describe(&cert);
    info!("{who} connected from {}", c.remote_address().ip());
    {
        let ui = &ports.lock().await.ui;
        ui.set_connected(Some(who.clone()));
        ui.set_rtt_ms(u32::try_from(c.rtt().as_millis()).ok());
    }
    let since = Instant::now();
    let result = serve_phone(c, &mut control, hub, ports, &cert, first.request_id).await;
    ports.lock().await.ui.set_connected(None);
    info!(
        "{who} disconnected after {}: {}",
        elapsed(since.elapsed()),
        ended(c, &result)
    );
    result
}

/// How long a session lasted, to the second.
fn elapsed(time: Duration) -> String {
    let seconds = time.as_secs();
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s}s"),
        (h, m, _) => format!("{h}h {m}m"),
    }
}

/// Why a phone's session ended, as the person would put it.
fn ended(c: &quinn::Connection, result: &transport::Result<()>) -> String {
    match (c.close_reason(), result) {
        (_, Ok(())) => "the phone was unpaired".into(),
        (Some(quinn::ConnectionError::ApplicationClosed(closed)), _)
            if closed.error_code == close::ENDED =>
        {
            "the phone closed the connection".into()
        }
        (Some(quinn::ConnectionError::TimedOut), _) => "the phone stopped answering".into(),
        (Some(quinn::ConnectionError::LocallyClosed) | None, Err(error)) => error.to_string(),
        (Some(reason), _) => reason.to_string(),
    }
}

async fn serve_phone(
    c: &quinn::Connection,
    control: &mut Control,
    hub: &Arc<Hub>,
    ports: &tokio::sync::Mutex<Ports>,
    cert: &[u8],
    first: u32,
) -> transport::Result<()> {
    let idle = || Message::Status {
        revision: 0,
        running: [None; 2],
    };
    control.write(&Record::new(first, idle())).await?;
    loop {
        let request = control.read().await?;
        if !hub.trusted(cert) {
            return Err("forgotten; pair again".into());
        }
        let message = match request.message {
            Message::GetOwnership {} | Message::Release {} => hub.status(c),
            Message::GetState {} => idle(),
            Message::Capabilities { .. } => {
                let desktop = if let Ok(mut available) = ports.try_lock() {
                    Some(desktop_routes(&mut available).await)
                } else {
                    None
                };
                Message::Capabilities { desktop }
            }
            Message::Unpair {} => {
                hub.forget(cert).await?;
                return Ok(());
            }
            Message::Acquire {
                expected_generation,
            } => {
                let lease = hub.acquire(cert, c, expected_generation)?;
                if matches!(lease, Message::Ownership { owned: true, .. }) {
                    match own_audio(c, control, hub, ports, request.request_id, lease).await? {
                        Exit::Released(id) => {
                            control.write(&Record::new(id, hub.status(c))).await?;
                            continue;
                        }
                        Exit::Unpaired => return Ok(()),
                    }
                } else {
                    lease
                }
            }
            _ => Message::Error {
                code: Code::Unsupported,
            },
        };
        control
            .write(&Record::new(request.request_id, message))
            .await?;
    }
}

/// Holds the audio for this phone from the granted `lease` until it lets go.
async fn own_audio(
    c: &quinn::Connection,
    control: &mut Control,
    hub: &Arc<Hub>,
    ports: &tokio::sync::Mutex<Ports>,
    request_id: u32,
    lease: Message,
) -> transport::Result<Exit> {
    let cancelled = || -> transport::Result<Exit> { Err("cancelled acquisition".into()) };
    let mut audio = tokio::select! {
        audio = ports.lock() => audio,
        _ = c.closed() => return cancelled(),
    };
    if c.close_reason().is_some() {
        return cancelled();
    }
    control.write(&Record::new(request_id, lease)).await?;
    let result = crate::stream::run(c, control, &mut audio, hub).await;
    audio.reset.store(true, Ordering::Release);
    if audio.capture.is_some() {
        let _ = capture_active(&audio, false).await;
    }
    hub.release(c);
    result
}

async fn pair(
    c: &quinn::Connection,
    control: &mut Control,
    hub: &Arc<Hub>,
    ui: &Arc<crate::ui_state::UiState>,
    request: Record,
    cert: Vec<u8>,
) -> transport::Result<()> {
    let request_id = request.request_id;
    let Message::PairRequest {
        id,
        name,
        commitment,
        token,
    } = request.message
    else {
        return Err("not a pairing request".into());
    };
    if id == DeviceId::default() {
        return Err("invalid pairing request".into());
    }
    // A valid QR token is checked first: it is only spent once the pairing
    // commits, so a failed handshake leaves the person's code usable.
    let has_valid_qr = token.as_deref().is_some_and(|t| ui.matches_qr_token(t));
    let _permit = hub.begin_pairing()?;
    let (nonce, phone_nonce) = exchange_nonces(control, request_id, commitment).await?;
    let who = format!("\"{name}\" ({})", phone_id(&cert));
    info!("{who} asks to pair from {}", c.remote_address().ip());
    // 65,536 SHA-256 rounds must not stall the QUIC/audio event loop.
    let code = {
        let (cert, desktop, phone_nonce) = (cert.clone(), hub.certificate(), phone_nonce);
        tokio::task::spawn_blocking(move || {
            omamic_core::session::verification_code(&cert, &desktop, &phone_nonce, &nonce)
        })
        .await?
    };
    let replaces = if hub.trusted(&cert) {
        None
    } else {
        hub.replacement()
    };
    // A matching, unexpired, unspent QR token auto-approves; anything else —
    // including a stranger while the QR window is open — needs the prompt.
    let allowed = if hub.trusted_mode() || has_valid_qr {
        info!("{who} paired automatically");
        Some(Answer::Allowed)
    } else {
        let prompt = crate::approval::Request {
            name: &name,
            address: c.remote_address().ip(),
            code: &code,
            replaces: replaces
                .as_ref()
                .map(|(_, name, seen)| (name.as_str(), *seen)),
        };
        crate::approval::approve(&prompt, async {
            c.closed().await;
        })
        .await
    };
    if c.close_reason().is_some() {
        info!("{who} cancelled pairing");
        return Err("pairing cancelled".into());
    }
    let evicted = replaces.as_ref().map(|(_, name, _)| name.clone());
    let replaced = replaces.map(|(cert, ..)| cert);
    // Two-phase commit: the phone compares the code and confirms before any
    // trust is persisted, so a cancel at Confirming never pins the phone.
    let outcome = match allowed {
        Some(Answer::Allowed) => {
            control
                .write(&Record::new(
                    request_id,
                    Message::PairResult {
                        id,
                        outcome: PairOutcome::Accepted,
                    },
                ))
                .await?;
            let confirmed =
                tokio::time::timeout(omamic_core::protocol::APPROVAL_WINDOW, control.read()).await;
            let confirmed = match confirmed {
                Ok(reply) => phone_confirmed(&reply, id, request_id),
                Err(_) => false,
            };
            if !confirmed {
                info!("pairing not confirmed by the phone; not saving {who}");
                let _ = control
                    .write(&Record::new(
                        request_id,
                        Message::PairResult {
                            id,
                            outcome: PairOutcome::Declined,
                        },
                    ))
                    .await;
                control.send.finish().ok();
                let _ = tokio::time::timeout(Duration::from_secs(2), control.send.stopped()).await;
                return Err("pairing not confirmed".into());
            }
            // The QR claim is spent and re-checked at commit time, right
            // before trust is saved: a token closed/expired mid-handshake
            // (or already spent by another peer) aborts without approving.
            if !qr_commit_ok(hub.trusted_mode(), has_valid_qr, token.as_deref(), ui) {
                info!("QR token no longer valid at commit; not saving {who}");
                PairOutcome::Cancelled
            } else {
                match hub.approve(&cert, &name, replaced).await {
                    Ok(()) => {
                        if has_valid_qr && let Some(evicted) = &evicted {
                            warning!(
                                "trust store full (16); QR pairing evicted oldest phone \"{evicted}\""
                            );
                        }
                        info!("paired {who}");
                        PairOutcome::Accepted
                    }
                    Err(error) => {
                        warning!("could not save approved phone \"{name}\": {error}");
                        PairOutcome::Cancelled
                    }
                }
            }
        }
        other => declined(&who, replaced, other),
    };
    control
        .write(&Record::new(
            request_id,
            Message::PairResult { id, outcome },
        ))
        .await?;
    control.send.finish()?;
    let _ = tokio::time::timeout(Duration::from_secs(2), control.send.stopped()).await;
    if outcome == PairOutcome::Accepted {
        ui.set_paired_empty(false);
        ui.set_just_paired_phone(Some(name));
        Ok(())
    } else {
        Err("pairing declined".into())
    }
}

/// Points the pairing URI and the shown endpoint at the current LAN address.
fn refresh_pairing_uri(
    ui: &crate::ui_state::UiState,
    service_name: &str,
    device_id: &str,
    port: u16,
) {
    let lan_ip = detect_lan_ipv4();
    let uri = omamic_core::pairing_uri::PairingUri {
        version: omamic_core::protocol::VERSION,
        ip: lan_ip,
        port,
        fingerprint: device_id.to_string(),
        name: service_name.to_string(),
        token: None,
    };
    if let Ok(formatted) = uri.format() {
        ui.set_pairing_info(formatted, format!("{lan_ip}:{port}"));
    }
}

fn detect_lan_ipv4() -> std::net::Ipv4Addr {
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0")
        && sock.connect("1.1.1.1:80").is_ok()
        && let Ok(std::net::SocketAddr::V4(addr)) = sock.local_addr()
        && !addr.ip().is_unspecified()
    {
        return *addr.ip();
    }
    std::net::Ipv4Addr::LOCALHOST
}

/// Whether the phone compared the code and accepted. A cancel, a timeout,
/// a closed stream or a confirm for another device all mean "not confirmed",
/// and trust is then never persisted.
fn phone_confirmed(
    reply: &std::result::Result<Record, transport::Error>,
    id: omamic_core::protocol::DeviceId,
    expected_request: u32,
) -> bool {
    // A confirm must answer this pairing stream's request, not a stale one.
    matches!(
        reply,
        Ok(Record {
            request_id,
            message:
                Message::PairConfirm {
                    id: confirm_id,
                    accepted: true,
                },
            ..
        }) if *confirm_id == id && *request_id == expected_request && *request_id != 0
    )
}

/// Whether a QR-bypass pairing may commit. The token latched at handshake
/// start is only a claim: at commit time it is spent and its result checked,
/// so a QR window closed (or a token expired/spent) mid-handshake aborts
/// before `hub.approve()` saves trust. Trusted-mode pairings and
/// human-prompt approvals carry no QR claim and always pass.
fn qr_commit_ok(
    trusted_mode: bool,
    has_valid_qr: bool,
    token: Option<&str>,
    ui: &crate::ui_state::UiState,
) -> bool {
    if trusted_mode || !has_valid_qr {
        return true;
    }
    token.is_some_and(|presented| ui.consume_qr_token(presented))
}

/// The outcome when a person did not allow the pairing. `replaced` is the
/// phone it would take the place of when every slot is in use; trust is only
/// persisted by the caller, after the phone confirms the code.
fn declined(who: &str, replaced: Option<Vec<u8>>, answer: Option<Answer>) -> PairOutcome {
    let refused = if replaced.is_some() {
        PairOutcome::Full
    } else {
        PairOutcome::Declined
    };
    match answer {
        None => {
            warning!("could not ask whether to pair {who}: no prompt can be shown");
            PairOutcome::Unavailable
        }
        Some(Answer::Unanswered) => {
            info!("nobody answered whether to pair {who}");
            refused
        }
        Some(Answer::Declined) => {
            info!("declined {who}");
            refused
        }
        // Trust is committed by the caller after the phone confirms the code.
        Some(Answer::Allowed) => PairOutcome::Accepted,
    }
}

/// Sends this computer's nonce and checks the phone's reveal against the
/// commitment it sent first. Returns (ours, the phone's).
async fn exchange_nonces(
    control: &mut Control,
    request_id: u32,
    commitment: [u8; 32],
) -> transport::Result<([u8; 32], [u8; 32])> {
    let mut nonce = [0; 32];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    control
        .write(&Record::new(request_id, Message::PairNonce { nonce }))
        .await?;
    let reveal = tokio::time::timeout(Duration::from_secs(10), control.read()).await??;
    let Message::PairReveal { nonce: phone_nonce } = reveal.message else {
        return Err("pairing reveal missing".into());
    };
    if omamic_core::session::commitment(&phone_nonce) != commitment {
        return Err("pairing commitment mismatch".into());
    }
    Ok((nonce, phone_nonce))
}

/// An audio-thread operation that no longer borrows `Ports`, so the media
/// loop can keep running while it waits.
pub type Pending<T> = std::pin::Pin<Box<dyn Future<Output = transport::Result<T>> + Send>>;

/// Run one operation on the audio thread. A timed-out request keeps its
/// permit until the audio loop consumes it, which bounds PipeWire's otherwise
/// unbounded channel to one queued command.
fn command<T: Send + 'static>(
    ports: &Ports,
    operation: impl FnOnce(oneshot::Sender<T>) -> CaptureOperation + Send + 'static,
    timeout: Duration,
) -> Pending<T> {
    let commands = ports.commands.clone();
    let slots = ports.command_slots.clone();
    Box::pin(async move {
        let (tx, rx) = oneshot::channel();
        let permit = tokio::time::timeout(Duration::from_secs(2), slots.acquire_owned()).await??;
        commands
            .send((operation(tx), permit))
            .map_err(|_| "audio loop closed")?;
        Ok(tokio::time::timeout(timeout, rx).await??)
    })
}

pub fn capture_active(ports: &Ports, active: bool) -> Pending<()> {
    let present = ports.capture.is_some();
    let applied = command(
        ports,
        move |tx| CaptureOperation::Active(active, tx),
        Duration::from_secs(2),
    );
    Box::pin(async move {
        if !present {
            return Err("capture route unavailable".into());
        }
        if !applied.await? {
            return Err("capture activation failed".into());
        }
        Ok(())
    })
}

pub fn inventory(ports: &Ports) -> Pending<Vec<Endpoint>> {
    let listed = command(ports, CaptureOperation::Inventory, Duration::from_secs(3));
    Box::pin(async move { Ok(listed.await??) })
}

pub async fn desktop_routes(ports: &mut Ports) -> DesktopRoutes {
    let endpoints = listed(inventory(ports).await, Vec::new());
    remember_label(ports, &endpoints);
    routes(ports, endpoints)
}

pub fn find_endpoint<'a>(endpoints: &'a [Endpoint], name: &str) -> Option<&'a Endpoint> {
    endpoints.iter().find(|endpoint| endpoint.name == name)
}

pub fn remember_label(ports: &mut Ports, endpoints: &[Endpoint]) {
    if let Some(endpoint) = ports
        .route
        .output()
        .and_then(|name| find_endpoint(endpoints, name))
    {
        ports.label = Some(endpoint.label.clone());
    }
}

/// A slow or failed inventory keeps `last` rather than ending the session.
pub fn listed(inventory: transport::Result<Vec<Endpoint>>, last: Vec<Endpoint>) -> Vec<Endpoint> {
    inventory.unwrap_or_else(|error| {
        warning!("output inventory failed: {error}");
        last
    })
}

/// A chosen output that is gone stays listed so the phone can name it.
pub fn routes(ports: &Ports, mut endpoints: Vec<Endpoint>) -> DesktopRoutes {
    if let Some(name) = ports.route.output()
        && find_endpoint(&endpoints, name).is_none()
        && let Some(chosen) =
            Endpoint::new(name.to_owned(), ports.label.clone().unwrap_or_default())
    {
        endpoints.truncate(omamic_core::protocol::MAX_ENDPOINTS - 1);
        endpoints.push(chosen);
    }
    DesktopRoutes {
        voice_runtime: None,
        mic_available: Some(ports.mic_available.load(Ordering::Acquire)),
        platform: crate::audio::PLATFORM.into(),
        name: computer_name(),
        endpoints,
        effective: Some(ports.route.clone()),
        resolved: ports.output(),
        revision: ports.revision,
        voice: ports.voice,
        suppression_algorithms: crate::audio::voice::available_suppression(),
    }
}

/// `None` when the audio thread could not open `route`.
pub fn open_capture(ports: &Ports, route: Route) -> Pending<Option<CaptureRoute>> {
    command(
        ports,
        move |tx| CaptureOperation::Route(route, tx),
        Duration::from_secs(3),
    )
}

pub fn install_capture(ports: &mut Ports, route: Route, next: CaptureRoute) {
    ports.capture = Some(next);
    ports.route = route;
}

#[cfg(test)]
mod confirm_tests {
    use super::phone_confirmed;
    use omamic_core::protocol::{DeviceId, Message, Record};

    fn reply(id: DeviceId, accepted: bool) -> std::result::Result<Record, super::transport::Error> {
        Ok(Record::new(1, Message::PairConfirm { id, accepted }))
    }

    fn wrong_request(accepted: bool) -> std::result::Result<Record, super::transport::Error> {
        Ok(Record::new(
            2,
            Message::PairConfirm {
                id: DeviceId([7; 16]),
                accepted,
            },
        ))
    }

    #[test]
    fn only_a_matching_accept_confirms_the_pairing() {
        let id = DeviceId([7; 16]);
        assert!(phone_confirmed(&reply(id, true), id, 1));
        // A phone that cancelled at Confirming must not get trust persisted.
        assert!(!phone_confirmed(&reply(id, false), id, 1));
        assert!(!phone_confirmed(&reply(DeviceId([8; 16]), true), id, 1));
        assert!(!phone_confirmed(&Err("connection closed".into()), id, 1));
        // A confirm for another request (or a stale one) is ignored.
        assert!(!phone_confirmed(&wrong_request(true), id, 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omamic_core::session::Trust;

    fn ports() -> transport::Result<Ports> {
        #[cfg(target_os = "linux")]
        let commands = crate::audio::CommandSender::PipeWire(pipewire::channel::channel().0);
        #[cfg(windows)]
        let commands = crate::audio::CommandSender::channel().0;
        Ok(Ports {
            mic: omamic_core::pcm::channel().0,
            mic_available: Arc::default(),
            capture: None,
            demand: rtrb::RingBuffer::new(1).1,
            wake: Wake::try_new()?,
            reset: Arc::default(),
            route: Route::Mirror { name: None },
            label: None,
            outputs: Box::leak(Box::new(tokio::sync::watch::channel(()).0)).subscribe(),
            revision: 0,
            voice: VoiceSettings::default(),
            commands,
            command_slots: Arc::new(tokio::sync::Semaphore::new(1)),
            trusted: false,
            ui: crate::ui_state::UiState::new(true),
        })
    }

    fn id() -> (Vec<u8>, Vec<u8>) {
        let identity = rcgen::generate_simple_self_signed(vec!["omamic.local".into()]).unwrap();
        (
            identity.cert.der().to_vec(),
            identity.signing_key.serialize_der(),
        )
    }

    #[test]
    fn qr_token_closed_mid_handshake_blocks_the_commit() {
        let ui = crate::ui_state::UiState::new(true);
        let token = ui.activate_qr_pairing().expect("rng works");
        // Latched valid at handshake start, but the QR window closes while
        // the handshake is still in flight: the commit-time spend fails, so
        // `pair` must abort (PairOutcome::Cancelled) before hub.approve().
        assert!(ui.matches_qr_token(&token));
        ui.deactivate_qr_pairing();
        assert!(!qr_commit_ok(false, true, Some(&token), &ui));
        // Trusted mode carries no QR claim: the token is irrelevant there.
        assert!(qr_commit_ok(true, true, Some(&token), &ui));
        // The human-prompt path has no QR claim to spend either.
        assert!(qr_commit_ok(false, false, Some(&token), &ui));
        // A live token commits exactly once.
        let live = ui.activate_qr_pairing().expect("rng works");
        assert!(qr_commit_ok(false, true, Some(&live), &ui));
        assert!(!qr_commit_ok(false, true, Some(&live), &ui), "single use");
    }

    #[tokio::test]
    async fn an_unknown_certificate_is_refused_and_a_paired_one_is_served() -> transport::Result<()>
    {
        let (cert, key) = id();
        let (phone, phone_key) = id();
        let (stranger, stranger_key) = id();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let paired = Trust::default()
            .approve(&phone, "Phone", now, None)
            .map_err(|_| "approve")?;
        let hub = Hub::new(
            Arc::new(std::sync::Mutex::new(Identity {
                registry_version: 1,
                certificate: cert.clone(),
                private_key: key.clone(),
                trust: paired,
                bind: "127.0.0.1:0".parse()?,
            })),
            PathBuf::from("never-written"),
            false,
        );
        let ports = Arc::new(tokio::sync::Mutex::new(ports()?));
        let server = transport::server_endpoint(
            transport::server(cert.clone(), key)?,
            "127.0.0.1:0".parse()?,
        )?;
        let address = server.local_addr()?;
        let listener = tokio::spawn(async move {
            while let Some(incoming) = server.accept().await {
                let (hub, ports) = (hub.clone(), ports.clone());
                tokio::spawn(async move {
                    if let Ok(c) = incoming.await {
                        let _ = serve_connection(&c, &hub, &ports).await;
                    }
                });
            }
        });
        let first_reply = |certificate: Vec<u8>, key: Vec<u8>| {
            let desktop = cert.clone();
            async move {
                let mut client = transport::client_endpoint("127.0.0.1:0".parse()?)?;
                client.set_default_client_config(transport::client(desktop, certificate, key)?);
                let connection = client.connect(address, "omamic.local")?.await?;
                let mut control = Control::new(connection.open_bi().await?);
                control.write(&Record::new(1, Message::GetState {})).await?;
                let reply = tokio::time::timeout(Duration::from_secs(5), control.read()).await??;
                Ok::<_, transport::Error>(reply.message)
            }
        };
        assert!(matches!(
            first_reply(stranger, stranger_key).await?,
            Message::Error {
                code: Code::Unauthorized
            }
        ));
        assert!(matches!(
            first_reply(phone, phone_key).await?,
            Message::Status { .. }
        ));
        listener.abort();
        Ok(())
    }

    #[test]
    fn failure_callback_reports_errors_and_panics_but_not_success() {
        let called = Arc::new(AtomicBool::new(false));
        {
            let mut callback = FailureCallback::new(|| called.store(true, Ordering::Release));
            callback.disarm();
        }
        assert!(!called.load(Ordering::Acquire));
        {
            let called = called.clone();
            let _callback = FailureCallback::new(move || called.store(true, Ordering::Release));
        }
        assert!(called.load(Ordering::Acquire));

        called.store(false, Ordering::Release);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let called = called.clone();
            let _callback = FailureCallback::new(move || called.store(true, Ordering::Release));
            panic!("injected engine panic");
        }));
        assert!(result.is_err());
        assert!(called.load(Ordering::Acquire));
    }
}
