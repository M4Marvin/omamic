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
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};

const MIC_CONSENT_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
const MIC_NONPACKAGED_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone\NonPackaged";
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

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
        "VB-CABLE ready".into()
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

/// The executable a Run-key command starts, quoted or bare, with `.exe`
/// matched case-insensitively and the classic environment variables an
/// installer may have left inside the path expanded.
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

fn mic_privacy() -> Check {
    let main = read_hkcu_string(MIC_CONSENT_SUBKEY, "Value");
    let non_packaged = read_hkcu_string(MIC_NONPACKAGED_SUBKEY, "Value");
    evaluate_mic_privacy(main.as_deref(), non_packaged.as_deref())
}

fn virtual_mic() -> Check {
    let label = "virtual microphone";
    if crate::audio::wasapi::vbcable_present() {
        Check::pass(
            label,
            "VB-CABLE active (select CABLE Output in calling apps)",
        )
    } else {
        Check::fail(
            label,
            "VB-CABLE virtual audio driver is not installed",
            "install VB-CABLE from https://vb-audio.com/Cable/ and restart omamic",
        )
    }
}

fn firewall() -> Check {
    let label = "firewall";
    let rule = format!("omamic (UDP {PORT})");
    let ok = Command::new("netsh")
        .args([
            "advfirewall",
            "firewall",
            "show",
            "rule",
            &format!("name={rule}"),
        ])
        .output()
        .is_ok_and(|out| out.status.success());
    if ok {
        Check::pass(label, format!("Windows Firewall rule allows UDP {PORT}"))
    } else {
        let exe = std::env::current_exe()
            .map(|exe| exe.display().to_string())
            .unwrap_or_else(|_| r"C:\Program Files\omamic\omamic.exe".into());
        Check::warn(
            label,
            format!("scoped rule \"{rule}\" not found"),
            format!(
                "netsh advfirewall firewall add rule name=\"{rule}\" dir=in action=allow program=\"{exe}\" protocol=UDP localport={PORT} profile=private,domain"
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
