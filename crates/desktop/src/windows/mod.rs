pub mod audio_policy;
pub mod pairing_window;
pub mod tray;

#[cfg(windows)]
pub(crate) fn load_app_icon(small: bool) -> windows_sys::Win32::UI::WindowsAndMessaging::HICON {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LR_SHARED, LoadImageW, SM_CXICON,
        SM_CXSMICON, SM_CYICON, SM_CYSMICON,
    };

    // SAFETY: queries the current executable module handle.
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    if instance.is_null() {
        return std::ptr::null_mut();
    }
    let (cx, cy) = if small {
        // SAFETY: reads the configured small icon dimensions from user32.
        let cx = unsafe { GetSystemMetrics(SM_CXSMICON) };
        // SAFETY: reads the configured small icon dimensions from user32.
        let cy = unsafe { GetSystemMetrics(SM_CYSMICON) };
        (cx, cy)
    } else {
        // SAFETY: reads the configured large icon dimensions from user32.
        let cx = unsafe { GetSystemMetrics(SM_CXICON) };
        // SAFETY: reads the configured large icon dimensions from user32.
        let cy = unsafe { GetSystemMetrics(SM_CYICON) };
        (cx, cy)
    };
    // Resource ID 1 is the first icon group emitted by winresource from omamic.ico.
    let icon_id = std::ptr::without_provenance::<u16>(1);
    // SAFETY: `instance` owns the embedded icon resource; LR_SHARED keeps the
    // returned handle process-lifetime and valid without DestroyIcon.
    let handle = unsafe {
        LoadImageW(
            instance,
            icon_id,
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR | LR_SHARED,
        )
    };
    handle as HICON
}
