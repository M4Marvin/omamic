use crate::coordinator::CoordinatorHandle;
use crate::identity;
use crate::log::warning;
use crate::pairing::Hub;
use omamic_core::session::{SavedPeer as LegacySavedPeer, Trust};
use omamic_state::trust::{SavedPeer as StateSavedPeer, TrustStore};
use omamic_state::types::{CertDer, DisplayName, UnixSecs};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Write};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Serialize, Deserialize)]
enum Request {
    Devices,
    Forget(String),
    ForgetAll,
}

#[derive(Serialize, Deserialize)]
enum Response {
    Devices(Vec<Device>),
    Forgot(String),
    ForgotAll(Vec<String>),
    Error(String),
}

#[derive(Serialize, Deserialize)]
struct Device {
    id: String,
    name: String,
    last_seen: u64,
}

impl From<&LegacySavedPeer> for Device {
    fn from(phone: &LegacySavedPeer) -> Self {
        Self {
            id: crate::pairing::phone_id(&phone.certificate),
            name: phone.name.clone(),
            last_seen: phone.last_seen,
        }
    }
}

/// `query` is a phone's name or the ID printed by `omamic devices`.
fn find<'a>(trust: &'a Trust, query: &str) -> std::result::Result<&'a LegacySavedPeer, String> {
    let matches: Vec<_> = trust
        .phones
        .iter()
        .filter(|phone| phone.name == query || Device::from(*phone).id == query)
        .collect();
    match matches.as_slice() {
        [] => Err(format!("no paired phone matches \u{201c}{query}\u{201d}")),
        [phone] => Ok(phone),
        _ => Err("several phones have that name; use the ID from `omamic devices`".into()),
    }
}

impl From<&StateSavedPeer> for Device {
    fn from(phone: &StateSavedPeer) -> Self {
        Self {
            id: crate::pairing::phone_id(phone.certificate().as_bytes()),
            name: phone.name().to_string(),
            last_seen: phone.last_seen().0,
        }
    }
}

/// Same matching rules as the legacy `find`, over the v3 trust store.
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

/// Whether a daemon would answer a devices request right now; the socket
/// or pipe only exists while it runs.
#[cfg(any(target_os = "linux", windows))]
pub fn daemon_running() -> bool {
    connect().is_ok_and(|stream| stream.is_some())
}

/// Loads the offline trust store: the v3 file through
/// `persistence::load_trust` (which migrates a top-level v2 phones list),
/// falling back to the legacy Identity file, whose phones nest under
/// "trust" where load_trust's migration cannot see them. The fallback
/// only supplies phones when the v3 load found none, so a v3 file always
/// wins on machines the new daemon has already written.
fn load_saved_trust(path: &std::path::Path) -> Result<TrustStore> {
    let trust: TrustStore = crate::persistence::load_trust(path)?;
    if !trust.is_empty() || !path.exists() {
        return Ok(trust);
    }
    let Ok(identity) = identity::load_or_create(path) else {
        return Ok(trust);
    };
    let phones: Vec<StateSavedPeer> = identity
        .trust
        .phones
        .iter()
        .filter_map(|phone| {
            let cert = CertDer::new(phone.certificate.clone())?;
            let name = DisplayName::new(phone.name.clone())
                .unwrap_or_else(|| DisplayName::new("Phone").expect("valid fallback name"));
            Some(StateSavedPeer::new(cert, name, UnixSecs(phone.last_seen)))
        })
        .collect();
    Ok(TrustStore::from_persisted(phones).unwrap_or_default())
}

fn saved() -> Result<TrustStore> {
    let path = identity::directory()?.join("identity.json");
    load_saved_trust(&path)
}

fn forget_saved(query: &str) -> Result<String> {
    change_saved(|trust| {
        let phone = find_state(trust, query)
            .map_err(|error| -> Box<dyn std::error::Error> { error.into() })?;
        let (certificate, name) = (phone.certificate().clone(), phone.name().to_string());
        *trust = trust.forget(&certificate);
        Ok(name)
    })
}

fn forget_all_saved() -> Result<Vec<String>> {
    change_saved(|trust| {
        let names: Vec<String> = trust
            .phones()
            .iter()
            .map(|phone| phone.name().to_string())
            .collect();
        *trust = trust.forget_all();
        Ok(names)
    })
}

/// Only safe when no daemon answered: the daemon keeps the registry in memory.
/// Without saved phones, `change` sees an empty registry and nothing is written.
/// Loads the v3 trust store (migrating a legacy v2 file) and saves it back
/// atomically, mirroring the persistence actor's single-writer file shape.
fn change_saved<T>(change: impl FnOnce(&mut TrustStore) -> Result<T>) -> Result<T> {
    let directory = identity::directory()?;
    let path = directory.join("identity.json");
    if !path.exists() {
        return change(&mut TrustStore::new());
    }
    let _lock = identity::agent_lock(&directory)?.ok_or("omamic is starting; try again shortly")?;
    let mut trust = load_saved_trust(&path)?;
    let changed = change(&mut trust)?;
    let bytes = serde_json::to_vec(&trust)?;
    crate::platform::write_atomic(&path, &bytes)?;
    crate::platform::sync_parent(path.parent().unwrap_or(path.as_path()))?;
    Ok(changed)
}

/// `None` when no daemon is listening.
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

async fn handle<S: AsyncRead + AsyncWrite>(stream: S, hub: &Arc<Hub>) -> io::Result<()> {
    let (reader, mut writer) = tokio::io::split(stream);
    let mut line = String::new();
    tokio::io::BufReader::new(reader.take(4096))
        .read_line(&mut line)
        .await?;
    let response = match serde_json::from_str(&line) {
        Ok(Request::Devices) => {
            Response::Devices(hub.trust().phones.iter().map(Device::from).collect())
        }
        Ok(Request::Forget(query)) => {
            let found = find(&hub.trust(), &query).map(|p| (p.certificate.clone(), p.name.clone()));
            match found {
                Ok((certificate, name)) => match hub.forget(&certificate).await {
                    Ok(()) => Response::Forgot(name),
                    Err(error) => Response::Error(error.to_string()),
                },
                Err(error) => Response::Error(error),
            }
        }
        Ok(Request::ForgetAll) => match hub.forget_all().await {
            Ok(names) => Response::ForgotAll(names),
            Err(error) => Response::Error(error.to_string()),
        },
        Err(_) => Response::Error("invalid request".into()),
    };
    let mut bytes = serde_json::to_vec(&response).map_err(io::Error::other)?;
    bytes.push(b'\n');
    writer.write_all(&bytes).await?;
    writer.shutdown().await
}

fn spawn_handler<S: AsyncRead + AsyncWrite + Send + 'static>(stream: S, hub: &Arc<Hub>) {
    let hub = hub.clone();
    tokio::spawn(async move {
        let _ = tokio::time::timeout(Duration::from_secs(5), handle(stream, &hub)).await;
    });
}

async fn handle_coordinator<S: AsyncRead + AsyncWrite>(
    stream: S,
    coordinator: &CoordinatorHandle,
) -> io::Result<()> {
    let (reader, mut writer) = tokio::io::split(stream);
    let mut line = String::new();
    tokio::io::BufReader::new(reader.take(4096))
        .read_line(&mut line)
        .await?;
    let response = match serde_json::from_str(&line) {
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
        Err(_) => Response::Error("invalid request".into()),
    };
    let mut bytes = serde_json::to_vec(&response).map_err(io::Error::other)?;
    bytes.push(b'\n');
    writer.write_all(&bytes).await?;
    writer.shutdown().await
}

fn spawn_handler_coordinator<S: AsyncRead + AsyncWrite + Send + 'static>(
    stream: S,
    coordinator: &CoordinatorHandle,
) {
    let coordinator = coordinator.clone();
    tokio::spawn(async move {
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            handle_coordinator(stream, &coordinator),
        )
        .await;
    });
}

#[cfg(target_os = "linux")]
fn socket_path() -> Result<std::path::PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from);
    Ok(match runtime {
        Some(directory) => directory.join("omamic"),
        None => identity::directory()?,
    }
    .join("omamic.sock"))
}

#[cfg(target_os = "linux")]
fn connect() -> Result<Option<std::os::unix::net::UnixStream>> {
    match std::os::unix::net::UnixStream::connect(socket_path()?) {
        Ok(stream) => {
            stream.set_read_timeout(Some(Duration::from_secs(10)))?;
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
pub async fn serve(hub: Arc<Hub>) -> Result<()> {
    let path = socket_path()?;
    crate::platform::create_directory(path.parent().ok_or("socket directory")?)?;
    // The agent lock is held, so a socket left here belongs to a dead daemon.
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path)?;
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
            spawn_handler(stream, &hub);
        }
    }
}

#[cfg(target_os = "linux")]
pub async fn serve_with_coordinator(coordinator: CoordinatorHandle) -> Result<()> {
    serve_coordinator_at(socket_path()?, coordinator).await
}

#[cfg(target_os = "linux")]
async fn serve_coordinator_at(
    path: std::path::PathBuf,
    coordinator: CoordinatorHandle,
) -> Result<()> {
    crate::platform::create_directory(path.parent().ok_or("socket directory")?)?;
    // The agent lock is held, so a socket left here belongs to a dead daemon.
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path)?;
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
            spawn_handler_coordinator(stream, &coordinator);
        }
    }
}

/// The account running this process. Its SID names the pipe, and a pipe it
/// does not own belongs to someone squatting on that name.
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
        // usize elements keep the TOKEN_USER pointer field aligned.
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

/// Owned by the user, who alone may open it. Without an explicit owner the
/// pipe takes the token's default owner, which for an elevated administrator
/// is the Administrators group that every admin account shares.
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

/// Creating the first instance fails if another process already holds the
/// name, so nobody can stand in for the daemon.
#[cfg(windows)]
pub async fn serve(hub: Arc<Hub>) -> Result<()> {
    let user = User::current()?;
    let descriptor = Descriptor::private_to(&user)?;
    let name = user.pipe();
    let mut server = descriptor.create(&name, true)?;
    loop {
        let connected = server.connect().await;
        let next = descriptor.create(&name, false)?;
        let client = std::mem::replace(&mut server, next);
        match connected {
            Ok(()) => spawn_handler(client, &hub),
            Err(error) => {
                warning!("devices pipe: {error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

#[cfg(windows)]
pub async fn serve_with_coordinator(coordinator: CoordinatorHandle) -> Result<()> {
    let user = User::current()?;
    let descriptor = Descriptor::private_to(&user)?;
    let name = user.pipe();
    let mut server = descriptor.create(&name, true)?;
    loop {
        let connected = server.connect().await;
        let next = descriptor.create(&name, false)?;
        let client = std::mem::replace(&mut server, next);
        match connected {
            Ok(()) => spawn_handler_coordinator(client, &coordinator),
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
    use crate::coordinator::{CoordinatorInput, CoordinatorRuntime, spawn as spawn_coordinator};
    use crate::persistence::PersistenceHandle;
    use crate::ui_state::UiState;
    use omamic_state::desktop::{DesktopConfig, DesktopEvent};
    use omamic_state::types::{
        CertDer, ConnId, DisplayName, EndpointList, EndpointText, Fingerprint, OpId, PlatformText,
        Route, Suppression, SuppressionList, UnixSecs, VoiceRuntime, VoiceSettings,
    };
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tokio::sync::mpsc;

    // No hardware in tests: completions the coordinator waits for are
    // reported immediately, everything else is a no-op.
    struct NullRuntime;

    impl CoordinatorRuntime for NullRuntime {
        fn spawn_voice_worker(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            op: OpId,
            _voice: VoiceSettings,
        ) {
            let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicWorkerReady {
                op,
            }));
        }

        fn prepare_voice_worker(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            op: OpId,
            _voice: VoiceSettings,
        ) {
            let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::MicWorkerReady {
                op,
            }));
        }

        fn retire_voice_worker(&self, _op: OpId) {}

        fn swap_voice_worker(&self, _op: OpId) {}

        fn open_route(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            op: OpId,
            _route: Route,
        ) {
            let _ = tx.send(CoordinatorInput::Desktop(DesktopEvent::RouteOpened {
                op,
                result: Ok(()),
            }));
        }

        fn attach_session_hardware(
            &self,
            _conn: ConnId,
            _session_op: OpId,
            _quinn_conn: quinn::Connection,
        ) {
        }

        fn release_session_hardware(
            &self,
            tx: &mpsc::UnboundedSender<CoordinatorInput>,
            session_op: OpId,
            _force: bool,
        ) {
            let _ = tx.send(CoordinatorInput::Desktop(
                DesktopEvent::AudioHardwareReleased { session_op },
            ));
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

        fn refresh_discovery(&self, _pairing_uri: Option<String>) {}
    }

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
    ) -> (CoordinatorHandle, tokio::task::JoinHandle<()>) {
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
        let settings_path = dir.join("settings.json");
        let trust_path = dir.join("identity.json");
        let runtime: Arc<dyn CoordinatorRuntime> = Arc::new(NullRuntime);
        spawn_coordinator(
            config,
            trust,
            UiState::new(true),
            |tx| PersistenceHandle::spawn(settings_path, trust_path, tx),
            runtime,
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
        let (handle, task) = test_coordinator(&dir, vec![phone_a, phone_b, tablet]);
        let socket = dir.join("omamic.sock");
        let serve_task = tokio::spawn({
            let socket = socket.clone();
            let handle = handle.clone();
            async move {
                let _ = serve_coordinator_at(socket, handle).await;
            }
        });
        // The listener binds inside the spawned task; wait until it accepts.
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
        // Ambiguous name and unknown name are errors, not silent forgets.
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
        // Unique name and unique ID both forget exactly one phone.
        match ask_at(&socket, &Request::Forget("Tablet".into())).await {
            Response::Forgot(name) => assert_eq!(name, "Tablet"),
            _ => panic!("expected Forgot(Tablet)"),
        }
        match ask_at(&socket, &Request::Forget(phone_a_id)).await {
            Response::Forgot(name) => assert_eq!(name, "Phone"),
            _ => panic!("expected Forgot(Phone) by ID"),
        }
        match ask_at(&socket, &Request::Devices).await {
            Response::Devices(devices) => assert_eq!(devices.len(), 1),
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
    fn offline_trust_fallback_migrates_v2_and_forgets_by_name_or_id() {
        let dir = scratch("offline");
        let (cert_a, _) = identity();
        let (cert_b, _) = identity();
        let (cert_c, _) = identity();
        let path = dir.join("identity.json");
        let v2 = serde_json::json!({
            "phones": [
                {"certificate": cert_a, "name": "Phone", "last_seen": 5},
                {"certificate": cert_b, "name": "Phone", "last_seen": 6},
                {"certificate": cert_c, "name": "Tablet", "last_seen": 7},
            ]
        });
        std::fs::write(&path, serde_json::to_vec(&v2).expect("v2 json")).expect("write v2 trust");
        // load_trust migrates the legacy v2 shape into the v3 store.
        let trust = crate::persistence::load_trust(&path).expect("v2 trust migrates to v3 store");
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
        let first = trust.phones().first().expect("first phone");
        let first_id = Device::from(first).id;
        assert_eq!(
            find_state(&trust, &first_id)
                .expect("unique ID")
                .certificate(),
            first.certificate()
        );
        // Saving through write_atomic persists the v3 store for the next load.
        let next = trust.forget(first.certificate());
        let bytes = serde_json::to_vec(&next).expect("v3 json");
        crate::platform::write_atomic(&path, &bytes).expect("atomic save");
        let reloaded = crate::persistence::load_trust(&path).expect("v3 trust loads");
        assert_eq!(reloaded.phones().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
