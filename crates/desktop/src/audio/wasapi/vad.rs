//! User-mode interface to the `omamic-vad` virtual microphone kernel driver.
//! Opens `GUID_OMAMIC_VAD_INTERFACE` and feeds 48 kHz mono IEEE float PCM via
//! `DeviceIoControl` paced by a 10 ms high-resolution waitable timer.

use std::ffi::c_void;
use std::io;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW,
    CM_Get_Device_Interface_ListW, CR_BUFFER_SMALL, CR_SUCCESS,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, SetWaitableTimer,
    TIMER_ALL_ACCESS,
};
use windows_sys::core::GUID;

/// {A8B7C2D1-4E5F-4A9B-8C1D-3E2F5A6B7C8D}
pub const GUID_OMAMIC_VAD_INTERFACE: GUID = GUID::from_u128(0xa8b7c2d1_4e5f_4a9b_8c1d_3e2f5a6b7c8d);

const FILE_DEVICE_OMAMIC_VAD: u32 = 0x8471;
const METHOD_BUFFERED: u32 = 0;
const METHOD_NEITHER: u32 = 3;
const FILE_WRITE_DATA: u32 = 0x0002;

const fn ctl_code(device_type: u32, function: u32, method: u32, access: u32) -> u32 {
    (device_type << 16) | (access << 14) | (function << 2) | method
}

const IOCTL_OMAMIC_VAD_WRITE_PCM: u32 = ctl_code(
    FILE_DEVICE_OMAMIC_VAD,
    0x801,
    METHOD_BUFFERED,
    FILE_WRITE_DATA,
);
const IOCTL_OMAMIC_VAD_RESET: u32 = ctl_code(
    FILE_DEVICE_OMAMIC_VAD,
    0x802,
    METHOD_NEITHER,
    FILE_WRITE_DATA,
);

/// 10 ms period at 48 kHz = 480 mono f32 frames.
pub const VAD_QUANTUM_FRAMES: usize = omamic_core::protocol::FRAME;
const VAD_PERIOD_MS: i32 = 10;

pub struct VadSink {
    device: HANDLE,
    timer: HANDLE,
}

// SAFETY: File and waitable timer handles are thread-safe kernel objects owned solely by `VadSink`.
unsafe impl Send for VadSink {}

impl VadSink {
    pub fn open() -> Result<Self, Box<dyn std::error::Error>> {
        let path = find_interface_path()?;
        // SAFETY: `path` is NUL-terminated UTF-16; opens an existing driver interface handle.
        let device = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if device == INVALID_HANDLE_VALUE || device.is_null() {
            return Err(io::Error::last_os_error().into());
        }

        // SAFETY: creates an unnamed synchronization waitable timer.
        let mut timer = unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        if timer.is_null() {
            // SAFETY: fallback without high-resolution flag for older Windows builds.
            timer = unsafe {
                CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), 0, TIMER_ALL_ACCESS)
            };
        }
        if timer.is_null() {
            let err = io::Error::last_os_error();
            // SAFETY: `device` was opened above and is closed on error.
            unsafe { CloseHandle(device) };
            return Err(err.into());
        }

        let due_100ns: i64 = -(i64::from(VAD_PERIOD_MS) * 10_000);
        // SAFETY: `due_100ns` is a valid stack i64 pointer; periodic 10 ms timer.
        let armed = unsafe {
            SetWaitableTimer(timer, &due_100ns, VAD_PERIOD_MS, None, std::ptr::null(), 0)
        };
        if armed == 0 {
            let err = io::Error::last_os_error();
            // SAFETY: closes both handles allocated above.
            unsafe { CloseHandle(timer) };
            // SAFETY: closes device handle allocated above.
            unsafe { CloseHandle(device) };
            return Err(err.into());
        }

        Ok(Self { device, timer })
    }

    pub fn timer_handle(&self) -> HANDLE {
        self.timer
    }

    pub fn write_pcm_bytes(&self, mono_le_f32: &[u8]) -> io::Result<()> {
        if mono_le_f32.is_empty() {
            return Ok(());
        }
        let mut returned = 0u32;
        // SAFETY: `self.device` is open and `mono_le_f32` is valid for the synchronous IOCTL.
        let ok = unsafe {
            DeviceIoControl(
                self.device,
                IOCTL_OMAMIC_VAD_WRITE_PCM,
                mono_le_f32.as_ptr().cast::<c_void>(),
                mono_le_f32.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn reset(&self) {
        let mut returned = 0u32;
        // SAFETY: `self.device` is open; `IOCTL_OMAMIC_VAD_RESET` takes no buffers.
        let _ = unsafe {
            DeviceIoControl(
                self.device,
                IOCTL_OMAMIC_VAD_RESET,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
    }
}

impl Drop for VadSink {
    fn drop(&mut self) {
        self.reset();
        // SAFETY: `self.timer` is owned exclusively by this `VadSink`.
        unsafe { CloseHandle(self.timer) };
        // SAFETY: `self.device` is owned exclusively by this `VadSink`.
        unsafe { CloseHandle(self.device) };
    }
}

pub fn interface_present() -> bool {
    find_interface_path().is_ok()
}

fn find_interface_path() -> Result<Vec<u16>, Box<dyn std::error::Error>> {
    let mut len = 0u32;
    // SAFETY: queries required buffer length in WCHARs for present interfaces.
    let status = unsafe {
        CM_Get_Device_Interface_List_SizeW(
            &mut len,
            &GUID_OMAMIC_VAD_INTERFACE,
            std::ptr::null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if status != CR_SUCCESS || len <= 1 {
        return Err("omamic-vad device interface is not active".into());
    }

    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` holds `len` WCHARs as returned by `CM_Get_Device_Interface_List_SizeW`.
    let status = unsafe {
        CM_Get_Device_Interface_ListW(
            &GUID_OMAMIC_VAD_INTERFACE,
            std::ptr::null(),
            buf.as_mut_ptr(),
            len,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if status == CR_BUFFER_SMALL || status != CR_SUCCESS {
        return Err("omamic-vad device interface enumeration failed".into());
    }

    let first_end = buf.iter().position(|&c| c == 0).unwrap_or(0);
    if first_end == 0 {
        return Err("omamic-vad device interface is not registered".into());
    }
    buf.truncate(first_end + 1);
    Ok(buf)
}
