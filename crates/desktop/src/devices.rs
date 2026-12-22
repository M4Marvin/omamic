use crate::coordinator::CoordinatorHandle;
use crate::identity;
use crate::log::warning;
use crate::persistence::DesktopStore;
use crate::ui_state::UiState;
use omamic_state::trust::{SavedPeer as StateSavedPeer, TrustStore};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::{self, BufRead, Write};
#[cfg(target_os = "linux")]
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub const STATUS_PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DaemonStatus {
    pub v: u32,
    pub running: bool,
    pub state: String,
    pub mic_live: bool,
    pub mic_muted: bool,
    pub pc_listening: bool,
    pub rtt_ms: Option<u32>,
    pub drops: u64,
    pub overruns: u64,
    pub underruns: u64,
    pub peer: Option<String>,
    pub endpoint: Option<String>,
    pub audio_state: String,
    pub skew_ppm: f64,
    pub version: String,
}

impl DaemonStatus {
    pub fn offline() -> Self {
        Self {
            v: STATUS_PROTOCOL_VERSION,
            running: false,
            state: "offline".to_owned(),
            mic_live: false,
            mic_muted: false,
            pc_listening: false,
            rtt_ms: None,
            drops: 0,
            overruns: 0,
            underruns: 0,
            peer: None,
            endpoint: None,
            audio_state: "offline".to_owned(),
            skew_ppm: 0.0,
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    pub fn from_ui(ui: &UiState) -> Self {
        let t = ui.status_telemetry();
        let mic_active = ui.mic_active();
        let state = if t.mic_live && t.pc_listening {
            "duplex"
        } else if mic_active && t.muted {
            "mic_muted"
        } else if t.mic_live {
            "mic_live"
        } else if t.pc_listening {
            "pc_listening"
        } else {
            "idle"
        };
        Self {
            v: STATUS_PROTOCOL_VERSION,
            running: true,
            state: state.to_owned(),
            mic_live: t.mic_live,
            mic_muted: t.muted,
            pc_listening: t.pc_listening,
            rtt_ms: t.rtt_ms,
            drops: t.drops,
            overruns: t.overruns,
            underruns: t.underruns,
            peer: t.connected_phone,
            endpoint: t.active_endpoint,
            audio_state: t.audio_state,
            skew_ppm: t.skew_ppm,
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DaemonInfoResponse {
    pub version: String,
    pub audio_state: String,
    pub ranked_ips: Vec<String>,
    pub excluded_ifaces: Vec<String>,
    pub mic_available: bool,
    pub active_endpoint: Option<String>,
}

#[derive(Clone)]
pub struct ControlSignals {
    pub ui: Arc<UiState>,
    pub stop_tx: watch::Sender<bool>,
    pub reload_tx: watch::Sender<u64>,
}

#[derive(Serialize, Deserialize)]
enum Request {
    Devices,
    Forget(String),
    ForgetAll,
    Status,
    Watch,
    PairStart,
    PairStop,
    Stop,
    Reload,
    DaemonInfo,
}

#[derive(Serialize, Deserialize)]
enum Response {
    Devices(Vec<Device>),
    Forgot(String),
    ForgotAll(Vec<String>),
    Status(DaemonStatus),
    PairInfo {
        uri: Option<String>,
        endpoint: Option<String>,
        verification_code: Option<String>,
        connected_phone: Option<String>,
    },
    DaemonInfo {
        version: String,
        audio_state: String,
        ranked_ips: Vec<String>,
        excluded_ifaces: Vec<String>,
        mic_available: bool,
        active_endpoint: Option<String>,
    },
    Ok,
    Error(String),
}

#[derive(Serialize, Deserialize)]
struct Device {
    id: String,
    name: String,
    last_seen: u64,
}

fn phone_id(cert: &[u8]) -> String {
    omamic_core::session::fingerprint(cert).to_string()[..8].to_owned()
}

impl From<&StateSavedPeer> for Device {
    fn from(phone: &StateSavedPeer) -> Self {
        Self {
            id: phone_id(phone.certificate().as_bytes()),
            name: phone.name().to_string(),
            last_seen: phone.last_seen().0,
        }
    }
}

fn find_state<'a>(
    trust: &'a TrustStore,
    query: &str,
) -> std::result::Result<&'a StateSavedPeer, String> {
    let matches: Vec<_> = trust
        .phones()
        .iter()
        .filter(|phone| phone.name().as_str() == query || Device::from(*phone).id == query)
        .collect();
    match matches.as_slice() {
        [] => Err(format!("no paired phone matches \u{201c}{query}\u{201d}")),
        [phone] => Ok(phone),
        _ => Err("several phones have that name; use the ID from 'omamic devices'".into()),
    }
}

fn last_used(seconds: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    match now.saturating_sub(seconds) / 86_400 {
        _ if seconds == 0 => "unknown".into(),
        0 => "today".into(),
        1 => "yesterday".into(),
        days => format!("{days} days ago"),
    }
}

pub fn list() -> Result<()> {
    let devices = match ask(&Request::Devices)? {
        Some(Response::Devices(devices)) => devices,
        Some(Response::Error(error)) => return Err(error.into()),
        Some(_) => return Err("unexpected reply from omamic".into()),
        None => saved()?.phones().iter().map(Device::from).collect(),
    };
    if devices.is_empty() {
        println!("No phones are paired.");
    }
    for device in devices {
        println!(
            "{}  {}  (last used {})",
            device.id,
            device.name,
            last_used(device.last_seen)
        );
    }
    Ok(())
}

pub fn forget(query: &str) -> Result<()> {
    let name = match ask(&Request::Forget(query.into()))? {
        Some(Response::Forgot(name)) => name,
        Some(Response::Error(error)) => return Err(error.into()),
        Some(_) => return Err("unexpected reply from omamic".into()),
        None => forget_saved(query)?,
    };
    println!("Forgot \u{201c}{name}\u{201d}. It must pair again to connect.");
    Ok(())
}

pub fn forget_all() -> Result<()> {
    let names = match ask(&Request::ForgetAll)? {
        Some(Response::ForgotAll(names)) => names,
        Some(Response::Error(error)) => return Err(error.into()),
        Some(_) => return Err("unexpected reply from omamic".into()),
        None => forget_all_saved()?,
    };
    match names.as_slice() {
        [] => println!("No phones are paired."),
        [name] => println!("Forgot \u{201c}{name}\u{201d}. It must pair again to connect."),
        _ => println!(
            "Forgot {} phones. They must pair again to connect.",
            names.len()
        ),
    }
    Ok(())
}

fn print_status_human(status: &DaemonStatus) {
    if !status.running {
        println!("omamic is offline (v{})", status.version);
        return;
    }
    let peer = status.peer.as_deref().unwrap_or("none");
    let endpoint = status.endpoint.as_deref().unwrap_or("none");
    let rtt = status
        .rtt_ms
        .map_or_else(|| "-".to_owned(), |ms| format!("{ms}ms"));
    println!(
        "state={} running={} peer={} endpoint={} rtt={} audio={} drops={} overruns={} underruns={} skew_ppm={:.1} v={}",
        status.state,
        status.running,
        peer,
        endpoint,
        rtt,
        status.audio_state,
        status.drops,
        status.overruns,
        status.underruns,
        status.skew_ppm,
        status.version
    );
}

fn emit_watch_status(status: &DaemonStatus, out: &mut impl Write) -> Result<()> {
    writeln!(out, "{}", serde_json::to_string(status)?)?;
    out.flush()?;
    Ok(())
}

pub fn status(json: bool, watch: bool) -> Result<()> {
    if watch {
        let mut stdout = io::stdout();
        let Some(stream) = connect_with_timeout(None)? else {
            let offline = DaemonStatus::offline();
            emit_watch_status(&offline, &mut stdout)?;
            return Ok(());
        };
        let mut writer = &stream;
        writer.write_all(&serde_json::to_vec(&Request::Watch)?)?;
        writer.write_all(b"\n")?;
        writer.flush()?;
        let reader = io::BufReader::new(&stream);
        for line in reader.lines() {
            let line = match line {
                Ok(line) => line,
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => break,
                Err(error) => return Err(error.into()),
            };
            if line.trim().is_empty() {
                continue;
            }
            let parsed: DaemonStatus = serde_json::from_str(&line)?;
            emit_watch_status(&parsed, &mut stdout)?;
        }
        return Ok(());
    }

    let status = match ask(&Request::Status)? {
        Some(Response::Status(status)) => status,
        Some(Response::Error(error)) => return Err(error.into()),
        Some(_) => return Err("unexpected reply from omamic".into()),
        None => DaemonStatus::offline(),
    };
    if json {
        println!("{}", serde_json::to_string(&status)?);
    } else {
        print_status_human(&status);
    }
    Ok(())
}

pub fn stop() -> Result<()> {
    match ask(&Request::Stop)? {
        Some(Response::Ok) => {
            println!("Requested graceful stop.");
            Ok(())
        }
        Some(Response::Error(error)) => Err(error.into()),
        Some(_) => Err("unexpected reply from omamic".into()),
        None => {
            println!("omamic is not running.");
            Ok(())
        }
    }
}

pub fn reload() -> Result<()> {
    match ask(&Request::Reload)? {
        Some(Response::Ok) => {
            println!("Requested reload of network, mDNS, and audio state.");
            Ok(())
        }
        Some(Response::Error(error)) => Err(error.into()),
        Some(_) => Err("unexpected reply from omamic".into()),
        None => Err("omamic is not running".into()),
    }
}

#[allow(dead_code)]
pub fn query_daemon_info() -> Option<DaemonInfoResponse> {
    match ask(&Request::DaemonInfo).ok()?? {
        Response::DaemonInfo {
            version,
            audio_state,
            ranked_ips,
            excluded_ifaces,
            mic_available,
            active_endpoint,
        } => Some(DaemonInfoResponse {
            version,
            audio_state,
            ranked_ips,
            excluded_ifaces,
            mic_available,
            active_endpoint,
        }),
        _ => None,
    }
}

/// Renders a QR code as UTF-8 Unicode half-blocks (`▀`, `▄`, `█`, ` `) with a quiet zone.
pub fn render_qr_utf8(payload: &str) -> Result<String> {
    let code =
        qrcode::QrCode::new(payload.as_bytes()).map_err(|e| format!("QR encode failed: {e}"))?;
    let width = code.width();
    let quiet = 2usize;
    let total = width + quiet * 2;
    let is_dark = |x: usize, y: usize| -> bool {
        if x < quiet || y < quiet || x >= width + quiet || y >= width + quiet {
            return false;
        }
        code[(x - quiet, y - quiet)] == qrcode::Color::Dark
    };
    let mut out = String::new();
    let mut y = 0usize;
    while y < total {
        for x in 0..total {
            let top = is_dark(x, y);
            let bottom = y + 1 < total && is_dark(x, y + 1);
            // Invert so light modules/quiet zone render bright on dark terminals.
            let ch = match (top, bottom) {
                (true, true) => ' ',
                (true, false) => '▄',
                (false, true) => '▀',
                (false, false) => '█',
            };
            out.push(ch);
        }
        out.push('\n');
        y += 2;
    }
    Ok(out)
}

#[cfg(target_os = "linux")]
mod sigint {
    use std::sync::atomic::{AtomicBool, Ordering};

    static INTERRUPTED: AtomicBool = AtomicBool::new(false);

    extern "C" fn handler(_sig: libc::c_int) {
        INTERRUPTED.store(true, Ordering::Release);
    }

    pub struct Guard {
        previous: libc::sighandler_t,
    }

    impl Guard {
        pub fn install() -> Self {
            INTERRUPTED.store(false, Ordering::Release);
            // SAFETY: `handler` is async-signal-safe (single atomic store) and `SIGINT` is a valid signal number.
            let previous = unsafe { libc::signal(libc::SIGINT, handler as *const () as usize) };
            Self { previous }
        }

        pub fn interrupted(&self) -> bool {
            INTERRUPTED.load(Ordering::Acquire)
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            // SAFETY: Restores the signal disposition previously returned by `libc::signal`.
            unsafe { libc::signal(libc::SIGINT, self.previous) };
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod sigint {
    pub struct Guard;

    impl Guard {
        pub fn install() -> Self {
            Self
        }

        pub fn interrupted(&self) -> bool {
            false
        }
    }
}

struct PairStopGuard {
    active: bool,
}

impl Drop for PairStopGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = ask(&Request::PairStop);
        }
    }
}

pub fn pair(timeout_secs: u64) -> Result<()> {
    let initial_ids: BTreeSet<String> = match ask(&Request::Devices)? {
        Some(Response::Devices(devices)) => devices.into_iter().map(|d| d.id).collect(),
        Some(Response::Error(error)) => return Err(error.into()),
        Some(_) => return Err("unexpected reply from omamic".into()),
        None => return Err("omamic is not running; start it first".into()),
    };

    let (uri, endpoint, verification_code, initial_phone) = match ask(&Request::PairStart)? {
        Some(Response::PairInfo {
            uri,
            endpoint,
            verification_code,
            connected_phone,
        }) => (uri, endpoint, verification_code, connected_phone),
        Some(Response::Error(error)) => return Err(error.into()),
        Some(_) => return Err("unexpected reply from omamic".into()),
        None => return Err("omamic is not running; start it first".into()),
    };
    let mut guard = PairStopGuard { active: true };

    if let Some(uri_text) = uri.as_deref() {
        let rendered = render_qr_utf8(uri_text)?;
        print!("{rendered}");
        println!("Pairing URI: {uri_text}");
    } else {
        println!("Pairing mode active (no IPv4 pairing URI available).");
    }
    if let Some(ep) = endpoint.as_deref() {
        println!("Endpoint: {ep}");
    }
    if let Some(code) = verification_code.as_deref() {
        println!("Verification code: {code}");
    } else {
        println!("Verification code: shown on approval prompt once phone connects");
    }
    println!("Waiting up to {timeout_secs}s for a phone to pair (Ctrl+C to cancel)...");
    let _ = io::stdout().flush();

    let sigint = sigint::Guard::install();
    let deadline = pair_deadline(Instant::now(), timeout_secs)?;
    while Instant::now() < deadline {
        if sigint.interrupted() {
            println!("Pairing cancelled.");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
        if let Ok(Some(Response::Devices(devices))) = ask(&Request::Devices)
            && let Some(new_phone) = devices.iter().find(|d| !initial_ids.contains(&d.id))
        {
            println!(
                "Paired \u{201c}{}\u{201d} ({}).",
                new_phone.name, new_phone.id
            );
            guard.active = true;
            return Ok(());
        }
        if let Ok(Some(Response::Status(st))) = ask(&Request::Status)
            && st.peer.is_some()
            && st.peer != initial_phone
            && let Some(name) = st.peer
        {
            println!("Connected to \u{201c}{name}\u{201d}.");
            return Ok(());
        }
    }

    Err("timed out waiting for a phone to pair".into())
}

fn pair_deadline(now: Instant, timeout_secs: u64) -> Result<Instant> {
    now.checked_add(Duration::from_secs(timeout_secs))
        .ok_or_else(|| "pairing timeout is too large".into())
}

#[cfg(any(target_os = "linux", windows))]
pub fn daemon_running() -> bool {
    connect().is_ok_and(|stream| stream.is_some())
}

fn saved_at(dir: &std::path::Path) -> Result<TrustStore> {
    DesktopStore::open(dir.to_path_buf())
        .load_trust()
        .map_err(|error| -> Box<dyn std::error::Error> { error.into() })
}

fn saved() -> Result<TrustStore> {
    saved_at(&identity::directory()?)
}

fn forget_saved(query: &str) -> Result<String> {
    forget_saved_at(&identity::directory()?, query)
}

fn forget_saved_at(dir: &std::path::Path, query: &str) -> Result<String> {
    change_saved_at(dir, |trust| {
        let phone = find_state(trust, query)
            .map_err(|error| -> Box<dyn std::error::Error> { error.into() })?;
        let (certificate, name) = (phone.certificate().clone(), phone.name().to_string());
        *trust = trust.forget(&certificate);
        Ok(name)
    })
}

fn forget_all_saved() -> Result<Vec<String>> {
    forget_all_saved_at(&identity::directory()?)
}

fn forget_all_saved_at(dir: &std::path::Path) -> Result<Vec<String>> {
    change_saved_at(dir, |trust| {
        let names: Vec<String> = trust
            .phones()
            .iter()
            .map(|phone| phone.name().to_string())
            .collect();
        *trust = trust.forget_all();
        Ok(names)
    })
}

fn change_saved_at<T>(
    directory: &std::path::Path,
    change: impl FnOnce(&mut TrustStore) -> Result<T>,
) -> Result<T> {
    crate::platform::create_directory(directory)?;
    let _lock = identity::agent_lock(directory)?.ok_or("omamic is starting; try again shortly")?;
    let store = DesktopStore::open(directory.to_path_buf());
    let mut trust = store
        .load_trust()
        .map_err(|error| -> Box<dyn std::error::Error> { error.into() })?;
    let changed = change(&mut trust)?;
    store
        .write_trust(&trust)
        .map_err(|error| -> Box<dyn std::error::Error> { Box::new(error) })?;
    Ok(changed)
}

fn ask(request: &Request) -> Result<Option<Response>> {
    let Some(stream) = connect()? else {
        return Ok(None);
    };
    let mut writer = &stream;
    writer.write_all(&serde_json::to_vec(request)?)?;
    writer.write_all(b"\n")?;
    let mut line = String::new();
    io::BufReader::new(&stream).read_line(&mut line)?;
    Ok(Some(serde_json::from_str(&line)?))
}

async fn stream_watch<W: AsyncWrite + Unpin>(
    mut writer: W,
    signals: &ControlSignals,
) -> io::Result<()> {
    let mut changes = signals.ui.subscribe_changes();
    let mut shutdown = signals.stop_tx.subscribe();

    let write_status = |status: &DaemonStatus| -> io::Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec(status).map_err(io::Error::other)?;
        bytes.push(b'\n');
        Ok(bytes)
    };

    let initial = write_status(&DaemonStatus::from_ui(&signals.ui))?;
    writer.write_all(&initial).await?;
    writer.flush().await?;

    loop {
        if *shutdown.borrow() {
            break;
        }
        tokio::select! {
            changed = changes.changed() => {
                if changed.is_err() {
                    break;
                }
                let frame = write_status(&DaemonStatus::from_ui(&signals.ui))?;
                if writer.write_all(&frame).await.is_err() {
                    break;
                }
                if writer.flush().await.is_err() {
                    break;
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
    }
    Ok(())
}

fn daemon_info_response(ui: &UiState) -> Response {
    let report = crate::network_ranker::system_interface_report();
    let telemetry = ui.status_telemetry();
    Response::DaemonInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        audio_state: telemetry.audio_state,
        ranked_ips: report
            .ranked
            .into_iter()
            .map(|entry| entry.info.ipv4.to_string())
            .collect(),
        excluded_ifaces: report
            .excluded
            .into_iter()
            .map(|entry| entry.name)
            .collect(),
        mic_available: telemetry.mic_available,
        active_endpoint: telemetry.active_endpoint,
    }
}

async fn handle_coordinator<S: AsyncRead + AsyncWrite>(
    stream: S,
    coordinator: &CoordinatorHandle,
    signals: &ControlSignals,
) -> io::Result<()> {
    let (reader, mut writer) = tokio::io::split(stream);
    let mut line = String::new();
    let read_res = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::io::BufReader::new(reader.take(4096)).read_line(&mut line),
    )
    .await;
    match read_res {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => return Err(error),
        Err(_) => return Ok(()),
    }
    let request: std::result::Result<Request, _> = serde_json::from_str(&line);
    if matches!(request, Ok(Request::Watch)) {
        return stream_watch(writer, signals).await;
    }
    let handle_future = async {
        let response = match request {
            Ok(Request::Devices) => match coordinator.list_trusted().await {
                Ok(peers) => Response::Devices(peers.iter().map(Device::from).collect()),
                Err(error) => Response::Error(error),
            },
            Ok(Request::Forget(query)) => match coordinator.forget_peer(&query).await {
                Ok(name) => Response::Forgot(name),
                Err(error) => Response::Error(error),
            },
            Ok(Request::ForgetAll) => match coordinator.forget_all().await {
                Ok(names) => Response::ForgotAll(names),
                Err(error) => Response::Error(error),
            },
            Ok(Request::Status) => Response::Status(DaemonStatus::from_ui(&signals.ui)),
            Ok(Request::Watch) => unreachable!("Watch handled above"),
            Ok(Request::PairStart) => match coordinator.pair_start().await {
                Ok(info) => Response::PairInfo {
                    uri: info.uri,
                    endpoint: info.endpoint,
                    verification_code: info.verification_code,
                    connected_phone: info.connected_phone,
                },
                Err(error) => Response::Error(error),
            },
            Ok(Request::PairStop) => {
                let _ = coordinator.pair_stop();
                Response::Ok
            }
            Ok(Request::Stop) => {
                signals.ui.request_stop();
                let _ = signals.stop_tx.send(true);
                Response::Ok
            }
            Ok(Request::Reload) => {
                signals.ui.request_reload();
                signals
                    .reload_tx
                    .send_modify(|seq| *seq = seq.wrapping_add(1));
                Response::Ok
            }
            Ok(Request::DaemonInfo) => daemon_info_response(&signals.ui),
            Err(_) => Response::Error("invalid request".into()),
        };
        let mut bytes = serde_json::to_vec(&response).map_err(io::Error::other)?;
        bytes.push(b'\n');
        writer.write_all(&bytes).await?;
        writer.shutdown().await
    };
    tokio::time::timeout(Duration::from_secs(5), handle_future)
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "control IPC request timed out"))?
}

fn spawn_handler_coordinator<S: AsyncRead + AsyncWrite + Send + 'static>(
    stream: S,
    coordinator: &CoordinatorHandle,
    signals: &ControlSignals,
) {
    let coordinator = coordinator.clone();
    let signals = signals.clone();
    tokio::spawn(async move {
        let _ = handle_coordinator(stream, &coordinator, &signals).await;
    });
}

#[cfg(target_os = "linux")]
pub(crate) fn socket_path() -> Result<std::path::PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from);
    Ok(match runtime {
        Some(directory) => directory.join("omamic"),
        None => identity::directory()?,
    }
    .join("omamic.sock"))
}

#[cfg(target_os = "linux")]
fn connect() -> Result<Option<std::os::unix::net::UnixStream>> {
    connect_with_timeout(Some(Duration::from_secs(10)))
}

#[cfg(target_os = "linux")]
fn connect_with_timeout(
    read_timeout: Option<Duration>,
) -> Result<Option<std::os::unix::net::UnixStream>> {
    match std::os::unix::net::UnixStream::connect(socket_path()?) {
        Ok(stream) => {
            stream.set_read_timeout(read_timeout)?;
            Ok(Some(stream))
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(target_os = "linux")]
pub async fn serve(coordinator: CoordinatorHandle, signals: ControlSignals) -> Result<()> {
    let path = socket_path()?;
    serve_coordinator_at(path, coordinator, signals).await
}

#[cfg(target_os = "linux")]
async fn serve_coordinator_at(
    path: std::path::PathBuf,
    coordinator: CoordinatorHandle,
    signals: ControlSignals,
) -> Result<()> {
    crate::platform::create_directory(path.parent().ok_or("socket directory")?)?;
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600))?;
    // SAFETY: getuid has no preconditions and cannot fail.
    let user = unsafe { libc::getuid() };
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                warning!("devices socket: {error}");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                continue;
            }
        };
        if stream.peer_cred().is_ok_and(|peer| peer.uid() == user) {
            spawn_handler_coordinator(stream, &coordinator, &signals);
        }
    }
}

#[cfg(windows)]
struct User {
    token: Vec<usize>,
    sid: String,
}

#[cfg(windows)]
impl User {
    fn current() -> io::Result<Self> {
        use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
        use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
        use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TokenUser};
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        let mut handle = std::ptr::null_mut();
        // SAFETY: GetCurrentProcess has no preconditions; its pseudo handle needs no closing.
        let process = unsafe { GetCurrentProcess() };
        // SAFETY: `handle` is a valid out pointer.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut handle) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut length = 0;
        // SAFETY: a null buffer of length 0 only queries the required length.
        unsafe { GetTokenInformation(handle, TokenUser, std::ptr::null_mut(), 0, &mut length) };
        let mut token = vec![0usize; (length as usize).div_ceil(size_of::<usize>())];
        // SAFETY: `token` holds at least `length` writable bytes.
        let filled = unsafe {
            GetTokenInformation(
                handle,
                TokenUser,
                token.as_mut_ptr().cast(),
                length,
                &mut length,
            )
        };
        let error = io::Error::last_os_error();
        // SAFETY: `handle` came from OpenProcessToken and is closed once.
        unsafe { CloseHandle(handle) };
        if filled == 0 {
            return Err(error);
        }
        let mut user = Self {
            token,
            sid: String::new(),
        };
        let mut text = std::ptr::null_mut();
        // SAFETY: `psid` points into `user.token`; the string is freed below.
        if unsafe { ConvertSidToStringSidW(user.psid(), &mut text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let wide = windows::core::PCWSTR(text);
        // SAFETY: ConvertSidToStringSidW returned a NUL-terminated string.
        user.sid = String::from_utf16_lossy(unsafe { wide.as_wide() });
        // SAFETY: the string was allocated with LocalAlloc and is freed once here.
        unsafe { LocalFree(text.cast()) };
        Ok(user)
    }

    fn psid(&self) -> windows_sys::Win32::Security::PSID {
        // SAFETY: `token` holds the TOKEN_USER that GetTokenInformation wrote.
        unsafe {
            (*self
                .token
                .as_ptr()
                .cast::<windows_sys::Win32::Security::TOKEN_USER>())
            .User
            .Sid
        }
    }

    fn pipe(&self) -> String {
        format!(r"\\.\pipe\omamic-{}", self.sid)
    }

    fn owns(&self, handle: std::os::windows::io::RawHandle) -> io::Result<bool> {
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
        use windows_sys::Win32::Security::{EqualSid, OWNER_SECURITY_INFORMATION};
        let (mut owner, mut descriptor) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: `handle` is open and the out pointers are valid locals.
        let status = unsafe {
            GetSecurityInfo(
                handle,
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut descriptor,
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        // SAFETY: `owner` points into `descriptor`, which is still allocated.
        let equal = unsafe { EqualSid(owner, self.psid()) } != 0;
        // SAFETY: `descriptor` came from GetSecurityInfo and is freed once,
        // after the last use of `owner`.
        unsafe { LocalFree(descriptor) };
        Ok(equal)
    }
}

#[cfg(windows)]
fn connect_with_timeout(_read_timeout: Option<Duration>) -> Result<Option<std::fs::File>> {
    connect()
}

#[cfg(windows)]
fn connect() -> Result<Option<std::fs::File>> {
    use std::os::windows::io::AsRawHandle;
    let user = User::current()?;
    let pipe = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(user.pipe())
    {
        Ok(pipe) => pipe,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if !user.owns(pipe.as_raw_handle())? {
        return Err("the omamic pipe belongs to another account".into());
    }
    Ok(Some(pipe))
}

#[cfg(windows)]
struct Descriptor(windows_sys::Win32::Security::PSECURITY_DESCRIPTOR);

// SAFETY: the descriptor is LocalAlloc'd memory that is only read after creation.
#[cfg(windows)]
unsafe impl Send for Descriptor {}
// SAFETY: as above; nothing mutates the descriptor once built.
#[cfg(windows)]
unsafe impl Sync for Descriptor {}

#[cfg(windows)]
impl Descriptor {
    fn private_to(user: &User) -> io::Result<Self> {
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        let sddl: Vec<u16> = format!("O:{0}D:P(A;;GA;;;{0})", user.sid)
            .encode_utf16()
            .chain([0])
            .collect();
        let mut descriptor = std::ptr::null_mut();
        // SAFETY: `sddl` is NUL-terminated and `descriptor` is a valid out pointer.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if converted == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(descriptor))
    }

    fn create(
        &self,
        name: &str,
        first: bool,
    ) -> io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
        use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0,
            bInheritHandle: 0,
        };
        // SAFETY: `attributes` and the descriptor it points to outlive the call.
        unsafe {
            tokio::net::windows::named_pipe::ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(name, (&raw mut attributes).cast())
        }
    }
}

#[cfg(windows)]
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { windows_sys::Win32::Foundation::LocalFree(self.0) };
    }
}

#[cfg(windows)]
pub async fn serve(coordinator: CoordinatorHandle, signals: ControlSignals) -> Result<()> {
    let user = User::current()?;
    let descriptor = Descriptor::private_to(&user)?;
    let name = user.pipe();
    let mut server = descriptor.create(&name, true)?;
    loop {
        let connected = server.connect().await;
        let next = descriptor.create(&name, false)?;
        let client = std::mem::replace(&mut server, next);
        match connected {
            Ok(()) => spawn_handler_coordinator(client, &coordinator, &signals),
            Err(error) => {
                warning!("devices pipe: {error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle;

    #[tokio::test]
    async fn pipe_belongs_to_the_user_who_created_it() {
        let user = User::current().unwrap();
        assert!(user.sid.starts_with("S-1-"));
        let name = format!(r"\\.\pipe\omamic-test-{}", std::process::id());
        let _server = Descriptor::private_to(&user)
            .unwrap()
            .create(&name, true)
            .unwrap();
        let client = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&name)
            .unwrap();
        assert!(user.owns(client.as_raw_handle()).unwrap());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::coordinator::test_support::FakeRuntime;
    use crate::coordinator::{CoordinatorRuntime, spawn as spawn_coordinator};
    use crate::persistence::PersistenceHandle;
    use crate::ui_state::UiState;
    use omamic_state::desktop::DesktopConfig;
    use omamic_state::types::{
        CertDer, DisplayName, EndpointList, EndpointText, PlatformText, Suppression,
        SuppressionList, UnixSecs, VoiceRuntime,
    };
    #[cfg(target_os = "linux")]
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn scratch(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "omamic-devices-{name}-{}-{stamp}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn identity() -> (Vec<u8>, Vec<u8>) {
        let generated =
            rcgen::generate_simple_self_signed(vec!["omamic.local".to_string()]).expect("identity");
        (
            generated.cert.der().to_vec(),
            generated.signing_key.serialize_der(),
        )
    }

    fn peer(name: &str) -> StateSavedPeer {
        let (cert, _key) = identity();
        StateSavedPeer::new(
            CertDer::new(cert).expect("peer cert"),
            DisplayName::new(name).expect("peer name"),
            UnixSecs(1000),
        )
    }

    fn test_coordinator(
        dir: &std::path::Path,
        phones: Vec<StateSavedPeer>,
    ) -> (CoordinatorHandle, tokio::task::JoinHandle<()>, Arc<UiState>) {
        let (cert, _key) = identity();
        let config = DesktopConfig {
            desktop_cert: CertDer::new(cert).expect("desktop cert"),
            trusted_mode: false,
            mic_available: true,
            voice_runtime: VoiceRuntime::Off,
            platform: PlatformText::new("Linux").expect("platform"),
            name: EndpointText::new("Test PC").expect("name"),
            endpoints: EndpointList::new(Vec::new()).expect("endpoints"),
            suppression_algorithms: SuppressionList::new(vec![Suppression::None])
                .expect("suppression list"),
            persisted: Default::default(),
        };
        let trust = TrustStore::from_persisted(phones).expect("trust store");
        let runtime: Arc<dyn CoordinatorRuntime> = FakeRuntime::new(true, true);
        let ui = UiState::new(true);
        let (handle, task) = spawn_coordinator(
            config,
            trust,
            ui.clone(),
            |tx| PersistenceHandle::spawn(DesktopStore::open(dir.to_path_buf()), tx),
            runtime,
        );
        (handle, task, ui)
    }

    fn test_signals(
        ui: Arc<UiState>,
    ) -> (ControlSignals, watch::Receiver<bool>, watch::Receiver<u64>) {
        let (stop_tx, stop_rx) = watch::channel(false);
        let (reload_tx, reload_rx) = watch::channel(0u64);
        (
            ControlSignals {
                ui,
                stop_tx,
                reload_tx,
            },
            stop_rx,
            reload_rx,
        )
    }

    async fn ask_at(path: &std::path::Path, request: &Request) -> Response {
        let mut stream = tokio::net::UnixStream::connect(path)
            .await
            .expect("connect");
        stream
            .write_all(&serde_json::to_vec(request).expect("request json"))
            .await
            .expect("write request");
        stream.write_all(b"\n").await.expect("write newline");
        let mut line = String::new();
        tokio::time::timeout(
            Duration::from_secs(10),
            tokio::io::BufReader::new(&mut stream).read_line(&mut line),
        )
        .await
        .expect("response in time")
        .expect("read response");
        serde_json::from_str(&line).expect("response json")
    }

    #[tokio::test]
    async fn serve_with_coordinator_over_unix_socket_handles_devices_forget_and_forget_all() {
        let dir = scratch("coord");
        let phone_a = peer("Phone");
        let phone_b = peer("Phone");
        let tablet = peer("Tablet");
        let phone_a_id = Device::from(&phone_a).id;
        let phone_b_id = Device::from(&phone_b).id;
        let (handle, task, ui) = test_coordinator(&dir, vec![phone_a, phone_b, tablet]);
        let (signals, _stop_rx, _reload_rx) = test_signals(ui);
        let socket = dir.join("omamic.sock");
        let serve_task = tokio::spawn({
            let socket = socket.clone();
            let handle = handle.clone();
            async move {
                let _ = serve_coordinator_at(socket, handle, signals).await;
            }
        });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if tokio::net::UnixStream::connect(&socket).await.is_ok() {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "devices socket never started listening"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        match ask_at(&socket, &Request::Devices).await {
            Response::Devices(devices) => {
                assert_eq!(devices.len(), 3);
                let mut names: Vec<&str> =
                    devices.iter().map(|device| device.name.as_str()).collect();
                names.sort_unstable();
                assert_eq!(names, ["Phone", "Phone", "Tablet"]);
            }
            _ => panic!("expected Devices reply"),
        }
        match ask_at(&socket, &Request::Forget("Phone".into())).await {
            Response::Error(error) => {
                assert!(error.contains("several"), "ambiguous name: {error}")
            }
            _ => panic!("expected ambiguous-name error"),
        }
        match ask_at(&socket, &Request::Forget("Missing".into())).await {
            Response::Error(error) => {
                assert!(error.contains("no paired phone"), "unknown name: {error}")
            }
            _ => panic!("expected not-found error"),
        }
        match ask_at(&socket, &Request::Forget("Tablet".into())).await {
            Response::Forgot(name) => assert_eq!(name, "Tablet"),
            _ => panic!("expected Forgot(Tablet)"),
        }
        match ask_at(&socket, &Request::Forget(phone_a_id)).await {
            Response::Forgot(name) => assert_eq!(name, "Phone"),
            _ => panic!("expected Forgot(Phone) by ID"),
        }
        match ask_at(&socket, &Request::Devices).await {
            Response::Devices(devices) => {
                assert_eq!(devices.len(), 1);
                assert_eq!(
                    devices[0].id, phone_b_id,
                    "the other duplicate-named phone must survive"
                );
                assert_eq!(devices[0].name, "Phone");
            }
            _ => panic!("expected one remaining device"),
        }
        match ask_at(&socket, &Request::ForgetAll).await {
            Response::ForgotAll(names) => assert_eq!(names, ["Phone"]),
            _ => panic!("expected ForgotAll"),
        }
        match ask_at(&socket, &Request::Devices).await {
            Response::Devices(devices) => assert!(devices.is_empty()),
            _ => panic!("expected no devices"),
        }
        handle.shutdown();
        let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
        serve_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn offline_trust_store_round_trips_and_forgets_by_name_or_id() {
        let dir = scratch("offline");
        let first = peer("Phone");
        let second = peer("Phone");
        let third = peer("Tablet");
        let first_id = Device::from(&first).id;
        let initial = TrustStore::from_persisted(vec![first, second, third]).expect("trust store");
        let store = DesktopStore::open(dir.clone());
        store.write_trust(&initial).expect("seed trust");
        let trust = store.load_trust().expect("v3 trust loads");
        assert_eq!(trust.phones().len(), 3);
        let ambiguous = find_state(&trust, "Phone").expect_err("ambiguous name must fail");
        assert!(ambiguous.contains("several"), "{ambiguous}");
        assert_eq!(
            find_state(&trust, "Tablet")
                .expect("unique name")
                .name()
                .as_str(),
            "Tablet"
        );
        let first = trust.phones().first().expect("first phone").clone();
        assert_eq!(
            find_state(&trust, &first_id)
                .expect("unique ID")
                .certificate(),
            first.certificate()
        );
        let next = trust.forget(first.certificate());
        store.write_trust(&next).expect("v3 save");
        let reloaded = store.load_trust().expect("v3 trust reloads");
        assert_eq!(reloaded.phones().len(), 2);
        assert!(!reloaded.contains(first.certificate()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn offline_forget_preserves_identity_json_keypair_and_writes_trust_json() {
        let dir = scratch("offline-identity");
        let kitchen = peer("Kitchen");
        let desk = peer("Desk");
        let identity = crate::identity::Identity {
            certificate: vec![1],
            private_key: vec![2],
            bind: "127.0.0.1:47165".parse().expect("bind"),
        };
        let identity_path = dir.join("identity.json");
        crate::identity::save(&identity_path, &identity).expect("seed identity");
        let before = std::fs::read(&identity_path).expect("read identity");
        let store = DesktopStore::open(dir.clone());
        let initial = TrustStore::from_persisted(vec![kitchen, desk.clone()]).expect("trust store");
        store.write_trust(&initial).expect("seed trust");

        let forgotten = forget_saved_at(&dir, "Kitchen").expect("offline forget by name");
        assert_eq!(forgotten, "Kitchen");

        let after = std::fs::read(&identity_path).expect("re-read identity");
        assert_eq!(after, before, "identity.json bytes must be unchanged");
        let plain = crate::platform::unprotect(&after).expect("unprotect identity");
        let parsed: crate::identity::Identity =
            serde_json::from_slice(&plain).expect("identity still parses as Identity");
        assert_eq!(parsed.certificate, vec![1], "keypair preserved");
        assert_eq!(parsed.private_key, vec![2], "keypair preserved");

        let trust = store.load_trust().expect("trust.json loads");
        assert_eq!(trust.len(), 1, "only the remaining peer is persisted");
        assert_eq!(trust.phones()[0].certificate(), desk.certificate());
        assert_eq!(trust.phones()[0].name().as_str(), "Desk");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_ipc_status_watch_reload_and_stop_signals() {
        let dir = scratch("control-plane");
        let (handle, task, ui) = test_coordinator(&dir, vec![]);
        let (signals, mut stop_rx, mut reload_rx) = test_signals(ui.clone());
        let socket = dir.join("omamic.sock");
        let serve_task = tokio::spawn({
            let socket = socket.clone();
            let handle = handle.clone();
            async move {
                let _ = serve_coordinator_at(socket, handle, signals).await;
            }
        });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if tokio::net::UnixStream::connect(&socket).await.is_ok() {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        // Initial Status is idle and running.
        match ask_at(&socket, &Request::Status).await {
            Response::Status(status) => {
                assert!(status.running);
                assert_eq!(status.state, "idle");
                assert_eq!(status.v, STATUS_PROTOCOL_VERSION);
                assert!(!status.mic_live);
            }
            _ => panic!("expected Status reply"),
        }

        // DaemonInfo returns version and interface ranking fields.
        match ask_at(&socket, &Request::DaemonInfo).await {
            Response::DaemonInfo {
                version,
                mic_available,
                ..
            } => {
                assert_eq!(version, env!("CARGO_PKG_VERSION"));
                assert!(mic_available);
            }
            _ => panic!("expected DaemonInfo reply"),
        }

        // Watch emits initial idle NDJSON frame and subsequent mic_live transition frame.
        let mut watch_stream = tokio::net::UnixStream::connect(&socket)
            .await
            .expect("watch connect");
        watch_stream
            .write_all(&serde_json::to_vec(&Request::Watch).expect("watch req"))
            .await
            .expect("write watch");
        watch_stream.write_all(b"\n").await.expect("write newline");
        let mut reader = tokio::io::BufReader::new(watch_stream);

        let mut first_line = String::new();
        tokio::time::timeout(Duration::from_secs(3), reader.read_line(&mut first_line))
            .await
            .expect("initial watch timeout")
            .expect("initial watch read");
        let first: DaemonStatus = serde_json::from_str(&first_line).expect("first watch json");
        assert!(first.running);
        assert_eq!(first.state, "idle");

        ui.set_mic_live(true);
        let mut second_line = String::new();
        tokio::time::timeout(Duration::from_secs(3), reader.read_line(&mut second_line))
            .await
            .expect("transition watch timeout")
            .expect("transition watch read");
        let second: DaemonStatus = serde_json::from_str(&second_line).expect("second watch json");
        assert!(second.mic_live);
        assert_eq!(second.state, "mic_live");

        // Reload triggers reload_tx bump and UiState flag.
        match ask_at(&socket, &Request::Reload).await {
            Response::Ok => {}
            _ => panic!("expected Ok for Reload"),
        }
        assert!(ui.take_reload_requested());
        assert_eq!(*reload_rx.borrow_and_update(), 1);

        // Stop triggers stop_tx and UiState flag, and closes Watch cleanly.
        match ask_at(&socket, &Request::Stop).await {
            Response::Ok => {}
            _ => panic!("expected Ok for Stop"),
        }
        assert!(ui.take_stop_requested());
        assert!(*stop_rx.borrow_and_update());

        // After stop signal, Watch stream should reach EOF cleanly.
        let mut eof_buf = String::new();
        loop {
            eof_buf.clear();
            let n = tokio::time::timeout(Duration::from_secs(3), reader.read_line(&mut eof_buf))
                .await
                .expect("watch eof timeout")
                .expect("watch eof read");
            if n == 0 {
                break;
            }
        }

        handle.shutdown();
        let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
        serve_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn qr_utf8_renderer_produces_half_block_matrix() {
        let rendered = render_qr_utf8("https://omamic.m4marvin.com/pair#v=3").expect("render qr");
        assert!(rendered.lines().count() >= 10);
        assert!(
            rendered
                .chars()
                .all(|ch| matches!(ch, '█' | '▀' | '▄' | ' ' | '\n'))
        );
    }

    #[test]
    fn offline_status_reports_not_running() {
        let offline = DaemonStatus::offline();
        assert_eq!(offline.v, 1);
        assert!(!offline.running);
        assert_eq!(offline.state, "offline");
        assert_eq!(offline.audio_state, "offline");
        assert_eq!(offline.version, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn from_ui_derives_mic_muted_when_active_mic_is_muted() {
        let ui = UiState::new(true);
        ui.set_mic_live(true);
        let live = DaemonStatus::from_ui(&ui);
        assert_eq!(live.state, "mic_live");
        assert!(live.mic_live);
        assert!(!live.mic_muted);

        ui.set_muted(true);
        let muted = DaemonStatus::from_ui(&ui);
        assert_eq!(muted.state, "mic_muted");
        assert!(!muted.mic_live);
        assert!(muted.mic_muted);

        ui.set_muted(false);
        let unmuted = DaemonStatus::from_ui(&ui);
        assert_eq!(unmuted.state, "mic_live");
        assert!(unmuted.mic_live);
        assert!(!unmuted.mic_muted);

        ui.set_mic_live(false);
        ui.set_muted(true);
        let idle_muted = DaemonStatus::from_ui(&ui);
        assert_eq!(idle_muted.state, "idle");
        assert!(!idle_muted.mic_live);
        assert!(idle_muted.mic_muted);
    }

    #[test]
    fn watch_output_emits_valid_ndjson_matching_daemon_status() {
        let ui = UiState::new(true);
        ui.set_mic_live(true);
        ui.set_pc_listening(true);
        ui.set_active_endpoint(Some("alsa_output.test".into()));
        let expected = DaemonStatus::from_ui(&ui);

        let mut buf = Vec::new();
        emit_watch_status(&expected, &mut buf).expect("emit watch status");
        let text = String::from_utf8(buf).expect("utf8 ndjson");
        assert!(text.ends_with('\n'), "NDJSON line must end with newline");
        assert_eq!(text.lines().count(), 1, "must emit exactly one JSON line");
        let decoded: DaemonStatus = serde_json::from_str(text.trim()).expect("valid status JSON");
        assert_eq!(decoded, expected);

        let offline = DaemonStatus::offline();
        let mut offline_buf = Vec::new();
        emit_watch_status(&offline, &mut offline_buf).expect("emit offline watch status");
        let offline_text = String::from_utf8(offline_buf).expect("utf8 offline ndjson");
        assert!(offline_text.ends_with('\n'));
        let decoded_offline: DaemonStatus =
            serde_json::from_str(offline_text.trim()).expect("valid offline JSON");
        assert_eq!(decoded_offline, offline);
    }

    #[test]
    fn pair_deadline_rejects_overflowing_timeout_without_panicking() {
        let now = Instant::now();
        assert!(pair_deadline(now, u64::MAX).is_err());
        assert!(pair_deadline(now, 5).is_ok());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn serve_coordinator_at_sets_socket_permissions_to_0600() {
        let dir = scratch("socket-perms");
        std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o700)).expect("set 0o700 dir");
        let (handle, task, ui) = test_coordinator(&dir, vec![]);
        let (signals, _stop_rx, _reload_rx) = test_signals(ui);
        let socket = dir.join("omamic.sock");
        let serve_task = tokio::spawn({
            let socket = socket.clone();
            let handle = handle.clone();
            async move {
                let _ = serve_coordinator_at(socket, handle, signals).await;
            }
        });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if tokio::net::UnixStream::connect(&socket).await.is_ok() {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let dir_mode = std::fs::metadata(&dir)
            .expect("dir metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        let sock_mode = std::fs::metadata(&socket)
            .expect("socket metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(sock_mode, 0o600);

        handle.shutdown();
        let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
        serve_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
