use omamic_core::protocol::PORT;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const MAX_ENCODED: usize = 32 * 1024;

const MAX_STORED: usize = 2 * MAX_ENCODED;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub certificate: Vec<u8>,
    pub private_key: Vec<u8>,
    pub bind: std::net::SocketAddr,
}
pub fn directory() -> Result<PathBuf> {
    Ok(crate::platform::directory()?)
}
#[derive(Debug)]
pub struct DurabilityUncertain(pub(crate) std::io::Error);
impl std::fmt::Display for DurabilityUncertain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "identity replaced but directory sync failed; restart required: {}",
            self.0
        )
    }
}
impl std::error::Error for DurabilityUncertain {}

pub fn save(path: &Path, identity: &Identity) -> Result<()> {
    save_with_sync(path, identity, crate::platform::sync_parent)
}

fn save_with_sync(
    path: &Path,
    identity: &Identity,
    sync: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<()> {
    let encoded = serde_json::to_vec(identity)?;
    if encoded.len() > MAX_ENCODED {
        return Err("identity registry is full".into());
    }
    let parent = path.parent().ok_or("identity parent")?;
    crate::platform::write_atomic(path, &crate::platform::protect(&encoded)?)?;
    sync(parent).map_err(DurabilityUncertain)?;
    Ok(())
}
pub struct AgentLock {
    #[cfg(not(windows))]
    _file: fs::File,
    #[cfg(windows)]
    mutex: isize,
}

#[cfg(windows)]
impl Drop for AgentLock {
    fn drop(&mut self) {
        if self.mutex != 0 {
            // SAFETY: `self.mutex` is an owned handle returned by `CreateMutexW` and closed once here.
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(
                    self.mutex as windows_sys::Win32::Foundation::HANDLE,
                )
            };
            self.mutex = 0;
        }
    }
}

const WINDOWS_DEFAULT_MUTEX_NAME: &str = "Local\\omamic_desktop_singleton";

fn normalize_windows_lock_path(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut normalized = resolved.to_string_lossy().replace('/', "\\");
    if let Some(stripped) = normalized.strip_prefix(r"\\?\UNC\") {
        normalized = format!(r"\\{stripped}");
    } else if let Some(stripped) = normalized.strip_prefix(r"\\?\") {
        normalized = stripped.to_owned();
    }
    while normalized.len() > 3 && normalized.ends_with('\\') {
        normalized.pop();
    }
    normalized.to_ascii_lowercase()
}

fn windows_singleton_mutex_name_with_default(dir: &Path, default_dir: Option<&Path>) -> String {
    let normalized_dir = normalize_windows_lock_path(dir);
    if let Some(default_dir) = default_dir
        && normalized_dir == normalize_windows_lock_path(default_dir)
    {
        return WINDOWS_DEFAULT_MUTEX_NAME.to_owned();
    }
    let digest = Sha256::digest(normalized_dir.as_bytes());
    let hash = u64::from_be_bytes(digest[..8].try_into().expect("8-byte sha256 prefix"));
    format!("{WINDOWS_DEFAULT_MUTEX_NAME}_{hash:016x}")
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_singleton_mutex_name(dir: &Path) -> String {
    let default_dir = directory().ok();
    windows_singleton_mutex_name_with_default(dir, default_dir.as_deref())
}

#[cfg(windows)]
fn acquire_windows_singleton_mutex(mutex_name: &str) -> Result<Option<isize>> {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let name: Vec<u16> = mutex_name.encode_utf16().chain([0]).collect();
    // SAFETY: `name` is a valid NUL-terminated UTF-16 string and null security attributes use the default DACL.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if handle.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    // SAFETY: `GetLastError` reads the calling thread's last-error code immediately after `CreateMutexW`.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: `handle` is valid and owned by this branch; close it without taking ownership.
        unsafe { CloseHandle(handle) };
        return Ok(None);
    }
    Ok(Some(handle as isize))
}

/// Reads diagnostic lock-holder metadata (`pid=..., exe=...`) from `agent.lock`.
pub fn read_lock_holder(dir: &Path) -> Option<String> {
    let bytes = crate::platform::read_limited(&dir.join("agent.lock"), 4096).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let parts: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn write_lock_metadata(lock: &mut fs::File) -> Result<()> {
    let pid = std::process::id();
    let exe = std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "unknown".to_owned());
    writeln!(lock, "pid={pid}\nexe={exe}")?;
    lock.flush()?;
    Ok(())
}

#[cfg(windows)]
pub fn agent_lock(dir: &Path) -> Result<Option<AgentLock>> {
    // Acquire the kernel named mutex before touching `agent.lock` so contended
    // callers never truncate the holder's metadata and readers never hit
    // mandatory LockFileEx sharing violations (ERROR_LOCK_VIOLATION).
    let mutex_name = windows_singleton_mutex_name(dir);
    let Some(mutex) = acquire_windows_singleton_mutex(&mutex_name)? else {
        return Ok(None);
    };
    let guard = AgentLock { mutex };
    let mut lock = crate::platform::private_options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(dir.join("agent.lock"))?;
    write_lock_metadata(&mut lock)?;
    let _ = lock.sync_data();
    Ok(Some(guard))
}

#[cfg(not(windows))]
pub fn agent_lock(dir: &Path) -> Result<Option<AgentLock>> {
    use std::io::{Seek, SeekFrom};

    let mut lock = crate::platform::private_options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("agent.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Ok(None),
        Err(fs::TryLockError::Error(error)) => return Err(error.into()),
    }
    lock.set_len(0)?;
    lock.seek(SeekFrom::Start(0))?;
    write_lock_metadata(&mut lock)?;
    Ok(Some(AgentLock { _file: lock }))
}

pub fn load_or_create(path: &Path) -> Result<Identity> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if !crate::platform::private_file(&metadata) || metadata.len() > MAX_STORED as u64 {
                return Err("identity must be a private regular file".into());
            }
            let stored = crate::platform::read_limited(path, MAX_STORED)?;
            let plain = crate::platform::unprotect(&stored)?;
            if plain.len() > MAX_ENCODED {
                return Err("identity too large".into());
            }
            let identity: Identity = serde_json::from_slice(&plain)?;
            Ok(identity)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let dir = path.parent().ok_or("identity parent")?;
            crate::platform::create_directory(dir)?;
            let generated = rcgen::generate_simple_self_signed(vec!["omamic.local".into()])?;
            let identity = Identity {
                certificate: generated.cert.der().to_vec(),
                private_key: generated.signing_key.serialize_der(),

                bind: std::net::SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, PORT)),
            };
            save(path, &identity)?;
            Ok(identity)
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn identity_is_private_and_durable() {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let dir =
            std::env::temp_dir().join(format!("omamic-list-{:016x}", u64::from_ne_bytes(nonce)));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("identity.json");
        let identity = Identity {
            certificate: vec![1],
            private_key: vec![2],
            bind: "127.0.0.1:47165".parse().unwrap(),
        };
        save(&path, &identity).unwrap();
        let reloaded: Identity =
            serde_json::from_slice(&crate::platform::unprotect(&fs::read(&path).unwrap()).unwrap())
                .unwrap();
        assert_eq!(reloaded.certificate, vec![1]);
        assert_eq!(reloaded.private_key, vec![2]);
        #[cfg(unix)]
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let replacement = Identity {
            certificate: vec![5],
            ..identity
        };
        let error = save_with_sync(&path, &replacement, |_| {
            Err(std::io::Error::other("injected directory sync failure"))
        })
        .unwrap_err();
        assert!(error.is::<DurabilityUncertain>());
        let replaced: Identity =
            serde_json::from_slice(&crate::platform::unprotect(&fs::read(&path).unwrap()).unwrap())
                .unwrap();
        assert_eq!(replaced.certificate, vec![5]);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn agent_lock_writes_pid_and_exe_without_truncating_on_contention() {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let dir =
            std::env::temp_dir().join(format!("omamic-lock-{:016x}", u64::from_ne_bytes(nonce)));
        fs::create_dir(&dir).unwrap();

        assert_eq!(read_lock_holder(&dir), None);

        let guard = agent_lock(&dir)
            .expect("first lock result")
            .expect("first lock acquired");
        let lock_path = dir.join("agent.lock");
        let written = fs::read_to_string(&lock_path).expect("read agent.lock");
        let expected_pid = format!("pid={}", std::process::id());
        assert!(written.contains(&expected_pid), "lock file: {written:?}");
        assert!(written.contains("\nexe="), "lock file: {written:?}");

        let holder = read_lock_holder(&dir).expect("lock holder metadata");
        assert!(holder.contains(&expected_pid), "holder: {holder:?}");
        assert!(holder.contains(", exe="), "holder: {holder:?}");

        assert!(
            agent_lock(&dir).expect("contention result").is_none(),
            "second lock must report contention"
        );
        let after_contention = fs::read_to_string(&lock_path).expect("re-read agent.lock");
        assert_eq!(
            after_contention, written,
            "contention must not truncate or alter agent.lock"
        );
        assert_eq!(read_lock_holder(&dir).as_deref(), Some(holder.as_str()));

        drop(guard);
        let reacquired = agent_lock(&dir)
            .expect("reacquire result")
            .expect("lock free after drop");
        drop(reacquired);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_singleton_mutex_name_scopes_custom_dirs_and_preserves_default() {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let base =
            std::env::temp_dir().join(format!("omamic-mutex-{:016x}", u64::from_ne_bytes(nonce)));
        let dir_a = base.join("instance-a");
        let dir_b = base.join("instance-b");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();

        let name_a = windows_singleton_mutex_name(&dir_a);
        let name_b = windows_singleton_mutex_name(&dir_b);
        assert_ne!(name_a, name_b);
        assert_ne!(name_a, WINDOWS_DEFAULT_MUTEX_NAME);
        assert_ne!(name_b, WINDOWS_DEFAULT_MUTEX_NAME);
        assert!(name_a.starts_with("Local\\omamic_desktop_singleton_"));
        assert!(name_b.starts_with("Local\\omamic_desktop_singleton_"));
        assert_eq!(name_a.len(), "Local\\omamic_desktop_singleton_".len() + 16);

        let default_dir = directory().unwrap_or_else(|_| base.join("default-omamic"));
        assert_eq!(
            windows_singleton_mutex_name_with_default(&default_dir, Some(&default_dir)),
            WINDOWS_DEFAULT_MUTEX_NAME
        );
        if let Ok(actual_default) = directory() {
            assert_eq!(
                windows_singleton_mutex_name(&actual_default),
                WINDOWS_DEFAULT_MUTEX_NAME
            );
        }

        let _ = fs::remove_dir_all(&base);
    }
}
