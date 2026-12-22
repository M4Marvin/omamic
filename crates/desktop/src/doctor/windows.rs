use super::DoctorOptions;
use super::common::{
    Check, DoctorReport, SoakReport, Verdict, check_network_nics, check_udp_port_and_mdns,
    evaluate_ducking_preference, evaluate_firewall_state, evaluate_mic_privacy_full,
    evaluate_vbcable_health,
};
use crate::audio::wasapi::capture::{Capture, outputs as loopback_outputs};
use crate::audio::{CAPACITY, Captured, wasapi_policy};
use crate::devices::{DaemonInfoResponse, daemon_running, query_daemon_info};
use crate::internal::{
    DEFAULT_BACKUP_FILE_NAME, RestoreFlow, is_vbcable_capture_name, is_vbcable_render_name,
    read_snapshot_file,
};
use crate::windows::audio_policy::{
    apply_pending_vbcable_restore, restore_defaults, vbcable_driver_registered,
};
use omamic_core::protocol::{PORT, Route};
use std::ffi::c_void;
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{PROPERTYKEY, VARIANT_TRUE};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, EDataFlow, IAudioClient, IMMDevice,
    IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eConsole, eRender,
};
use windows::Win32::NetworkManagement::WindowsFirewall::{
    INetFwPolicy2, INetFwRule, NET_FW_ACTION_ALLOW, NET_FW_IP_PROTOCOL_UDP, NET_FW_PROFILE2_DOMAIN,
    NET_FW_PROFILE2_PRIVATE, NET_FW_PROFILE2_PUBLIC, NET_FW_RULE_DIR_IN, NetFwPolicy2,
};
use windows::Win32::Networking::NetworkListManager::{
    INetwork, INetworkListManager, NLM_ENUM_NETWORK_CONNECTED, NLM_NETWORK_CATEGORY_PUBLIC,
    NetworkListManager,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, STGM_READ,
};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::Variant::{VARIANT, VT_DISPATCH, VT_UNKNOWN, VariantClear};
use windows::core::{GUID, Interface};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_EXPAND_SZ,
    REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};

const MIC_CONSENT_SUBKEY: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
const MIC_NONPACKAGED_SUBKEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone\NonPackaged";
const DUCKING_SUBKEY: &str = r"Software\Microsoft\Multimedia\Audio";
const DUCKING_VALUE_NAME: &str = "UserDuckingPreference";
const DUCKING_DO_NOTHING: u32 = 3;
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const MDNS_PORT: u16 = 5353;
const SOAK_DURATION: Duration = Duration::from_millis(2000);
const SOAK_STALL_THRESHOLD: Duration = Duration::from_millis(150);

// Identical value to `windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName`.
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

struct ComGuard(bool);

impl ComGuard {
    fn init() -> Self {
        // SAFETY: initializes COM on this thread (tolerating RPC_E_CHANGED_MODE).
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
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

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was opened or created by Win32 registry APIs and is closed once.
            unsafe { RegCloseKey(self.0) };
        }
    }
}

struct VariantGuard(VARIANT);

impl Drop for VariantGuard {
    fn drop(&mut self) {
        // SAFETY: clears the COM-owned `VARIANT` once before it goes out of scope.
        let _ = unsafe { VariantClear(&mut self.0) };
    }
}

#[derive(Debug, Clone)]
pub struct Readiness {
    pub mic_ready: bool,
    pub mic_label: String,
    pub network_ready: bool,
    pub network_label: String,
}

pub fn readiness() -> Readiness {
    let mic_checks = vbcable_health(false);
    let net = network_profile();
    let mic_ready = !mic_checks
        .iter()
        .any(|c| matches!(c.verdict, Verdict::Fail));
    let mic_label = if mic_ready {
        "VB-CABLE ready".into()
    } else if mic_checks
        .iter()
        .any(|c| c.detail.contains("Reboot required"))
    {
        "Reboot required".into()
    } else {
        "Install VB-CABLE".into()
    };
    let network_ready = matches!(net.verdict, Verdict::Pass);
    let network_label = if network_ready {
        "Network ready".into()
    } else {
        "Public Wi-Fi".into()
    };
    Readiness {
        mic_ready,
        mic_label,
        network_ready,
        network_label,
    }
}

pub fn run(opts: DoctorOptions) -> Result<ExitCode, Box<dyn std::error::Error>> {
    if opts.fix
        && let Err(error) = apply_pending_vbcable_restore()
    {
        crate::log::warning!("pending VB-CABLE restore failed: {error}");
    }
    let is_daemon_running = daemon_running();
    let daemon_info = if is_daemon_running {
        query_daemon_info()
    } else {
        None
    };

    let mut checks = vbcable_health(opts.fix);
    checks.push(mic_privacy());
    checks.push(ducking_preference(opts.fix));
    checks.push(network_profile());
    checks.push(firewall());
    checks.push(loopback_endpoints());
    checks.push(check_network_nics());
    checks.extend(check_udp_port_and_mdns(is_daemon_running));
    checks.push(service(is_daemon_running, daemon_info.as_ref()));
    checks.push(autostart());
    checks.push(Check::models());

    let soak = if opts.soak {
        let (soak_check, soak_report) = run_wasapi_soak();
        checks.push(soak_check);
        Some(soak_report)
    } else {
        None
    };

    let report = DoctorReport::new("Windows", checks, soak);
    Ok(report.emit(opts.json))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_reg_key_read(root: HKEY, subkey: &str) -> Option<RegKeyGuard> {
    let subkey_w = wide(subkey);
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: `subkey_w` is NUL-terminated and `key` receives the opened handle.
    let status = unsafe { RegOpenKeyExW(root, subkey_w.as_ptr(), 0, KEY_READ, &mut key) };
    (status == ERROR_SUCCESS && !key.is_null()).then_some(RegKeyGuard(key))
}

fn read_reg_string(root: HKEY, subkey: &str, value_name: &str) -> Option<String> {
    let guard = open_reg_key_read(root, subkey)?;
    let value_w = wide(value_name);

    let mut bytes = 0u32;
    let mut reg_type = 0u32;
    // SAFETY: queries byte length for `value_w` on the open handle `guard.0`.
    let sized = unsafe {
        RegQueryValueExW(
            guard.0,
            value_w.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            std::ptr::null_mut(),
            &mut bytes,
        )
    };
    if sized != ERROR_SUCCESS || bytes == 0 || (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ) {
        return None;
    }

    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: `buf` holds at least `len` writable bytes.
    let status = unsafe {
        RegQueryValueExW(
            guard.0,
            value_w.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }

    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

fn read_hkcu_string(subkey: &str, value_name: &str) -> Option<String> {
    read_reg_string(HKEY_CURRENT_USER, subkey, value_name)
}

fn read_reg_dword(root: HKEY, subkey: &str, value_name: &str) -> Option<u32> {
    let guard = open_reg_key_read(root, subkey)?;
    let value_w = wide(value_name);
    let mut data = 0u32;
    let mut len = std::mem::size_of::<u32>() as u32;
    let mut reg_type = 0u32;
    // SAFETY: `data` provides `len` writable bytes for the REG_DWORD value.
    let status = unsafe {
        RegQueryValueExW(
            guard.0,
            value_w.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            std::ptr::from_mut(&mut data).cast::<u8>(),
            &mut len,
        )
    };
    (status == ERROR_SUCCESS && reg_type == REG_DWORD && len == std::mem::size_of::<u32>() as u32)
        .then_some(data)
}

fn write_hkcu_dword(subkey: &str, value_name: &str, value: u32) -> Result<(), String> {
    let subkey_w = wide(subkey);
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: creates or opens the HKCU subkey with write access for `value_name`.
    let created = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        )
    };
    if created != ERROR_SUCCESS || key.is_null() {
        return Err(format!("RegCreateKeyExW failed with error {created}"));
    }
    let guard = RegKeyGuard(key);

    let value_w = wide(value_name);
    let bytes = value.to_le_bytes();
    // SAFETY: `bytes` holds the 4-byte REG_DWORD payload for `value_w`.
    let written = unsafe {
        RegSetValueExW(
            guard.0,
            value_w.as_ptr(),
            0,
            REG_DWORD,
            bytes.as_ptr(),
            bytes.len() as u32,
        )
    };
    if written != ERROR_SUCCESS {
        return Err(format!("RegSetValueExW failed with error {written}"));
    }
    Ok(())
}

fn create_enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    // SAFETY: standard COM instantiation of `MMDeviceEnumerator`.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn read_device_id_and_name(device: &IMMDevice) -> Option<(String, String)> {
    // SAFETY: returns a caller-owned PWSTR endpoint identifier.
    let id_pwstr = unsafe { device.GetId() }.ok()?;
    // SAFETY: reads UTF-16 endpoint id before freeing the buffer.
    let id_result = unsafe { id_pwstr.to_string() };
    // SAFETY: frees the buffer allocated by `IMMDevice::GetId`.
    unsafe { CoTaskMemFree(Some(id_pwstr.0.cast::<c_void>())) };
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
                            unsafe { CoTaskMemFree(Some(name_pwstr.0.cast::<c_void>())) };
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

    Some((id, friendly_name))
}

fn enumerate_devices(
    enumerator: &IMMDeviceEnumerator,
    flow: EDataFlow,
    state_mask: DEVICE_STATE,
) -> Vec<IMMDevice> {
    // SAFETY: enumerates audio endpoints for the requested flow and state mask.
    let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(flow, state_mask) }) else {
        return Vec::new();
    };
    // SAFETY: queries endpoint count in `collection`.
    let Ok(count) = (unsafe { collection.GetCount() }) else {
        return Vec::new();
    };
    let mut devices = Vec::with_capacity(count as usize);
    for idx in 0..count {
        // SAFETY: retrieves endpoint `idx` within `0..count`.
        if let Ok(device) = unsafe { collection.Item(idx) } {
            devices.push(device);
        }
    }
    devices
}

fn endpoint_mix_sample_rate(device: &IMMDevice) -> Option<u32> {
    // SAFETY: activates `IAudioClient` on the audio endpoint.
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }.ok()?;
    // SAFETY: queries the engine mix format, returning a CoTaskMem-allocated pointer.
    let mix_ptr = unsafe { client.GetMixFormat() }.ok()?;
    if mix_ptr.is_null() {
        return None;
    }
    // SAFETY: `mix_ptr` points to a valid `WAVEFORMATEX` until freed below.
    let rate = unsafe { (*mix_ptr).nSamplesPerSec };
    // SAFETY: frees the buffer allocated by `IAudioClient::GetMixFormat`.
    unsafe { CoTaskMemFree(Some(mix_ptr.cast::<c_void>())) };
    Some(rate)
}

fn endpoint_mute_and_volume(device: &IMMDevice) -> (bool, Option<f32>) {
    // SAFETY: activates `IAudioEndpointVolume` on the capture endpoint.
    let Ok(volume) = (unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }) else {
        return (false, None);
    };
    // SAFETY: queries mute state of the capture endpoint.
    let muted = unsafe { volume.GetMute() }
        .map(|b| b.as_bool())
        .unwrap_or(false);
    // SAFETY: queries master scalar gain (0.0..=1.0) of the capture endpoint.
    let level = unsafe { volume.GetMasterVolumeLevelScalar() }.ok();
    (muted, level)
}

fn default_playback_is_vbcable(enumerator: &IMMDeviceEnumerator) -> bool {
    // SAFETY: queries the current console default render endpoint.
    let Ok(device) = (unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }) else {
        return false;
    };
    let Some((id, friendly_name)) = read_device_id_and_name(&device) else {
        return false;
    };
    let service = crate::audio::wasapi::adapter_service_for_id(&id);
    wasapi_policy::is_forbidden_loopback_device(&friendly_name, service.as_deref(), None)
}

fn try_restore_default_playback() -> Result<Vec<String>, String> {
    let dir = crate::platform::directory()
        .map_err(|err| format!("state directory unavailable ({err})"))?;
    let backup_path = dir.join(DEFAULT_BACKUP_FILE_NAME);
    if !backup_path.is_file() {
        return Err(format!("no backup file found at {}", backup_path.display()));
    }
    let snapshot = read_snapshot_file(&backup_path)
        .map_err(|err| format!("failed to read {}: {err}", backup_path.display()))?;
    restore_defaults(&snapshot, RestoreFlow::RenderOnly)
        .map_err(|err| format!("restore_defaults failed: {err}"))
}

fn vbcable_health(fix: bool) -> Vec<Check> {
    let driver_registered = vbcable_driver_registered();
    let _com = ComGuard::init();
    let Ok(enumerator) = create_enumerator() else {
        return vec![Check::fail(
            "VB-CABLE driver",
            "could not initialize Windows MMDeviceEnumerator COM interface",
            "ensure the Windows Audio service (Audiosrv) is running and re-run `omamic doctor`",
        )];
    };

    let active_or_disabled = DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_DISABLED.0);

    let mut cable_input_present = false;
    let mut cable_input_enabled = false;
    let mut sample_rate_hz = None;
    for device in enumerate_devices(&enumerator, eRender, active_or_disabled) {
        let Some((id, friendly_name)) = read_device_id_and_name(&device) else {
            continue;
        };
        let service = crate::audio::wasapi::adapter_service_for_id(&id);
        let is_cable_input =
            wasapi_policy::is_vbcable_render_device(&friendly_name, service.as_deref(), None)
                || is_vbcable_render_name(&friendly_name);
        if is_cable_input {
            cable_input_present = true;
            // SAFETY: queries current endpoint state (`DEVICE_STATE_ACTIVE` vs `DISABLED`).
            cable_input_enabled =
                unsafe { device.GetState() }.is_ok_and(|state| state == DEVICE_STATE_ACTIVE);
            sample_rate_hz = endpoint_mix_sample_rate(&device);
            break;
        }
    }

    let mut cable_output_present = false;
    let mut cable_output_enabled = false;
    let mut cable_output_muted = false;
    let mut cable_output_volume = None;
    let mut cable_output_sample_rate_hz = None;
    for device in enumerate_devices(&enumerator, eCapture, active_or_disabled) {
        let Some((id, friendly_name)) = read_device_id_and_name(&device) else {
            continue;
        };
        let service = crate::audio::wasapi::adapter_service_for_id(&id);
        let is_cable_output = is_vbcable_capture_name(&friendly_name)
            || wasapi_policy::is_vbcable_service(service.as_deref());
        if is_cable_output {
            cable_output_present = true;
            cable_output_sample_rate_hz = endpoint_mix_sample_rate(&device);
            // SAFETY: queries current endpoint state (`DEVICE_STATE_ACTIVE` vs `DISABLED`).
            cable_output_enabled =
                unsafe { device.GetState() }.is_ok_and(|state| state == DEVICE_STATE_ACTIVE);
            if cable_output_enabled {
                (cable_output_muted, cable_output_volume) = endpoint_mute_and_volume(&device);
            }
            break;
        }
    }

    let mut cable_input_is_default_playback = default_playback_is_vbcable(&enumerator);
    let mut restore_note: Option<String> = None;
    if fix && cable_input_is_default_playback {
        match try_restore_default_playback() {
            Ok(restored) if !restored.is_empty() => {
                cable_input_is_default_playback = default_playback_is_vbcable(&enumerator);
                if !cable_input_is_default_playback {
                    restore_note = Some(restored.join("; "));
                }
            }
            Ok(_) => {
                restore_note = Some(
                    "saved audio defaults did not point to a different active playback device"
                        .into(),
                );
            }
            Err(reason) => {
                let candidate = loopback_outputs()
                    .ok()
                    .and_then(|list| list.into_iter().next())
                    .map(|ep| format!(" (available speaker/headphones: '{}')", ep.name))
                    .unwrap_or_default();
                restore_note = Some(format!("could not auto-restore ({reason}){candidate}"));
            }
        }
    }

    let mut checks = evaluate_vbcable_health(
        driver_registered,
        cable_input_present,
        cable_input_enabled,
        cable_output_present,
        cable_output_enabled,
        cable_output_muted,
        cable_output_volume,
        cable_input_is_default_playback,
        sample_rate_hz,
        cable_output_sample_rate_hz,
    );

    if let Some(note) = restore_note {
        if cable_input_is_default_playback {
            if let Some(check) = checks
                .iter_mut()
                .find(|c| c.label == "VB-CABLE default playback")
            {
                check.detail = format!("{} — {note}", check.detail);
            }
        } else {
            checks.push(Check::pass("VB-CABLE default playback", note));
        }
    }

    checks
}

fn mic_privacy() -> Check {
    let hkcu_main = read_reg_string(HKEY_CURRENT_USER, MIC_CONSENT_SUBKEY, "Value");
    let hkcu_nonpackaged = read_reg_string(HKEY_CURRENT_USER, MIC_NONPACKAGED_SUBKEY, "Value");
    let hklm_main = read_reg_string(HKEY_LOCAL_MACHINE, MIC_CONSENT_SUBKEY, "Value");
    let hklm_nonpackaged = read_reg_string(HKEY_LOCAL_MACHINE, MIC_NONPACKAGED_SUBKEY, "Value");
    evaluate_mic_privacy_full(
        hkcu_main.as_deref(),
        hkcu_nonpackaged.as_deref(),
        hklm_main.as_deref(),
        hklm_nonpackaged.as_deref(),
    )
}

fn ducking_preference(fix: bool) -> Check {
    let current = read_reg_dword(HKEY_CURRENT_USER, DUCKING_SUBKEY, DUCKING_VALUE_NAME);
    if fix && current != Some(DUCKING_DO_NOTHING) {
        match write_hkcu_dword(DUCKING_SUBKEY, DUCKING_VALUE_NAME, DUCKING_DO_NOTHING) {
            Ok(()) => {
                let updated = read_reg_dword(HKEY_CURRENT_USER, DUCKING_SUBKEY, DUCKING_VALUE_NAME);
                return evaluate_ducking_preference(updated);
            }
            Err(err) => {
                return Check::fail(
                    "communications ducking",
                    format!("failed to update UserDuckingPreference to \"Do nothing\" ({err})"),
                    "set Sound -> Communications -> \"Do nothing\" manually",
                );
            }
        }
    }
    evaluate_ducking_preference(current)
}

fn service(is_daemon_running: bool, daemon_info: Option<&DaemonInfoResponse>) -> Check {
    let label = "background agent";
    if !is_daemon_running {
        return Check::warn(
            label,
            "not running right now",
            "launch omamic from the Start menu or run `omamicw.exe`",
        );
    }
    match daemon_info {
        Some(info) => {
            let endpoint = info.active_endpoint.as_deref().unwrap_or("none");
            Check::pass(
                label,
                format!(
                    "running (v{}, audio_state={}, active_endpoint={endpoint})",
                    info.version, info.audio_state
                ),
            )
        }
        None => Check::warn(
            label,
            "running, but DaemonInfo IPC did not respond",
            "restart omamic from the Start menu or run `omamicw.exe`",
        ),
    }
}

fn executable_of(command: &str) -> Option<String> {
    let command = command.trim();
    let raw = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?.to_owned(),
        None => {
            let lowered = command.to_ascii_lowercase();
            let end = lowered.find(".exe")? + ".exe".len();
            command.get(..end)?.to_owned()
        }
    };
    let expand = |name: &str| std::env::var(name).unwrap_or_default();
    let exe = raw
        .replace("%LOCALAPPDATA%", &expand("LOCALAPPDATA"))
        .replace("%PROGRAMFILES%", &expand("ProgramFiles"));
    let name = std::path::Path::new(&exe)
        .file_name()?
        .to_string_lossy()
        .to_ascii_lowercase();
    name.contains("omamic").then_some(exe)
}

fn autostart() -> Check {
    let label = "sign-in autostart";
    match read_hkcu_string(RUN_SUBKEY, "omamic") {
        Some(cmd) if !cmd.trim().is_empty() => {
            let present =
                executable_of(&cmd).is_some_and(|exe| std::path::Path::new(&exe).is_file());
            if present {
                Check::pass(label, format!("enabled ({cmd})"))
            } else {
                Check::warn(
                    label,
                    format!("registered path no longer exists ({cmd})"),
                    "re-run the omamic installer to restore automatic startup",
                )
            }
        }
        _ => Check::warn(
            label,
            "not registered in HKCU Run",
            "re-run the omamic installer to restore automatic startup",
        ),
    }
}

fn loopback_endpoints() -> Check {
    let label = "loopback endpoints";
    match loopback_outputs() {
        Ok(endpoints) if !endpoints.is_empty() => Check::pass(
            label,
            format!(
                "{} active non-VB-CABLE playback endpoint(s) available",
                endpoints.len()
            ),
        ),
        Ok(_) => Check::fail(
            label,
            "no active non-VB-CABLE playback endpoint found for audio loopback",
            "connect speakers or headphones and enable them in Windows Sound settings",
        ),
        Err(err) => Check::warn(
            label,
            format!("could not enumerate playback endpoints ({err})"),
            "check that the Windows Audio service (Audiosrv) is running",
        ),
    }
}

fn normalize_exe_path(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"');
    trimmed
        .strip_prefix(r"\\?\")
        .unwrap_or(trimmed)
        .to_ascii_lowercase()
}

fn exe_path_matches(rule_app: Option<&str>, current_exe: &str) -> bool {
    let target = normalize_exe_path(current_exe);
    rule_app.is_some_and(|app| normalize_exe_path(app) == target)
}

fn port_list_allows(local_ports: &str, target_port: u16) -> bool {
    let trimmed = local_ports.trim();
    if trimmed == "*" || trimmed.eq_ignore_ascii_case("any") {
        return true;
    }
    for token in trimmed.split(',') {
        let entry = token.trim();
        if let Some((start_s, end_s)) = entry.split_once('-') {
            if let (Ok(start), Ok(end)) =
                (start_s.trim().parse::<u16>(), end_s.trim().parse::<u16>())
                && start <= target_port
                && target_port <= end
            {
                return true;
            }
        } else if entry.parse::<u16>().ok() == Some(target_port) {
            return true;
        }
    }
    false
}

fn extract_firewall_rule(variant: &VARIANT) -> Option<INetFwRule> {
    // SAFETY: reads the `VARIANT_0_0` arm of the initialized `VARIANT`.
    let inner = unsafe { &variant.Anonymous.Anonymous };
    if inner.vt == VT_DISPATCH {
        // SAFETY: `vt == VT_DISPATCH` confirms `pdispVal` is the active union field.
        let disp = unsafe { &inner.Anonymous.pdispVal };
        return disp.as_ref().and_then(|d| d.cast::<INetFwRule>().ok());
    }
    if inner.vt == VT_UNKNOWN {
        // SAFETY: `vt == VT_UNKNOWN` confirms `punkVal` is the active union field.
        let unk = unsafe { &inner.Anonymous.punkVal };
        return unk.as_ref().and_then(|u| u.cast::<INetFwRule>().ok());
    }
    None
}

const FW_PROFILE_DOMAIN: u32 = NET_FW_PROFILE2_DOMAIN.0 as u32;
const FW_PROFILE_PRIVATE: u32 = NET_FW_PROFILE2_PRIVATE.0 as u32;
const FW_PROFILE_PUBLIC: u32 = NET_FW_PROFILE2_PUBLIC.0 as u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FirewallInspection {
    udp_47165_ok: bool,
    udp_5353_ok: bool,
    exe_path_matches: bool,
    profiles_covered: bool,
    active_profiles: u32,
}

fn profile_mask_label(mask: u32) -> String {
    let mut labels = Vec::new();
    if mask & FW_PROFILE_DOMAIN != 0 {
        labels.push("Domain");
    }
    if mask & FW_PROFILE_PRIVATE != 0 {
        labels.push("Private");
    }
    if mask & FW_PROFILE_PUBLIC != 0 {
        labels.push("Public");
    }
    if labels.is_empty() {
        "unknown/current".to_owned()
    } else {
        labels.join(", ")
    }
}

fn rule_profiles_cover(rule_profiles: u32, active_profiles: u32) -> bool {
    let active = active_profiles & (FW_PROFILE_DOMAIN | FW_PROFILE_PRIVATE | FW_PROFILE_PUBLIC);
    active == 0 || (rule_profiles & active) == active
}

fn parse_netsh_profiles(text: &str) -> u32 {
    let mut mask = 0u32;
    for token in text.split([',', ' ', ';', '|']) {
        match token.trim().to_ascii_lowercase().as_str() {
            "domain" => mask |= FW_PROFILE_DOMAIN,
            "private" => mask |= FW_PROFILE_PRIVATE,
            "public" => mask |= FW_PROFILE_PUBLIC,
            "all" | "any" | "allprofiles" => mask |= 0x7,
            _ => {}
        }
    }
    mask
}

fn parse_netsh_active_profiles(output: &str) -> u32 {
    let lower = output.to_ascii_lowercase();
    let mut mask = 0u32;
    if lower.contains("domain profile") {
        mask |= FW_PROFILE_DOMAIN;
    }
    if lower.contains("private profile") {
        mask |= FW_PROFILE_PRIVATE;
    }
    if lower.contains("public profile") {
        mask |= FW_PROFILE_PUBLIC;
    }
    mask
}

fn netsh_active_profiles() -> u32 {
    Command::new("netsh")
        .args(["advfirewall", "show", "currentprofile"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| parse_netsh_active_profiles(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or(0)
}

fn inspect_firewall_com(current_exe: &str) -> windows::core::Result<FirewallInspection> {
    let _com = ComGuard::init();
    // SAFETY: standard COM instantiation of `NetFwPolicy2`.
    let policy: INetFwPolicy2 = unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_ALL) }?;
    // SAFETY: queries active firewall profile bitmask.
    let active_profiles = unsafe { policy.CurrentProfileTypes() }? as u32;
    // SAFETY: retrieves the Windows Firewall rules collection.
    let rules = unsafe { policy.Rules() }?;
    // SAFETY: retrieves the COM enumerator object for `INetFwRules`.
    let unk = unsafe { rules._NewEnum() }?;
    let enumerator: IEnumVARIANT = unk.cast()?;

    let mut udp_47165_any = false;
    let mut udp_5353_any = false;
    let mut udp_47165_exe = false;
    let mut udp_5353_exe = false;
    let mut udp_47165_profile = false;
    let mut udp_5353_profile = false;

    loop {
        let mut variants = [VARIANT::default()];
        let mut fetched = 0u32;
        // SAFETY: `variants` holds one writable `VARIANT` slot and `fetched` is valid.
        let hr = unsafe { enumerator.Next(&mut variants, &mut fetched) };
        if hr.is_err() || fetched == 0 {
            break;
        }
        let guard = VariantGuard(std::mem::take(&mut variants[0]));
        let Some(rule) = extract_firewall_rule(&guard.0) else {
            continue;
        };

        // SAFETY: queries whether the firewall rule is enabled.
        let enabled = unsafe { rule.Enabled() }.is_ok_and(|v| v == VARIANT_TRUE);
        if !enabled {
            continue;
        }
        // SAFETY: queries rule direction (`IN` vs `OUT`).
        let is_inbound = unsafe { rule.Direction() }.is_ok_and(|d| d == NET_FW_RULE_DIR_IN);
        if !is_inbound {
            continue;
        }
        // SAFETY: queries rule action (`ALLOW` vs `BLOCK`).
        let is_allow = unsafe { rule.Action() }.is_ok_and(|a| a == NET_FW_ACTION_ALLOW);
        if !is_allow {
            continue;
        }
        // SAFETY: queries IP protocol number (17 == UDP).
        let is_udp = unsafe { rule.Protocol() }.is_ok_and(|p| p == NET_FW_IP_PROTOCOL_UDP.0);
        if !is_udp {
            continue;
        }
        // SAFETY: queries configured local ports BSTR.
        let local_ports = unsafe { rule.LocalPorts() }
            .map(|b| b.to_string())
            .unwrap_or_default();
        // SAFETY: queries configured application path BSTR.
        let app_name = unsafe { rule.ApplicationName() }
            .ok()
            .map(|b| b.to_string());
        let app_matches = exe_path_matches(app_name.as_deref(), current_exe);
        // SAFETY: queries configured firewall profile bitmask.
        let profiles = unsafe { rule.Profiles() }.map(|p| p as u32).unwrap_or(0);
        let covers_profiles = rule_profiles_cover(profiles, active_profiles);

        if port_list_allows(&local_ports, PORT) {
            udp_47165_any = true;
            if app_matches {
                udp_47165_exe = true;
                if covers_profiles {
                    udp_47165_profile = true;
                }
            }
        }
        if port_list_allows(&local_ports, MDNS_PORT) {
            udp_5353_any = true;
            if app_matches {
                udp_5353_exe = true;
                if covers_profiles {
                    udp_5353_profile = true;
                }
            }
        }
        if udp_47165_exe && udp_5353_exe && udp_47165_profile && udp_5353_profile {
            break;
        }
    }

    Ok(FirewallInspection {
        udp_47165_ok: udp_47165_any,
        udp_5353_ok: udp_5353_any,
        exe_path_matches: udp_47165_exe && udp_5353_exe,
        profiles_covered: udp_47165_profile && udp_5353_profile,
        active_profiles,
    })
}

fn parse_netsh_firewall_rules(
    output: &str,
    current_exe: &str,
    active_profiles: u32,
) -> FirewallInspection {
    let mut udp_47165_any = false;
    let mut udp_5353_any = false;
    let mut udp_47165_exe = false;
    let mut udp_5353_exe = false;
    let mut udp_47165_profile = false;
    let mut udp_5353_profile = false;

    for block in output.split("\r\n\r\n").flat_map(|b| b.split("\n\n")) {
        let mut enabled = false;
        let mut inbound = false;
        let mut allow = false;
        let mut udp = false;
        let mut local_ports = String::new();
        let mut program: Option<String> = None;
        let mut profiles = String::new();

        for line in block.lines() {
            let Some((key, val)) = line.split_once(':') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let val = val.trim();
            match key.as_str() {
                "enabled" => enabled = val.eq_ignore_ascii_case("yes"),
                "direction" => inbound = val.eq_ignore_ascii_case("in"),
                "action" => allow = val.eq_ignore_ascii_case("allow"),
                "protocol" => udp = val.eq_ignore_ascii_case("udp") || val == "17",
                "localport" => local_ports = val.to_owned(),
                "program" => program = Some(val.to_owned()),
                "profiles" => profiles = val.to_owned(),
                _ => {}
            }
        }

        if !(enabled && inbound && allow && udp) {
            continue;
        }
        let app_matches = exe_path_matches(program.as_deref(), current_exe);
        let covers_profiles = rule_profiles_cover(parse_netsh_profiles(&profiles), active_profiles);
        if port_list_allows(&local_ports, PORT) {
            udp_47165_any = true;
            if app_matches {
                udp_47165_exe = true;
                if covers_profiles {
                    udp_47165_profile = true;
                }
            }
        }
        if port_list_allows(&local_ports, MDNS_PORT) {
            udp_5353_any = true;
            if app_matches {
                udp_5353_exe = true;
                if covers_profiles {
                    udp_5353_profile = true;
                }
            }
        }
    }

    FirewallInspection {
        udp_47165_ok: udp_47165_any,
        udp_5353_ok: udp_5353_any,
        exe_path_matches: udp_47165_exe && udp_5353_exe,
        profiles_covered: udp_47165_profile && udp_5353_profile,
        active_profiles,
    }
}

fn firewall() -> Check {
    let exe = std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| r"C:\Program Files\omamic\omamic.exe".into());

    let inspection = match inspect_firewall_com(&exe) {
        Ok(result) => result,
        Err(_) => {
            let active_profiles = netsh_active_profiles();
            Command::new("netsh")
                .args([
                    "advfirewall",
                    "firewall",
                    "show",
                    "rule",
                    "name=all",
                    "verbose",
                ])
                .output()
                .ok()
                .filter(|out| out.status.success())
                .map(|out| {
                    parse_netsh_firewall_rules(
                        &String::from_utf8_lossy(&out.stdout),
                        &exe,
                        active_profiles,
                    )
                })
                .unwrap_or(FirewallInspection {
                    udp_47165_ok: false,
                    udp_5353_ok: false,
                    exe_path_matches: false,
                    profiles_covered: false,
                    active_profiles,
                })
        }
    };

    evaluate_firewall_state(
        inspection.udp_47165_ok,
        inspection.udp_5353_ok,
        inspection.exe_path_matches,
        inspection.profiles_covered,
        &profile_mask_label(inspection.active_profiles),
        &exe,
    )
}

fn network_profile() -> Check {
    let label = "network profile";
    match is_public_network_active() {
        Ok(true) => Check::warn(
            label,
            "active network profile is Public; Windows Firewall may block phone discovery",
            "switch your Wi-Fi profile to Private (run: start ms-settings:network-wifi)",
        ),
        Ok(false) => Check::pass(label, "Private/Domain network profile active"),
        Err(error) => Check::warn(
            label,
            format!("could not inspect network profile ({error})"),
            "ensure Wi-Fi profile is set to Private (run: start ms-settings:network-wifi)",
        ),
    }
}

fn is_public_network_active() -> windows::core::Result<bool> {
    let _com = ComGuard::init();
    // SAFETY: standard COM `NetworkListManager` instantiation.
    let manager: INetworkListManager =
        unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) }?;
    // SAFETY: returns enumerator of connected networks.
    let networks = unsafe { manager.GetNetworks(NLM_ENUM_NETWORK_CONNECTED) }?;

    loop {
        let mut item: [Option<INetwork>; 1] = [None];
        let mut fetched = 0u32;
        // SAFETY: `item` has room for 1 `INetwork` and `fetched` is a valid out pointer.
        let hr = unsafe { networks.Next(&mut item, Some(&mut fetched)) };
        if hr.is_err() || fetched == 0 {
            break;
        }
        if let Some(net) = item[0].take() {
            // SAFETY: valid `INetwork` COM pointer.
            let cat = unsafe { net.GetCategory() }?;
            if cat == NLM_NETWORK_CATEGORY_PUBLIC {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn run_wasapi_soak() -> (Check, SoakReport) {
    let label = "WASAPI audio soak";
    let fix = "ensure a non-VB-CABLE speaker/headphone output is connected and Audiosrv is running";
    let start = Instant::now();

    match run_wasapi_soak_inner() {
        Ok(report) => {
            if report.callbacks > 0 && report.stalls == 0 {
                let check = Check::pass(
                    label,
                    format!(
                        "{} callbacks in {} ms, avg quantum {} frames, 0 stalls",
                        report.callbacks, report.duration_ms, report.avg_quantum_frames
                    ),
                );
                (check, report)
            } else if report.callbacks == 0 {
                let check = Check::fail(
                    label,
                    format!(
                        "0 audio callbacks observed over {} ms (WASAPI loopback did not pump)",
                        report.duration_ms
                    ),
                    fix,
                );
                (check, report)
            } else {
                let check = Check::fail(
                    label,
                    format!(
                        "{} stall(s) > {} ms detected ({} callbacks in {} ms, avg quantum {} frames)",
                        report.stalls,
                        SOAK_STALL_THRESHOLD.as_millis(),
                        report.callbacks,
                        report.duration_ms,
                        report.avg_quantum_frames
                    ),
                    fix,
                );
                (check, report)
            }
        }
        Err(error) => {
            let report = SoakReport {
                backend: "WASAPI",
                duration_ms: start.elapsed().as_millis() as u64,
                callbacks: 0,
                stalls: 0,
                avg_quantum_frames: 0,
            };
            let check = Check::fail(label, format!("WASAPI soak failed: {error}"), fix);
            (check, report)
        }
    }
}

fn run_wasapi_soak_inner() -> Result<SoakReport, Box<dyn std::error::Error>> {
    let _com = ComGuard::init();
    let _mmcss = crate::platform::pro_audio_thread();

    let mut capture = Capture::open(&Route::Mirror { name: None })?;
    let (mut producer, mut consumer) = rtrb::RingBuffer::<Captured>::new(CAPACITY * 2);
    capture.set_active(true)?;

    let start = Instant::now();
    let mut last_callback: Option<Instant> = None;
    let mut callbacks = 0u64;
    let mut stalls = 0u64;
    let mut total_frames = 0u64;

    while start.elapsed() < SOAK_DURATION {
        let _ = capture
            .event
            .wait_for_event(wasapi_policy::LOOPBACK_WAIT_TIMEOUT_MS);
        capture.drain(&mut producer)?;
        let mut drained = 0u64;
        while consumer.pop().is_ok() {
            drained += 1;
        }
        if drained > 0 {
            let now = Instant::now();
            if let Some(prev) = last_callback
                && now.duration_since(prev) > SOAK_STALL_THRESHOLD
            {
                stalls += 1;
            }
            last_callback = Some(now);
            callbacks += 1;
            total_frames += drained;
        }
    }

    let _ = capture.set_active(false);
    let avg_quantum_frames = total_frames.checked_div(callbacks).unwrap_or(0) as u32;

    Ok(SoakReport {
        backend: "WASAPI",
        duration_ms: start.elapsed().as_millis() as u64,
        callbacks,
        stalls,
        avg_quantum_frames,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_list_matches_exact_ranges_and_wildcards() {
        assert!(port_list_allows("47165", PORT));
        assert!(port_list_allows("5353, 47165", PORT));
        assert!(port_list_allows("47160-47170", PORT));
        assert!(port_list_allows("*", MDNS_PORT));
        assert!(port_list_allows("Any", PORT));
        assert!(!port_list_allows("80,443", PORT));
        assert!(!port_list_allows("", MDNS_PORT));
    }

    #[test]
    fn exe_path_matches_ignores_case_quotes_and_extended_prefix() {
        let current = r"C:\Program Files\omamic\omamic.exe";
        assert!(exe_path_matches(
            Some(r#""c:\program files\omamic\OMAMIC.EXE""#),
            current
        ));
        assert!(exe_path_matches(
            Some(r"\\?\C:\Program Files\omamic\omamic.exe"),
            current
        ));
        assert!(!exe_path_matches(Some(r"C:\Old\omamic.exe"), current));
        assert!(!exe_path_matches(None, current));
    }

    #[test]
    fn netsh_parser_detects_matching_stale_and_profile_mismatched_rules() {
        let exe = r"C:\Program Files\omamic\omamic.exe";
        let ok = "\
Rule Name: omamic UDP\r\n\
Enabled: Yes\r\n\
Direction: In\r\n\
Action: Allow\r\n\
Protocol: UDP\r\n\
LocalPort: 47165\r\n\
Profiles: Private,Domain\r\n\
Program: c:\\program files\\omamic\\omamic.exe\r\n\
\r\n\
Rule Name: omamic mDNS\r\n\
Enabled: Yes\r\n\
Direction: In\r\n\
Action: Allow\r\n\
Protocol: UDP\r\n\
LocalPort: 5353\r\n\
Profiles: Private,Domain\r\n\
Program: C:\\Program Files\\omamic\\omamic.exe\r\n";
        let parsed = parse_netsh_firewall_rules(ok, exe, FW_PROFILE_PRIVATE | FW_PROFILE_DOMAIN);
        assert_eq!(
            parsed,
            FirewallInspection {
                udp_47165_ok: true,
                udp_5353_ok: true,
                exe_path_matches: true,
                profiles_covered: true,
                active_profiles: FW_PROFILE_PRIVATE | FW_PROFILE_DOMAIN,
            }
        );
        let public = parse_netsh_firewall_rules(ok, exe, FW_PROFILE_PUBLIC);
        assert!(!public.profiles_covered);

        let stale = "\
Rule Name: omamic Old\n\
Enabled: Yes\n\
Direction: In\n\
Action: Allow\n\
Protocol: UDP\n\
LocalPort: 47165,5353\n\
Profiles: Private\n\
Program: C:\\Temp\\omamic.exe\n";
        let parsed = parse_netsh_firewall_rules(stale, exe, FW_PROFILE_PRIVATE);
        assert!(parsed.udp_47165_ok);
        assert!(parsed.udp_5353_ok);
        assert!(!parsed.exe_path_matches);
    }

    #[test]
    fn firewall_profile_matcher_requires_active_profiles() {
        assert!(rule_profiles_cover(
            FW_PROFILE_PRIVATE | FW_PROFILE_DOMAIN,
            FW_PROFILE_PRIVATE
        ));
        assert!(rule_profiles_cover(
            FW_PROFILE_PRIVATE | FW_PROFILE_DOMAIN,
            FW_PROFILE_PRIVATE | FW_PROFILE_DOMAIN
        ));
        assert!(!rule_profiles_cover(FW_PROFILE_PRIVATE, FW_PROFILE_PUBLIC));
        assert!(!rule_profiles_cover(FW_PROFILE_PRIVATE, FW_PROFILE_DOMAIN));
        assert!(rule_profiles_cover(0x7, FW_PROFILE_PUBLIC));
        assert_eq!(parse_netsh_profiles("Domain, Private"), 3);
        assert_eq!(parse_netsh_profiles("Any"), 7);
        assert_eq!(profile_mask_label(3), "Domain, Private");
        assert_eq!(parse_netsh_active_profiles("Private Profile Settings:"), 2);
    }
}
