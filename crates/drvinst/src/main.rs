//! Zero-reboot SetupAPI installer and uninstaller for the `omamic-vad`
//! virtual microphone driver (`ROOT\omamic_vad`).
//!
//!     omamic-drvinst install <path-to-inf>
//!     omamic-drvinst uninstall

use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub const HARDWARE_ID: &str = r"ROOT\omamic_vad";
pub const DEVNODE_INSTANCE: &str = r"ROOT\MEDIA\omamic_vad";
pub const INF_NAME: &str = "omamic-vad.inf";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Install(PathBuf),
    Uninstall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallAction {
    UpdateInPlace,
    CreateAndBind,
}

/// Parses CLI arguments for `omamic-drvinst`.
pub fn parse_args(args: &[String]) -> Result<Command, &'static str> {
    match args {
        [verb, inf] if verb == "install" && !inf.trim().is_empty() => {
            Ok(Command::Install(PathBuf::from(inf)))
        }
        [verb] if verb == "uninstall" => Ok(Command::Uninstall),
        _ => Err("usage: omamic-drvinst install <path-to-inf> | omamic-drvinst uninstall"),
    }
}

/// Chooses whether to update an existing `ROOT\omamic_vad` devnode in-place or
/// create a fresh root-enumerated devnode first.
pub fn install_action(existing_nodes: usize) -> InstallAction {
    if existing_nodes > 0 {
        InstallAction::UpdateInPlace
    } else {
        InstallAction::CreateAndBind
    }
}

/// Decodes a Windows `REG_MULTI_SZ` UTF-16 buffer into non-empty strings.
pub fn parse_multi_sz(units: &[u16]) -> Vec<String> {
    units
        .split(|&ch| ch == 0)
        .take_while(|slice| !slice.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// Returns true if any entry in a `REG_MULTI_SZ` buffer matches `target`
/// case-insensitively.
pub fn has_hardware_id(units: &[u16], target: &str) -> bool {
    parse_multi_sz(units)
        .iter()
        .any(|id| id.eq_ignore_ascii_case(target))
}

/// Extracts `oemXX.inf` published driver names matching `original_name` from
/// `pnputil /enum-drivers` output.
pub fn parse_pnputil_oem_infs(stdout: &str, original_name: &str) -> Vec<String> {
    let mut matches = Vec::new();
    let mut current_published: Option<String> = None;
    let mut current_original: Option<String> = None;

    let flush =
        |published: &mut Option<String>, original: &mut Option<String>, out: &mut Vec<String>| {
            if let (Some(pub_name), Some(orig_name)) = (published.take(), original.take())
                && orig_name.eq_ignore_ascii_case(original_name)
            {
                out.push(pub_name);
            }
            *published = None;
            *original = None;
        };

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            flush(&mut current_published, &mut current_original, &mut matches);
            continue;
        }
        if let Some((_, value)) = line.split_once(':') {
            let key = line.split(':').next().unwrap_or("").trim();
            let value = value.trim();
            if key.eq_ignore_ascii_case("Published Name") {
                current_published = Some(value.to_owned());
            } else if key.eq_ignore_ascii_case("Original Name") {
                let file_name = Path::new(value)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(value);
                current_original = Some(file_name.to_owned());
            }
        }
    }
    flush(&mut current_published, &mut current_original, &mut matches);
    matches
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::process::Command as ProcessCommand;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, DIF_REGISTERDEVICE, DIF_REMOVE,
        DIGCF_ALLCLASSES, GUID_DEVCLASS_MEDIA, HDEVINFO, INSTALLFLAG_FORCE, SP_DEVINFO_DATA,
        SPDRP_HARDWAREID, SetupDiCallClassInstaller, SetupDiCreateDeviceInfoList,
        SetupDiCreateDeviceInfoW, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
        SetupDiGetClassDevsW, SetupDiGetDeviceRegistryPropertyW, SetupDiSetDeviceRegistryPropertyW,
        UpdateDriverForPlugAndPlayDevicesW,
    };
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn wide_path(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn drop_list(list: HDEVINFO) {
        // SAFETY: `list` was returned by SetupDiCreateDeviceInfoList or SetupDiGetClassDevsW
        // in this process and is not used afterwards.
        let _ = unsafe { SetupDiDestroyDeviceInfoList(list) };
    }

    fn fail(step: &'static str) -> ExitCode {
        // SAFETY: GetLastError reads the calling thread's last Win32 error.
        let error = unsafe { GetLastError() };
        eprintln!("omamic-drvinst: {step} failed (Win32 error {error:#010x})");
        ExitCode::FAILURE
    }

    fn empty_dev_info() -> SP_DEVINFO_DATA {
        SP_DEVINFO_DATA {
            cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        }
    }

    fn device_has_hardware_id(list: HDEVINFO, dev_info: &SP_DEVINFO_DATA, target: &str) -> bool {
        let mut required = 0u32;
        // SAFETY: querying required byte length with a null buffer.
        let _ = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                list,
                dev_info,
                SPDRP_HARDWAREID,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                &mut required,
            )
        };
        // SAFETY: reads thread-local Win32 error set by the property query.
        if unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER || required == 0 {
            return false;
        }
        let mut buf = vec![0u16; (required as usize).div_ceil(2)];
        // SAFETY: `buf` is at least `required` bytes long and writable.
        let ok = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                list,
                dev_info,
                SPDRP_HARDWAREID,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                (buf.len() * 2) as u32,
                &mut required,
            )
        };
        if ok == 0 {
            return false;
        }
        has_hardware_id(&buf, target)
    }

    fn count_existing_nodes() -> Result<usize, ExitCode> {
        let enumerator = wide("ROOT");
        // SAFETY: `enumerator` is NUL-terminated; null hwndParent.
        let list = unsafe {
            SetupDiGetClassDevsW(
                std::ptr::null(),
                enumerator.as_ptr(),
                std::ptr::null_mut(),
                DIGCF_ALLCLASSES,
            )
        };
        if list == -1 {
            return Err(fail("enumerate ROOT devices"));
        }
        let mut count = 0usize;
        let mut index = 0u32;
        loop {
            let mut dev_info = empty_dev_info();
            // SAFETY: `list` is valid and `dev_info.cbSize` is initialized.
            let ok = unsafe { SetupDiEnumDeviceInfo(list, index, &mut dev_info) };
            if ok == 0 {
                break;
            }
            if device_has_hardware_id(list, &dev_info, HARDWARE_ID) {
                count += 1;
            }
            index += 1;
        }
        drop_list(list);
        Ok(count)
    }

    fn next_free_instance_id() -> Option<String> {
        let candidates = std::iter::once(DEVNODE_INSTANCE.to_owned())
            .chain((1..1000u32).map(|n| format!("{DEVNODE_INSTANCE}_{n:04}")));
        for candidate in candidates {
            let id = wide(&candidate);
            let mut devinst = 0u32;
            // SAFETY: `id` is NUL-terminated and `devinst` is a valid out pointer.
            let status =
                unsafe { CM_Locate_DevNodeW(&mut devinst, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) };
            if status != 0 {
                return Some(candidate);
            }
        }
        None
    }

    fn absolute_inf(inf_path: &Path) -> std::io::Result<PathBuf> {
        let resolved = if inf_path.is_absolute() {
            inf_path.to_path_buf()
        } else {
            std::env::current_dir()?.join(inf_path)
        };
        let canonical = std::fs::canonicalize(&resolved).unwrap_or(resolved);
        let text = canonical.to_string_lossy();
        if let Some(stripped) = text.strip_prefix(r"\\?\") {
            Ok(PathBuf::from(stripped))
        } else {
            Ok(canonical)
        }
    }

    pub fn install(inf_path: &Path) -> ExitCode {
        let inf_abs = match absolute_inf(inf_path) {
            Ok(path) if path.is_file() => path,
            Ok(path) => {
                eprintln!("omamic-drvinst: INF not found: {}", path.display());
                return ExitCode::FAILURE;
            }
            Err(error) => {
                eprintln!("omamic-drvinst: invalid INF path: {error}");
                return ExitCode::FAILURE;
            }
        };

        let existing = match count_existing_nodes() {
            Ok(count) => count,
            Err(code) => return code,
        };

        if install_action(existing) == InstallAction::CreateAndBind {
            let Some(instance) = next_free_instance_id() else {
                eprintln!("omamic-drvinst: no free ROOT\\MEDIA\\omamic_vad device instance");
                return ExitCode::FAILURE;
            };
            // SAFETY: valid class GUID pointer and null hwndParent.
            let list =
                unsafe { SetupDiCreateDeviceInfoList(&GUID_DEVCLASS_MEDIA, std::ptr::null_mut()) };
            if list == -1 {
                return fail("SetupDiCreateDeviceInfoList");
            }
            let instance_w = wide(&instance);
            let desc_w = wide("omamic Microphone");
            let mut dev_info = empty_dev_info();
            // SAFETY: strings and `dev_info` outlive the SetupDiCreateDeviceInfoW call.
            let created = unsafe {
                SetupDiCreateDeviceInfoW(
                    list,
                    instance_w.as_ptr(),
                    &GUID_DEVCLASS_MEDIA,
                    desc_w.as_ptr(),
                    std::ptr::null_mut(),
                    0,
                    &mut dev_info,
                )
            };
            if created == 0 {
                drop_list(list);
                return fail("SetupDiCreateDeviceInfoW");
            }

            let mut hw_ids: Vec<u16> = HARDWARE_ID.encode_utf16().collect();
            hw_ids.push(0);
            hw_ids.push(0);
            // SAFETY: `hw_ids` is a double-NUL-terminated REG_MULTI_SZ buffer.
            let set_prop = unsafe {
                SetupDiSetDeviceRegistryPropertyW(
                    list,
                    &mut dev_info,
                    SPDRP_HARDWAREID,
                    hw_ids.as_ptr().cast(),
                    (hw_ids.len() * 2) as u32,
                )
            };
            if set_prop == 0 {
                drop_list(list);
                return fail("SetupDiSetDeviceRegistryPropertyW(SPDRP_HARDWAREID)");
            }

            // SAFETY: `list` and `dev_info` describe the newly created devnode.
            let registered =
                unsafe { SetupDiCallClassInstaller(DIF_REGISTERDEVICE, list, &dev_info) };
            drop_list(list);
            if registered == 0 {
                return fail("SetupDiCallClassInstaller(DIF_REGISTERDEVICE)");
            }
        }

        let hw_w = wide(HARDWARE_ID);
        let inf_w = wide_path(&inf_abs);
        let mut reboot_required = 0i32;
        // SAFETY: `hw_w`, `inf_w`, and `reboot_required` are valid for this call.
        let updated = unsafe {
            UpdateDriverForPlugAndPlayDevicesW(
                std::ptr::null_mut(),
                hw_w.as_ptr(),
                inf_w.as_ptr(),
                INSTALLFLAG_FORCE,
                &mut reboot_required,
            )
        };
        if updated == 0 {
            return fail("UpdateDriverForPlugAndPlayDevicesW");
        }
        if reboot_required != 0 {
            eprintln!(
                "omamic-drvinst: warning: Windows unexpectedly reported reboot_required=TRUE"
            );
        }
        println!(
            "omamic-drvinst: installed {} from {} (reboot_required={})",
            HARDWARE_ID,
            inf_abs.display(),
            reboot_required != 0
        );
        ExitCode::SUCCESS
    }

    pub fn uninstall() -> ExitCode {
        let enumerator = wide("ROOT");
        // SAFETY: `enumerator` is NUL-terminated; null hwndParent.
        let list = unsafe {
            SetupDiGetClassDevsW(
                std::ptr::null(),
                enumerator.as_ptr(),
                std::ptr::null_mut(),
                DIGCF_ALLCLASSES,
            )
        };
        if list == -1 {
            return fail("enumerate ROOT devices for removal");
        }
        let mut removed_count = 0usize;
        let mut index = 0u32;
        loop {
            let mut dev_info = empty_dev_info();
            // SAFETY: `list` is valid and `dev_info.cbSize` is initialized.
            let ok = unsafe { SetupDiEnumDeviceInfo(list, index, &mut dev_info) };
            if ok == 0 {
                break;
            }
            if device_has_hardware_id(list, &dev_info, HARDWARE_ID) {
                // SAFETY: `dev_info` belongs to `list` and is removed live.
                let removed = unsafe { SetupDiCallClassInstaller(DIF_REMOVE, list, &dev_info) };
                if removed == 0 {
                    drop_list(list);
                    return fail("SetupDiCallClassInstaller(DIF_REMOVE)");
                }
                removed_count += 1;
            }
            index += 1;
        }
        drop_list(list);

        if let Ok(output) = ProcessCommand::new("pnputil").arg("/enum-drivers").output() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for oem_inf in parse_pnputil_oem_infs(&stdout, INF_NAME) {
                let status = ProcessCommand::new("pnputil")
                    .args(["/delete-driver", &oem_inf, "/force"])
                    .status();
                match status {
                    Ok(s) if s.success() => {
                        println!("omamic-drvinst: deleted driver package {oem_inf}");
                    }
                    Ok(s) => {
                        eprintln!(
                            "omamic-drvinst: warning: pnputil /delete-driver {oem_inf} exited with {s}"
                        );
                    }
                    Err(error) => {
                        eprintln!(
                            "omamic-drvinst: warning: failed to run pnputil for {oem_inf}: {error}"
                        );
                    }
                }
            }
        }

        println!("omamic-drvinst: removed {removed_count} device node(s) for {HARDWARE_ID}");
        ExitCode::SUCCESS
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match parse_args(&args) {
        Ok(cmd) => cmd,
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::FAILURE;
        }
    };

    #[cfg(windows)]
    {
        match command {
            Command::Install(inf_path) => win::install(&inf_path),
            Command::Uninstall => win::uninstall(),
        }
    }

    #[cfg(not(windows))]
    {
        let _ = command;
        eprintln!("omamic-drvinst: Windows-only utility");
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_install_and_uninstall_arguments() {
        assert_eq!(
            parse_args(&[
                "install".into(),
                r"C:\Program Files\omamic\driver\omamic-vad.inf".into()
            ]),
            Ok(Command::Install(PathBuf::from(
                r"C:\Program Files\omamic\driver\omamic-vad.inf"
            )))
        );
        assert_eq!(parse_args(&["uninstall".into()]), Ok(Command::Uninstall));
        assert!(parse_args(&[]).is_err());
        assert!(parse_args(&["install".into()]).is_err());
        assert!(parse_args(&["install".into(), "   ".into()]).is_err());
        assert!(parse_args(&["uninstall".into(), "extra".into()]).is_err());
        assert!(parse_args(&["unknown".into()]).is_err());
    }

    #[test]
    fn install_is_idempotent_when_devnode_already_exists() {
        assert_eq!(install_action(0), InstallAction::CreateAndBind);
        assert_eq!(install_action(1), InstallAction::UpdateInPlace);
        assert_eq!(install_action(2), InstallAction::UpdateInPlace);
    }

    #[test]
    fn multi_sz_hardware_id_matching_is_case_insensitive() {
        let mut units: Vec<u16> = r"ROOT\Other".encode_utf16().collect();
        units.push(0);
        units.extend(r"root\OMAMIC_VAD".encode_utf16());
        units.push(0);
        units.push(0);

        assert_eq!(
            parse_multi_sz(&units),
            vec![r"ROOT\Other", r"root\OMAMIC_VAD"]
        );
        assert!(has_hardware_id(&units, HARDWARE_ID));
        assert!(!has_hardware_id(&units, r"ROOT\Missing"));
    }

    #[test]
    fn extracts_matching_published_oem_infs_from_pnputil_output() {
        let sample = "\
Microsoft PnP Utility

Published Name:     oem12.inf
Original Name:      other.inf
Provider Name:      Other
Class Name:         MEDIA

Published Name:     oem44.inf
Original Name:      omamic-vad.inf
Provider Name:      omamic
Class Name:         MEDIA

Published Name:     oem51.inf
Original Name:      OMAMIC-VAD.INF
Provider Name:      omamic
";
        assert_eq!(
            parse_pnputil_oem_infs(sample, INF_NAME),
            vec!["oem44.inf", "oem51.inf"]
        );
    }
}
