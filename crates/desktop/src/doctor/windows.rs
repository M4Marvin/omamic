use super::common::{Check, Verdict};
use omamic_core::protocol::PORT;
use std::process::{Command, ExitCode};
use windows::Win32::Networking::NetworkListManager::{
    INetwork, INetworkListManager, NLM_ENUM_NETWORK_CONNECTED, NLM_NETWORK_CATEGORY_PUBLIC,
    NetworkListManager,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GETIDLIST_FILTER_ENUMERATOR, CM_Get_DevNode_PropertyW, CM_Get_DevNode_Status,
    CM_Get_Device_ID_List_SizeW, CM_Get_Device_ID_ListW, CM_LOCATE_DEVNODE_NORMAL,
    CM_Locate_DevNodeW, CR_BUFFER_SMALL, CR_SUCCESS, DN_HAS_PROBLEM,
};
use windows_sys::Win32::Devices::Properties::{
    DEVPKEY_Device_HardwareIds, DEVPKEY_Device_ProblemCode, DEVPROPTYPE,
};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};

const MIC_CONSENT_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
const MIC_NONPACKAGED_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone\NonPackaged";
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const OMAMIC_VAD_HWID: &str = r"ROOT\omamic_vad";

#[derive(Debug, Clone)]
pub struct Readiness {
    pub mic_ready: bool,
    pub mic_label: String,
    pub network_ready: bool,
    pub network_label: String,
}

pub fn readiness() -> Readiness {
    let mic = virtual_mic();
    let net = network_profile();
    let mic_ready = matches!(mic.verdict, Verdict::Pass);
    let mic_label = if mic_ready {
        "omamic Microphone ready".into()
    } else if matches!(mic.verdict, Verdict::Warn) {
        "Using fallback mic".into()
    } else {
        "Driver issue".into()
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

pub(crate) fn run() -> Result<ExitCode, Box<dyn std::error::Error>> {
    println!("omamic doctor (v{})", env!("CARGO_PKG_VERSION"));
    let checks = [
        service(),
        autostart(),
        virtual_mic(),
        mic_privacy(),
        Check::models(),
        firewall(),
        network_profile(),
    ];
    let broken = checks.iter().any(Check::failed);
    for check in checks {
        check.print();
    }
    if !broken {
        println!("everything checks out: open the omamic app on your phone and scan the QR code");
    }
    Ok(if broken {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// Evaluates the Windows Microphone Privacy ConsentStore registry `Value` entries
/// for `microphone` and `microphone\NonPackaged`.
pub fn evaluate_mic_privacy(main: Option<&str>, non_packaged: Option<&str>) -> Check {
    let label = "microphone privacy";
    let denied = |value: Option<&str>| value.is_some_and(|v| v.trim().eq_ignore_ascii_case("Deny"));
    if denied(main) || denied(non_packaged) {
        Check::fail(
            label,
            "Windows Microphone Privacy blocks desktop apps from accessing microphones",
            r#"Enable "Let desktop apps access your microphone" (run: start ms-settings:privacy-microphone)"#,
        )
    } else {
        Check::pass(label, "desktop apps are allowed to access microphones")
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn read_hkcu_string(subkey: &str, value_name: &str) -> Option<String> {
    let subkey_w = wide(subkey);
    let value_w = wide(value_name);
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: `subkey_w` is NUL-terminated and `key` receives the opened handle.
    let opened =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey_w.as_ptr(), 0, KEY_READ, &mut key) };
    if opened != ERROR_SUCCESS || key.is_null() {
        return None;
    }

    let mut bytes = 0u32;
    let mut reg_type = 0u32;
    // SAFETY: queries byte length for `value_w` on `key`.
    let sized = unsafe {
        RegQueryValueExW(
            key,
            value_w.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            std::ptr::null_mut(),
            &mut bytes,
        )
    };
    if sized != ERROR_SUCCESS || bytes == 0 || reg_type != RRF_RT_REG_SZ {
        // Check REG_SZ / REG_EXPAND_SZ (1 or 2) if RRF_RT_REG_SZ differs from REG_SZ=1.
        if sized != ERROR_SUCCESS || bytes == 0 || (reg_type != 1 && reg_type != 2) {
            // SAFETY: `key` was opened above and is closed once.
            unsafe { RegCloseKey(key) };
            return None;
        }
    }

    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: `buf` is at least `len` writable bytes.
    let status = unsafe {
        RegQueryValueExW(
            key,
            value_w.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    // SAFETY: `key` was opened above and is closed once.
    unsafe { RegCloseKey(key) };
    if status != ERROR_SUCCESS {
        return None;
    }

    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

fn service() -> Check {
    let label = "background agent";
    if crate::devices::daemon_running() {
        Check::pass(label, "running")
    } else {
        Check::warn(
            label,
            "not running right now",
            "launch omamic from the Start menu or run `omamicw.exe`",
        )
    }
}

fn autostart() -> Check {
    let label = "sign-in autostart";
    match read_hkcu_string(RUN_SUBKEY, "omamic") {
        Some(cmd) if !cmd.trim().is_empty() => Check::pass(label, format!("enabled ({cmd})")),
        _ => Check::warn(
            label,
            "not registered in HKCU Run",
            "re-run the omamic installer to restore automatic startup",
        ),
    }
}

fn mic_privacy() -> Check {
    let main = read_hkcu_string(MIC_CONSENT_SUBKEY, "Value");
    let non_packaged = read_hkcu_string(MIC_NONPACKAGED_SUBKEY, "Value");
    evaluate_mic_privacy(main.as_deref(), non_packaged.as_deref())
}

#[derive(Debug, PartialEq, Eq)]
pub enum VadHealth {
    Healthy,
    Problem { code: u32, disabled: bool },
    Missing,
}

fn devnode_hardware_ids(devinst: u32) -> Vec<String> {
    let mut prop_type: DEVPROPTYPE = 0;
    let mut len = 0u32;
    // SAFETY: queries property byte length for `devinst`.
    let status = unsafe {
        CM_Get_DevNode_PropertyW(
            devinst,
            &DEVPKEY_Device_HardwareIds,
            &mut prop_type,
            std::ptr::null_mut(),
            &mut len,
            0,
        )
    };
    if status != CR_BUFFER_SMALL || len == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u16; (len as usize).div_ceil(2)];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: `buf` is sized for `bytes` writable bytes.
    let status = unsafe {
        CM_Get_DevNode_PropertyW(
            devinst,
            &DEVPKEY_Device_HardwareIds,
            &mut prop_type,
            buf.as_mut_ptr().cast(),
            &mut bytes,
            0,
        )
    };
    if status != CR_SUCCESS {
        return Vec::new();
    }
    buf.split(|&c| c == 0)
        .take_while(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

fn devnode_problem_code(devinst: u32) -> Option<u32> {
    let mut prop_type: DEVPROPTYPE = 0;
    let mut code = 0u32;
    let mut len = std::mem::size_of::<u32>() as u32;
    // SAFETY: `code` is a writable 4-byte u32 out buffer.
    let status = unsafe {
        CM_Get_DevNode_PropertyW(
            devinst,
            &DEVPKEY_Device_ProblemCode,
            &mut prop_type,
            std::ptr::addr_of_mut!(code).cast(),
            &mut len,
            0,
        )
    };
    (status == CR_SUCCESS).then_some(code)
}

pub fn check_omamic_vad_health() -> VadHealth {
    let filter = wide("ROOT");
    let mut len = 0u32;
    // SAFETY: queries required WCHAR count for ROOT device IDs.
    let status = unsafe {
        CM_Get_Device_ID_List_SizeW(&mut len, filter.as_ptr(), CM_GETIDLIST_FILTER_ENUMERATOR)
    };
    if status != CR_SUCCESS || len <= 1 {
        return VadHealth::Missing;
    }

    let mut list = vec![0u16; len as usize];
    // SAFETY: `list` has `len` WCHARs as returned above.
    let status = unsafe {
        CM_Get_Device_ID_ListW(
            filter.as_ptr(),
            list.as_mut_ptr(),
            len,
            CM_GETIDLIST_FILTER_ENUMERATOR,
        )
    };
    if status != CR_SUCCESS {
        return VadHealth::Missing;
    }

    let mut found_problem: Option<VadHealth> = None;
    for id_slice in list.split(|&c| c == 0).take_while(|s| !s.is_empty()) {
        let mut wide_id = id_slice.to_vec();
        wide_id.push(0);
        let mut devinst = 0u32;
        // SAFETY: `wide_id` is NUL-terminated and `devinst` is a valid out pointer.
        if unsafe { CM_Locate_DevNodeW(&mut devinst, wide_id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) }
            != CR_SUCCESS
        {
            continue;
        }
        let hwids = devnode_hardware_ids(devinst);
        if !hwids
            .iter()
            .any(|h| h.eq_ignore_ascii_case(OMAMIC_VAD_HWID))
        {
            continue;
        }
        let mut dev_status = 0u32;
        let mut problem = 0u32;
        // SAFETY: `dev_status` and `problem` are valid stack locals.
        let got_status =
            unsafe { CM_Get_DevNode_Status(&mut dev_status, &mut problem, devinst, 0) };
        let prop_problem = devnode_problem_code(devinst);
        let effective_problem = prop_problem.or(
            if got_status == CR_SUCCESS && (dev_status & DN_HAS_PROBLEM) != 0 {
                Some(problem)
            } else {
                None
            },
        );
        match effective_problem {
            Some(code) if code != 0 => {
                found_problem = Some(VadHealth::Problem {
                    code,
                    disabled: code == 22, // CM_PROB_DISABLED
                });
            }
            _ => return VadHealth::Healthy,
        }
    }

    found_problem.unwrap_or(VadHealth::Missing)
}

fn virtual_mic() -> Check {
    let label = "virtual microphone";
    match check_omamic_vad_health() {
        VadHealth::Healthy => {
            if crate::audio::wasapi::vad_interface_present() {
                Check::pass(
                    label,
                    "omamic Microphone (ROOT\\omamic_vad) active and ready",
                )
            } else {
                Check::warn(
                    label,
                    "ROOT\\omamic_vad device node exists, but its audio interface is not active yet",
                    "re-run `omamic-drvinst.exe install \"C:\\Program Files\\omamic\\driver\\omamic-vad.inf\"` as administrator",
                )
            }
        }
        VadHealth::Problem { code: 10, .. } => Check::fail(
            label,
            "omamic Microphone failed to start (Code 10)",
            "run `omamic-drvinst.exe uninstall` then reinstall via the omamic installer (or verify driver signature)",
        ),
        VadHealth::Problem { disabled: true, .. } => Check::fail(
            label,
            "omamic Microphone is disabled in Device Manager (Code 22)",
            "enable omamic Microphone in Device Manager or Windows Sound settings (run: start ms-settings:sound)",
        ),
        VadHealth::Problem { code, .. } => Check::fail(
            label,
            format!("omamic Microphone reported PnP problem code {code}"),
            "re-run the omamic installer as administrator to repair the driver",
        ),
        VadHealth::Missing => {
            if crate::audio::wasapi::vbcable_present() {
                Check::warn(
                    label,
                    "omamic Microphone driver not installed; using VB-CABLE fallback",
                    "re-run the omamic installer to install the native zero-reboot omamic Microphone driver",
                )
            } else {
                Check::fail(
                    label,
                    "omamic Microphone (ROOT\\omamic_vad) is not installed",
                    "run the omamic installer as administrator (or `omamic-drvinst.exe install ...`)",
                )
            }
        }
    }
}

fn firewall() -> Check {
    let label = "firewall";
    let ok = Command::new("netsh")
        .args([
            "advfirewall",
            "firewall",
            "show",
            "rule",
            "name=omamic (UDP 47165)",
        ])
        .output()
        .is_ok_and(|out| out.status.success());
    if ok {
        Check::pass(label, format!("Windows Firewall rule allows UDP {PORT}"))
    } else {
        Check::warn(
            label,
            format!("scoped rule \"omamic (UDP {PORT})\" not found"),
            format!(
                "netsh advfirewall firewall add rule name=\"omamic (UDP {PORT})\" dir=in action=allow program=\"C:\\Program Files\\omamic\\omamic.exe\" protocol=UDP localport={PORT} profile=private,domain"
            ),
        )
    }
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
    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            // SAFETY: balances the successful CoInitializeEx in this function.
            unsafe { CoUninitialize() };
        }
    }

    // SAFETY: initializes COM on this thread (tolerating RPC_E_CHANGED_MODE).
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _guard = hr.is_ok().then_some(ComGuard);

    // SAFETY: standard COM NetworkListManager instantiation.
    let manager: INetworkListManager =
        unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) }?;
    // SAFETY: returns enumerator of connected networks.
    let networks = unsafe { manager.GetNetworks(NLM_ENUM_NETWORK_CONNECTED) }?;

    loop {
        let mut item: [Option<INetwork>; 1] = [None];
        let mut fetched = 0u32;
        // SAFETY: `item` has room for 1 INetwork and `fetched` is a valid out pointer.
        let hr = unsafe { networks.Next(&mut item, Some(&mut fetched)) };
        if hr.is_err() || fetched == 0 {
            break;
        }
        if let Some(net) = item[0].take() {
            // SAFETY: valid INetwork COM pointer.
            let cat = unsafe { net.GetCategory() }?;
            if cat == NLM_NETWORK_CATEGORY_PUBLIC {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_mic_privacy_parser_catches_denied_desktop_or_global_access() {
        let allow_both = evaluate_mic_privacy(Some("Allow"), Some("Allow"));
        assert_eq!(allow_both.verdict, Verdict::Pass);

        let missing = evaluate_mic_privacy(None, None);
        assert_eq!(missing.verdict, Verdict::Pass);

        let deny_non_packaged = evaluate_mic_privacy(Some("Allow"), Some("Deny"));
        assert_eq!(deny_non_packaged.verdict, Verdict::Fail);
        assert!(
            deny_non_packaged
                .fix
                .as_deref()
                .unwrap()
                .contains("ms-settings:privacy-microphone")
        );

        let deny_global = evaluate_mic_privacy(Some("deny"), Some("Allow"));
        assert_eq!(deny_global.verdict, Verdict::Fail);
    }
}
