//! Installs the virtual microphone device without a reboot, the way
//! VB-CABLE's own setup does: virtual audio drivers have no hardware to
//! trigger Plug and Play, so staging an INF alone never creates the
//! microphone. The helper creates the root-enumerated device node itself,
//! then binds the driver to it live.
//!
//!     omamic-drvinst install <hardware-id> <inf-path> [device-id-prefix]
//!     omamic-drvinst remove <device-instance-id>
//!
//! For VB-CABLE: `omamic-drvinst install VBAudioVACWDM "C:\Program
//! Files\VB\CABLE\vbMmeCable64_win10.inf"`. Needs administrator rights.
//! Exit code 0 on success, 1 on failure, 2 when a reboot is required.

#![cfg(windows)]

use std::process::ExitCode;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_ID_Size, CM_Get_Device_IDW, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW,
    DIF_REGISTERDEVICE, DIF_REMOVE, GUID_DEVCLASS_MEDIA, INSTALLFLAG_FORCE, SP_DEVINFO_DATA,
    SPDRP_HARDWAREID, SetupDiCallClassInstaller, SetupDiCreateDeviceInfoList,
    SetupDiCreateDeviceInfoW, SetupDiDestroyDeviceInfoList, SetupDiOpenDeviceInfoW,
    SetupDiSetDeviceRegistryPropertyW, UpdateDriverForPlugAndPlayDevicesW,
};
use windows_sys::Win32::Foundation::GetLastError;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Drops a device information list; nothing can be done if it fails.
fn drop_list(list: isize) {
    // SAFETY: the list was created by this process and is not shared.
    let _ = unsafe { SetupDiDestroyDeviceInfoList(list) };
}

/// Reads the device instance id of a freshly created or opened node, for
/// the log and for uninstalling later.
fn instance_id(dev_inst: u32) -> Option<String> {
    let mut len = 0;
    // SAFETY: len is written by the call.
    let sized = unsafe { CM_Get_Device_ID_Size(&mut len, dev_inst, 0) };
    if sized != 0 || len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: buf is sized to the length the first call reported and is
    // only read from after the call.
    let filled = unsafe { CM_Get_Device_IDW(dev_inst, buf.as_mut_ptr(), len, 0) };
    if filled != 0 {
        return None;
    }
    let units: &[u16] = &buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())];
    String::from_utf16_lossy(units).into()
}

/// One line of cause under a label, as doctor does.
fn fail(step: &'static str) -> ExitCode {
    // SAFETY: GetLastError reports the last error of the calling thread.
    let error = unsafe { GetLastError() };
    eprintln!("omamic-drvinst: {step} failed (error {error})");
    ExitCode::FAILURE
}

/// The device node information a step works with.
fn dev_info() -> SP_DEVINFO_DATA {
    SP_DEVINFO_DATA {
        cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    }
}

fn install(hardware_id: &str, inf: &str, prefix: &str) -> ExitCode {
    // Root device nodes take an explicit instance id: this system rejects
    // DICD_GENERATE_ID for them (0xE0000205), so pick the lowest free
    // number under the prefix, as the driver installer would.
    let mut instance = None;
    for number in 0..1000u32 {
        let candidate = format!("{prefix}\\{number:04}");
        let exists = {
            let id = wide(&candidate);
            // SAFETY: id lives for the duration of the call and node is
            // written by it.
            let located = unsafe {
                CM_Locate_DevNodeW(std::ptr::null_mut(), id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL)
            };
            located == 0
        };
        if !exists {
            instance = Some(candidate);
            break;
        }
    }
    let Some(instance) = instance else {
        eprintln!("omamic-drvinst: no free device instance under {prefix:?}");
        return ExitCode::FAILURE;
    };
    // SAFETY: null parent window; the list handle is owned by this function.
    let list = unsafe { SetupDiCreateDeviceInfoList(&GUID_DEVCLASS_MEDIA, std::ptr::null_mut()) };
    if list == -1 {
        return fail("create the device information list");
    }
    let name = wide(&instance);
    let description = wide("omamic virtual microphone");
    let mut dev_info = dev_info();
    // SAFETY: name, description and dev_info live for the duration of the
    // call and dev_info is filled by it.
    let created = unsafe {
        SetupDiCreateDeviceInfoW(
            list,
            name.as_ptr(),
            &GUID_DEVCLASS_MEDIA,
            description.as_ptr(),
            std::ptr::null_mut(),
            0,
            &mut dev_info,
        )
    };
    if created == 0 {
        drop_list(list);
        return fail("create the device node");
    }
    let Some(id) = instance_id(dev_info.DevInst) else {
        drop_list(list);
        return fail("read the new device node");
    };
    // Hardware ids are a REG_MULTI_SZ: each id null-terminated, the list
    // double-null-terminated.
    let mut ids: Vec<u16> = hardware_id.encode_utf16().collect();
    ids.push(0);
    ids.push(0);
    // SAFETY: ids lives for the duration of the call.
    let set = unsafe {
        SetupDiSetDeviceRegistryPropertyW(
            list,
            &mut dev_info,
            SPDRP_HARDWAREID,
            ids.as_ptr().cast(),
            (ids.len() * 2) as u32,
        )
    };
    if set == 0 {
        drop_list(list);
        return fail("set the hardware id");
    }
    // SAFETY: dev_info is owned and registered by the call.
    let registered = unsafe { SetupDiCallClassInstaller(DIF_REGISTERDEVICE, list, &dev_info) };
    if registered == 0 {
        drop_list(list);
        return fail("register the device node");
    }
    let (hardware_id, inf) = (wide(hardware_id), wide(inf));
    let mut reboot = 0;
    // SAFETY: the strings live for the duration of the call and reboot is
    // written by it.
    let bound = unsafe {
        UpdateDriverForPlugAndPlayDevicesW(
            std::ptr::null_mut(),
            hardware_id.as_ptr(),
            inf.as_ptr(),
            INSTALLFLAG_FORCE,
            &mut reboot,
        )
    };
    drop_list(list);
    if bound == 0 {
        return fail("bind the driver");
    }
    println!(
        "omamic: installed {id:?} from {inf:?}; reboot required: {}",
        reboot != 0
    );
    if reboot != 0 {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    }
}

/// Binds a driver to every device whose hardware id matches, for an
/// already-created node or a later rebind after an update.
fn bind(hardware_id: &str, inf: &str) -> ExitCode {
    let (hardware_id, inf) = (wide(hardware_id), wide(inf));
    let mut reboot = 0;
    // SAFETY: the strings live for the duration of the call and reboot is
    // written by it.
    let bound = unsafe {
        UpdateDriverForPlugAndPlayDevicesW(
            std::ptr::null_mut(),
            hardware_id.as_ptr(),
            inf.as_ptr(),
            INSTALLFLAG_FORCE,
            &mut reboot,
        )
    };
    if bound == 0 {
        return fail("bind the driver");
    }
    println!("omamic: driver bound; reboot required: {}", reboot != 0);
    if reboot != 0 {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    }
}

fn remove(instance: &str) -> ExitCode {
    // SAFETY: null parent window; the list handle is owned by this function.
    let list = unsafe { SetupDiCreateDeviceInfoList(&GUID_DEVCLASS_MEDIA, std::ptr::null_mut()) };
    if list == -1 {
        return fail("create the device information list");
    }
    let id = wide(instance);
    let mut dev_info = dev_info();
    // SAFETY: id and dev_info live for the duration of the call and
    // dev_info is filled by it.
    let opened = unsafe {
        SetupDiOpenDeviceInfoW(list, id.as_ptr(), std::ptr::null_mut(), 0, &mut dev_info)
    };
    if opened == 0 {
        drop_list(list);
        return fail("open the device node");
    }
    // SAFETY: dev_info is owned and removed by the call.
    let removed = unsafe { SetupDiCallClassInstaller(DIF_REMOVE, list, &dev_info) };
    drop_list(list);
    if removed == 0 {
        return fail("remove the device node");
    }
    println!("omamic: removed {instance:?}");
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [verb, hardware_id, inf, prefix] if verb == "install" => install(hardware_id, inf, prefix),
        [verb, hardware_id, inf] if verb == "install" => install(hardware_id, inf, "ROOT\\MEDIA"),
        [verb, hardware_id, inf] if verb == "bind" => bind(hardware_id, inf),
        [verb, instance] if verb == "remove" => remove(instance),
        _ => {
            eprintln!(
                "usage: omamic-drvinst install <hardware-id> <inf-path> [device-id-prefix]\n       omamic-drvinst bind <hardware-id> <inf-path>\n       omamic-drvinst remove <device-instance-id>"
            );
            ExitCode::FAILURE
        }
    }
}
