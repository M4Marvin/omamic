//! Pure-Rust Windows audio policy snapshot/restore (`IMMDeviceEnumerator` + `IPolicyConfig`)
//! and transparent VB-CABLE download/setup helper.
//!
//! No VB-CABLE binaries are ever bundled in this repository; `setup_vbcable` downloads the
//! official unmodified package directly from VB-Audio over HTTPS when not already installed.

use crate::internal::{
    AudioDefaultsSnapshot, AudioEndpointRecord, DEFAULT_BACKUP_FILE_NAME, EndpointRole,
    VBCABLE_DEFAULT_ZIP_URL, VBCABLE_OFFICIAL_PAGE_URL, VBCABLE_REBOOT_MARKER,
    is_vbcable_capture_name, is_vbcable_render_name, parse_https_url, parse_vbcable_zip_url,
    plan_default_restores, write_snapshot_file,
};
use crate::log::{info, warning};
use std::collections::HashSet;
use std::ffi::c_void;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    eCapture, eCommunications, eConsole, eMultimedia, eRender,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, STGM_READ,
};
use windows::core::{GUID, HRESULT, PCWSTR};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
    WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP, WINHTTP_OPTION_SECURE_PROTOCOLS,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegOpenKeyExW,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
// Identical value to `windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName`.
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

const MAX_HTML_BYTES: usize = 2 * 1024 * 1024;
const MAX_VBCABLE_ZIP_BYTES: usize = 64 * 1024 * 1024;
const VBCABLE_SETUP_TIMEOUT: Duration = Duration::from_secs(90);

#[repr(transparent)]
#[derive(Clone)]
struct IPolicyConfig(windows::core::IUnknown);

#[repr(C)]
struct IPolicyConfigVtbl {
    base: windows::core::IUnknown_Vtbl,
    _get_mix_format: usize,
    _get_device_format: usize,
    _reset_device_format: usize,
    _set_device_format: usize,
    _get_processing_period: usize,
    _set_processing_period: usize,
    _get_share_mode: usize,
    _set_share_mode: usize,
    _get_property_value: usize,
    _set_property_value: usize,
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
}

// SAFETY: `IPolicyConfig` wraps `IUnknown` with the documented `f8679f50-850a-41cf-9c72-430f290290c8`
// IID and vtable layout (`SetDefaultEndpoint` at slot 13, after `IUnknown` + 10 preceding methods).
unsafe impl windows::core::Interface for IPolicyConfig {
    type Vtable = IPolicyConfigVtbl;
    const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
}

impl IPolicyConfig {
    unsafe fn set_default_endpoint(&self, device_id: PCWSTR, role: i32) -> HRESULT {
        let this = windows::core::Interface::as_raw(self);
        let set_default = windows::core::Interface::vtable(self).set_default_endpoint;
        // SAFETY: caller guarantees `self` is a valid `IPolicyConfig` and `device_id` is NUL-terminated.
        unsafe { set_default(this, device_id, role) }
    }
}

struct ComGuard(bool);

impl ComGuard {
    fn init() -> Self {
        // SAFETY: initializes COM on the calling thread; `is_ok()` is false on RPC_E_CHANGED_MODE.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self(hr.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful `CoInitializeEx` in `ComGuard::init`.
            unsafe { CoUninitialize() };
        }
    }
}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is a live WinHTTP handle owned by this guard.
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn read_device_record(device: &IMMDevice) -> Option<AudioEndpointRecord> {
    // SAFETY: returns a caller-owned PWSTR endpoint identifier.
    let id_pwstr = unsafe { device.GetId() }.ok()?;
    // SAFETY: reads UTF-16 endpoint id before freeing the buffer.
    let id_result = unsafe { id_pwstr.to_string() };
    // SAFETY: frees the buffer allocated by `IMMDevice::GetId`.
    unsafe { CoTaskMemFree(Some(id_pwstr.0 as *const c_void)) };
    let id = id_result.ok()?;

    // SAFETY: opens the endpoint property store for read-only access.
    let friendly_name = match unsafe { device.OpenPropertyStore(STGM_READ) } {
        Ok(store) => {
            // SAFETY: reads `PKEY_Device_FriendlyName`; `PROPVARIANT` clears itself on drop.
            match unsafe { store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME) } {
                Ok(prop) => {
                    // SAFETY: converts PROPVARIANT to a caller-owned PWSTR.
                    match unsafe { PropVariantToStringAlloc(&prop) } {
                        Ok(name_pwstr) => {
                            // SAFETY: reads UTF-16 friendly name before freeing.
                            let name = unsafe { name_pwstr.to_string() }.unwrap_or_default();
                            // SAFETY: frees the buffer allocated by `PropVariantToStringAlloc`.
                            unsafe { CoTaskMemFree(Some(name_pwstr.0 as *const c_void)) };
                            name
                        }
                        Err(_) => String::new(),
                    }
                }
                Err(_) => String::new(),
            }
        }
        Err(_) => String::new(),
    };

    Some(AudioEndpointRecord { id, friendly_name })
}

fn create_enumerator() -> Result<IMMDeviceEnumerator> {
    // SAFETY: standard COM instantiation of `MMDeviceEnumerator`.
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
    Ok(enumerator)
}

fn default_endpoint(
    enumerator: &IMMDeviceEnumerator,
    flow: EDataFlow,
    role: ERole,
) -> Option<AudioEndpointRecord> {
    // SAFETY: queries current default endpoint for the requested dataflow and role.
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(flow, role) }.ok()?;
    read_device_record(&device)
}

fn active_endpoints(enumerator: &IMMDeviceEnumerator, flow: EDataFlow) -> Vec<AudioEndpointRecord> {
    // SAFETY: enumerates active endpoints for the requested dataflow.
    let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) })
    else {
        return Vec::new();
    };
    // SAFETY: queries endpoint count in `collection`.
    let Ok(count) = (unsafe { collection.GetCount() }) else {
        return Vec::new();
    };
    let mut records = Vec::with_capacity(count as usize);
    for idx in 0..count {
        // SAFETY: retrieves active endpoint `idx`.
        let Ok(device) = (unsafe { collection.Item(idx) }) else {
            continue;
        };
        if let Some(rec) = read_device_record(&device) {
            records.push(rec);
        }
    }
    records
}

fn role_to_erole(role: EndpointRole) -> ERole {
    match role {
        EndpointRole::Console => eConsole,
        EndpointRole::Multimedia => eMultimedia,
        EndpointRole::Communications => eCommunications,
    }
}

fn is_render_vbcable(record: &AudioEndpointRecord) -> bool {
    is_vbcable_render_name(&record.friendly_name) || crate::audio::wasapi::is_cable_id(&record.id)
}

fn is_capture_vbcable(record: &AudioEndpointRecord) -> bool {
    is_vbcable_capture_name(&record.friendly_name) || crate::audio::wasapi::is_cable_id(&record.id)
}

/// Captures the current Windows default render and capture endpoints (`eConsole` and
/// `eCommunications`).
pub fn snapshot_defaults() -> Result<AudioDefaultsSnapshot> {
    let _com = ComGuard::init();
    let enumerator = create_enumerator()?;
    Ok(AudioDefaultsSnapshot {
        captured_at_unix: unix_now(),
        render_console: default_endpoint(&enumerator, eRender, eConsole),
        render_communications: default_endpoint(&enumerator, eRender, eCommunications),
        capture_console: default_endpoint(&enumerator, eCapture, eConsole),
        capture_communications: default_endpoint(&enumerator, eCapture, eCommunications),
    })
}

/// Snapshots current defaults and persists them atomically to
/// `<state_dir>/audio-defaults-backup.json`.
pub fn backup_defaults_to_state_dir() -> Result<PathBuf> {
    let snapshot = snapshot_defaults()?;
    let path = crate::platform::directory()?.join(DEFAULT_BACKUP_FILE_NAME);
    write_snapshot_file(&path, &snapshot)?;
    info!("backed up Windows audio defaults to {}", path.display());
    Ok(path)
}

/// Restores saved default endpoints when VB-CABLE replaced the user's prior default speaker or
/// capture endpoint. Missing saved endpoints emit warnings and never fail installation.
pub fn restore_defaults(snapshot: &AudioDefaultsSnapshot) -> Result<Vec<String>> {
    let _com = ComGuard::init();
    let enumerator = create_enumerator()?;
    let current = AudioDefaultsSnapshot {
        captured_at_unix: unix_now(),
        render_console: default_endpoint(&enumerator, eRender, eConsole),
        render_communications: default_endpoint(&enumerator, eRender, eCommunications),
        capture_console: default_endpoint(&enumerator, eCapture, eConsole),
        capture_communications: default_endpoint(&enumerator, eCapture, eCommunications),
    };

    let mut active_ids = HashSet::new();
    for rec in active_endpoints(&enumerator, eRender) {
        active_ids.insert(rec.id);
    }
    for rec in active_endpoints(&enumerator, eCapture) {
        active_ids.insert(rec.id);
    }

    let (actions, warnings) = plan_default_restores(
        snapshot,
        &current,
        &is_render_vbcable,
        &is_capture_vbcable,
        &|id| active_ids.contains(id),
    );
    for msg in warnings {
        warning!("{msg}");
    }
    if actions.is_empty() {
        return Ok(Vec::new());
    }

    // SAFETY: instantiates `CPolicyConfigClient` COM object for setting default endpoints.
    let policy: IPolicyConfig =
        unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) }?;

    let mut restored = Vec::new();
    for action in actions {
        let target_id_w = wide(&action.target.id);
        let target_pcwstr = PCWSTR(target_id_w.as_ptr());
        let mut applied_roles = Vec::new();
        for &role in action.roles {
            let erole = role_to_erole(role);
            // SAFETY: sets default endpoint for valid NUL-terminated id and audio role.
            let hr = unsafe { policy.set_default_endpoint(target_pcwstr, erole.0) };
            if hr.is_ok() {
                applied_roles.push(role.as_str());
            } else {
                warning!(
                    "failed to restore {} {} to '{}' ({hr:?})",
                    action.flow.as_str(),
                    role.as_str(),
                    action.target.friendly_name
                );
            }
        }
        if !applied_roles.is_empty() {
            let summary = format!(
                "restored default {} ({}): '{}' -> '{}'",
                action.flow.as_str(),
                applied_roles.join(", "),
                action.replaced_name,
                action.target.friendly_name
            );
            info!("{summary}");
            restored.push(summary);
        }
    }

    Ok(restored)
}

/// Backs up prior default endpoints to `<state_dir>/audio-defaults-backup.json` and sets
/// VB-CABLE's `CABLE Output` capture endpoint as the default Windows microphone for all roles.
pub fn set_default_omamic_mic() -> bool {
    if let Err(err) = backup_defaults_to_state_dir() {
        warning!("could not back up prior audio defaults before changing default mic: {err}");
    }

    let _com = ComGuard::init();
    let Ok(enumerator) = create_enumerator() else {
        return false;
    };
    let capture_devices = active_endpoints(&enumerator, eCapture);
    let Some(target) = capture_devices.into_iter().find(is_capture_vbcable) else {
        return false;
    };

    // SAFETY: instantiates `CPolicyConfigClient` COM object for setting default capture endpoint.
    let Ok(policy): windows::core::Result<IPolicyConfig> =
        (unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) })
    else {
        return false;
    };
    let id_w = wide(&target.id);
    let id = PCWSTR(id_w.as_ptr());

    // SAFETY: sets virtual mic as default for Console role.
    let c_ok = unsafe { policy.set_default_endpoint(id, eConsole.0).is_ok() };
    // SAFETY: sets virtual mic as default for Multimedia role.
    let m_ok = unsafe { policy.set_default_endpoint(id, eMultimedia.0).is_ok() };
    // SAFETY: sets virtual mic as default for Communications role.
    let k_ok = unsafe { policy.set_default_endpoint(id, eCommunications.0).is_ok() };
    if c_ok && m_ok && k_ok {
        info!(
            "set default Windows microphone to '{}'",
            target.friendly_name
        );
    }
    c_ok && m_ok && k_ok
}

fn hklm_subkey_exists(subkey: &str) -> bool {
    let subkey_w = wide(subkey);
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: opens HKLM subkey read-only to test driver registration.
    let status =
        unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey_w.as_ptr(), 0, KEY_READ, &mut key) };
    if status == ERROR_SUCCESS {
        if !key.is_null() {
            // SAFETY: closes the handle opened by `RegOpenKeyExW`.
            unsafe { RegCloseKey(key) };
        }
        true
    } else {
        false
    }
}

/// Returns true when the VB-CABLE kernel driver service key is registered under HKLM.
pub fn vbcable_driver_registered() -> bool {
    hklm_subkey_exists(r"SYSTEM\CurrentControlSet\Services\VBAudioVACMME")
        || hklm_subkey_exists(r"SYSTEM\CurrentControlSet\Services\VBAudioVACWDM")
}

fn vbcable_render_device_active() -> bool {
    let _com = ComGuard::init();
    let Ok(enumerator) = create_enumerator() else {
        return false;
    };
    active_endpoints(&enumerator, eRender)
        .iter()
        .any(is_render_vbcable)
}

enum DownloadResult {
    Ok(Vec<u8>),
    NotFound,
}

fn download_https_winhttp(url: &str, max_bytes: usize, timeout_ms: i32) -> Result<DownloadResult> {
    let (host, port, path) =
        parse_https_url(url).ok_or_else(|| format!("refusing non-HTTPS or invalid URL: {url}"))?;
    let agent = wide(&format!("omamic/{}", env!("CARGO_PKG_VERSION")));
    let host_w = wide(&host);
    let path_w = wide(&path);
    let method_w = wide("GET");

    // SAFETY: opens a WinHTTP session wrapped in `WinHttpHandle`.
    let session = WinHttpHandle(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    });
    if session.0.is_null() {
        return Err(format!("WinHttpOpen failed: {}", std::io::Error::last_os_error()).into());
    }

    // SAFETY: sets network timeouts on the open WinHTTP session.
    if unsafe { WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms) } == 0
    {
        return Err(format!(
            "WinHttpSetTimeouts failed: {}",
            std::io::Error::last_os_error()
        )
        .into());
    }

    let secure_protocols: u32 =
        WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
    // SAFETY: restricts TLS protocol versions on the session handle to TLS 1.2/1.3.
    let _ = unsafe {
        WinHttpSetOption(
            session.0,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            std::ptr::from_ref(&secure_protocols).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    };

    let redirect_policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
    // SAFETY: prevents HTTPS-to-HTTP redirect downgrades on the session handle.
    let _ = unsafe {
        WinHttpSetOption(
            session.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            std::ptr::from_ref(&redirect_policy).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    };

    // SAFETY: connects to the target HTTPS host and port.
    let connect = WinHttpHandle(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) });
    if connect.0.is_null() {
        return Err(format!("WinHttpConnect failed: {}", std::io::Error::last_os_error()).into());
    }

    // SAFETY: creates a secure HTTPS GET request with full TLS certificate verification.
    let request = WinHttpHandle(unsafe {
        WinHttpOpenRequest(
            connect.0,
            method_w.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    });
    if request.0.is_null() {
        return Err(format!(
            "WinHttpOpenRequest failed: {}",
            std::io::Error::last_os_error()
        )
        .into());
    }

    // SAFETY: sends the GET request with no extra headers or request body.
    if unsafe { WinHttpSendRequest(request.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) } == 0
    {
        return Err(format!(
            "WinHttpSendRequest failed: {}",
            std::io::Error::last_os_error()
        )
        .into());
    }

    // SAFETY: waits for HTTP response headers.
    if unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) } == 0 {
        return Err(format!(
            "WinHttpReceiveResponse failed: {}",
            std::io::Error::last_os_error()
        )
        .into());
    }

    let mut status: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    // SAFETY: reads numeric HTTP status code into `status`.
    let got_status = unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            std::ptr::from_mut(&mut status).cast::<c_void>(),
            &mut status_len,
            std::ptr::null_mut(),
        )
    };
    if got_status == 0 {
        return Err(format!(
            "WinHttpQueryHeaders failed: {}",
            std::io::Error::last_os_error()
        )
        .into());
    }
    if status == 404 {
        return Ok(DownloadResult::NotFound);
    }
    if status != 200 {
        return Err(format!("HTTPS download from {url} returned HTTP {status}").into());
    }

    let mut body = Vec::new();
    loop {
        let mut available: u32 = 0;
        // SAFETY: queries readable bytes currently available in the response stream.
        if unsafe { WinHttpQueryDataAvailable(request.0, &mut available) } == 0 {
            return Err(format!(
                "WinHttpQueryDataAvailable failed: {}",
                std::io::Error::last_os_error()
            )
            .into());
        }
        if available == 0 {
            break;
        }
        if body.len().saturating_add(available as usize) > max_bytes {
            return Err(format!("download from {url} exceeded {max_bytes} byte limit").into());
        }
        let mut chunk = vec![0u8; available as usize];
        let mut read: u32 = 0;
        // SAFETY: `chunk` holds `available` writable bytes.
        if unsafe {
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast::<c_void>(),
                available,
                &mut read,
            )
        } == 0
        {
            return Err(format!(
                "WinHttpReadData failed: {}",
                std::io::Error::last_os_error()
            )
            .into());
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }
    Ok(DownloadResult::Ok(body))
}

fn create_secure_temp_dir() -> Result<TempDirGuard> {
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).map_err(std::io::Error::other)?;
    let path =
        std::env::temp_dir().join(format!("omamic-vbcable-{:016x}", u64::from_ne_bytes(nonce)));
    fs::create_dir(&path)?;
    Ok(TempDirGuard(path))
}

fn extract_zip(zip_path: &Path, dest_dir: &Path) -> Result<()> {
    fs::create_dir_all(dest_dir)?;
    let tar_ok = Command::new("tar.exe")
        .arg("-xf")
        .arg(zip_path)
        .arg("-C")
        .arg(dest_dir)
        .stdin(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if tar_ok {
        return Ok(());
    }

    let ps_status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Expand-Archive -LiteralPath $env:OMAMIC_ZIP_PATH -DestinationPath $env:OMAMIC_EXTRACT_DIR -Force",
        ])
        .env("OMAMIC_ZIP_PATH", zip_path)
        .env("OMAMIC_EXTRACT_DIR", dest_dir)
        .stdin(Stdio::null())
        .status()?;
    if !ps_status.success() {
        return Err(format!("failed to extract VB-CABLE archive (status: {ps_status})").into());
    }
    Ok(())
}

fn find_vbcable_setup_exe(root: &Path) -> Option<PathBuf> {
    let direct = root.join("VBCABLE_Setup_x64.exe");
    if direct.is_file() {
        return Some(direct);
    }
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let candidate = entry.path().join("VBCABLE_Setup_x64.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn run_with_timeout(cmd: &mut Command, timeout: Duration) -> Result<std::process::ExitStatus> {
    let mut child = cmd.spawn()?;
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "VBCABLE_Setup_x64.exe timed out after {} seconds",
                timeout.as_secs()
            )
            .into());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Checks for VB-CABLE and, when missing, downloads the official package directly from VB-Audio,
/// installs it silently, and restores the user's prior default audio endpoints immediately.
///
/// Emits `VBCABLE_REBOOT_REQUIRED=1` to stdout when installation completes and returns
/// `ExitCode::SUCCESS` (Rust's `ExitCode` is `u8`, so MSI/Burn wrappers inspect the marker).
pub fn setup_vbcable(snapshot_restore: bool) -> Result<ExitCode> {
    if vbcable_driver_registered() || vbcable_render_device_active() {
        println!("VB-CABLE already installed — skipping download & reboot");
        info!("VB-CABLE already installed — skipping download & reboot");
        return Ok(ExitCode::SUCCESS);
    }

    println!(
        "VB-CABLE is VB-Audio Donationware ({VBCABLE_OFFICIAL_PAGE_URL}).\n\
         omamic does not bundle VB-CABLE; downloading the official unmodified driver package directly from VB-Audio..."
    );

    let temp = create_secure_temp_dir()?;
    let saved_snapshot = if snapshot_restore {
        match snapshot_defaults() {
            Ok(snap) => {
                let snap_path = temp.0.join("audio-defaults-before-vbcable.json");
                if let Err(err) = write_snapshot_file(&snap_path, &snap) {
                    warning!("failed to persist pre-install audio snapshot: {err}");
                } else {
                    info!(
                        "saved pre-install audio defaults to {}",
                        snap_path.display()
                    );
                }
                Some(snap)
            }
            Err(err) => {
                warning!("could not capture pre-install audio defaults: {err}");
                None
            }
        }
    } else {
        None
    };

    let zip_bytes = match download_https_winhttp(
        VBCABLE_DEFAULT_ZIP_URL,
        MAX_VBCABLE_ZIP_BYTES,
        30_000,
    )? {
        DownloadResult::Ok(bytes) => bytes,
        DownloadResult::NotFound => {
            warning!(
                "default VB-CABLE package returned 404; resolving latest official link from {VBCABLE_OFFICIAL_PAGE_URL}"
            );
            let page_bytes =
                match download_https_winhttp(VBCABLE_OFFICIAL_PAGE_URL, MAX_HTML_BYTES, 15_000)? {
                    DownloadResult::Ok(bytes) => bytes,
                    DownloadResult::NotFound => {
                        return Err("official VB-Audio Cable page returned 404".into());
                    }
                };
            let html = String::from_utf8_lossy(&page_bytes);
            let fallback_url = parse_vbcable_zip_url(&html).ok_or(
                "could not locate official VBCABLE_Driver_Pack zip link on vb-audio.com/Cable/",
            )?;
            info!("downloading VB-CABLE from fallback URL: {fallback_url}");
            match download_https_winhttp(&fallback_url, MAX_VBCABLE_ZIP_BYTES, 30_000)? {
                DownloadResult::Ok(bytes) => bytes,
                DownloadResult::NotFound => {
                    return Err(
                        format!("fallback VB-CABLE URL returned 404: {fallback_url}").into(),
                    );
                }
            }
        }
    };

    let zip_path = temp.0.join("VBCABLE_Driver_Pack.zip");
    let mut zip_file = fs::File::create(&zip_path)?;
    zip_file.write_all(&zip_bytes)?;
    zip_file.sync_all()?;
    drop(zip_file);

    let extract_dir = temp.0.join("extracted");
    extract_zip(&zip_path, &extract_dir)?;

    let setup_exe = find_vbcable_setup_exe(&extract_dir)
        .ok_or("VBCABLE_Setup_x64.exe not found inside extracted VB-CABLE archive")?;
    let mut cmd = Command::new(&setup_exe);
    cmd.args(["-i", "-h"]).stdin(Stdio::null());
    if let Some(parent) = setup_exe.parent() {
        cmd.current_dir(parent);
    }
    let status = run_with_timeout(&mut cmd, VBCABLE_SETUP_TIMEOUT)?;
    info!("VBCABLE_Setup_x64.exe exited with status: {status}");

    if let Some(snapshot) = saved_snapshot.as_ref()
        && let Err(err) = restore_defaults(snapshot)
    {
        warning!("could not restore prior default audio endpoints after VB-CABLE install: {err}");
    }

    if !status.success() && status.code() != Some(3010) {
        return Err(format!("VB-CABLE installer failed with status: {status}").into());
    }

    println!("{VBCABLE_REBOOT_MARKER}");
    info!("VB-CABLE installed; reboot may be required before calling apps enumerate the device");
    Ok(ExitCode::SUCCESS)
}
