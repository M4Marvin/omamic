use super::pairing_window;
use crate::log::warning;
use crate::ui_state::{PowerEvent, UiState};
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_SELECT,
    NINF_KEY, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, HICON,
    IDI_APPLICATION, IMAGE_ICON, KillTimer, LR_DEFAULTSIZE, LR_LOADFROMFILE, LoadIconW, LoadImageW,
    MF_CHECKED, MF_DISABLED, MF_ENABLED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SW_SHOWNORMAL,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP, WM_CANCELMODE, WM_COMMAND,
    WM_CONTEXTMENU, WM_CREATE, WM_DESTROY, WM_LBUTTONUP, WM_POWERBROADCAST, WM_RBUTTONUP, WM_TIMER,
    WNDCLASSEXW, WS_OVERLAPPED,
};

const PBT_APMSUSPEND: u32 = 4;
const PBT_APMRESUMESUSPEND: u32 = 7;
const PBT_APMRESUMEAUTOMATIC: u32 = 18;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

const WM_TRAY_ICON: u32 = WM_APP + 1;
const WM_TRAY_REFRESH: u32 = WM_APP + 2;
const WM_TRAY_QUIT: u32 = WM_APP + 3;
const TRAY_UID: u32 = 1;
const TIMER_POWER_RESUME: usize = 1;
const POWER_RESUME_SETTLE_MS: u32 = 1500;

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE_NAME: &str = "omamic";

const CMD_MUTE: usize = 1001;
const CMD_PAIR_QR: usize = 1002;
const CMD_DOCTOR: usize = 1003;
const CMD_AUTOSTART: usize = 1004;
const CMD_OPEN_LOGS: usize = 1005;
const CMD_UPDATE: usize = 1006;
const CMD_QUIT: usize = 1007;

static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);

static TRAY_QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn format_tooltip(ui: &UiState) -> String {
    let text = if !ui.mic_available() {
        "omamic · Mic driver missing".to_owned()
    } else if ui.connected_phone().is_some() {
        if ui.is_muted() {
            "omamic · Muted".to_owned()
        } else {
            match (ui.mic_live(), ui.pc_listening()) {
                (true, true) => "omamic · Mic LIVE + PC Audio".to_owned(),
                (true, false) => match ui.rtt_ms() {
                    Some(rtt) => format!("omamic · Mic LIVE · {rtt} ms"),
                    None => "omamic · Mic LIVE".to_owned(),
                },
                (false, true) => "omamic · PC Audio".to_owned(),
                (false, false) => "omamic · Idle".to_owned(),
            }
        }
    } else {
        "omamic · Idle".to_owned()
    };
    text.chars().take(127).collect()
}

struct TrayState {
    ui: Arc<UiState>,
    on_quit: Box<dyn Fn() + Send>,
    taskbar_created: u32,
    custom_icon: Option<HICON>,
    is_v4: bool,
    tray_removed: bool,
}

impl Drop for TrayState {
    fn drop(&mut self) {
        if let Some(icon) = self.custom_icon.take() {
            // SAFETY: destroys only the custom icon owned by `TrayState`.
            unsafe { DestroyIcon(icon) };
        }
    }
}

fn load_custom_tray_icon() -> Option<HICON> {
    let exe = std::env::current_exe().ok()?;
    let icon_path = exe.parent()?.join("omamic.ico");
    if !icon_path.is_file() {
        return None;
    }
    let icon_w = wide(&icon_path.to_string_lossy());
    // SAFETY: loads an owned HICON from `<exe_dir>/omamic.ico`; caller destroys it on drop.
    let handle = unsafe {
        LoadImageW(
            std::ptr::null_mut(),
            icon_w.as_ptr(),
            IMAGE_ICON,
            0,
            0,
            LR_LOADFROMFILE | LR_DEFAULTSIZE,
        )
    };
    (!handle.is_null()).then_some(handle as HICON)
}

pub struct TrayHandle {
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        TRAY_QUIT_REQUESTED.store(true, Ordering::SeqCst);
        let raw = TRAY_HWND.load(Ordering::SeqCst);
        if raw != 0 {
            // SAFETY: a modal TrackPopupMenu would swallow the quit message
            // and leave the thread (and this join) blocked, so cancel it first.
            unsafe { PostMessageW(raw as HWND, WM_CANCELMODE, 0, 0) };
            // SAFETY: asks the tray window thread to exit cleanly.
            unsafe { PostMessageW(raw as HWND, WM_TRAY_QUIT, 0, 0) };
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub fn start(
    ui: Arc<UiState>,
    open_initial_qr: bool,
    check_updates: bool,
    on_quit: impl Fn() + Send + 'static,
) -> TrayHandle {
    let ui_for_cb = Arc::clone(&ui);
    ui_for_cb.set_refresh_callback(move || {
        let raw = TRAY_HWND.load(Ordering::Acquire);
        if raw != 0 {
            // SAFETY: posts refresh to the tray window.
            unsafe { PostMessageW(raw as HWND, WM_TRAY_REFRESH, 0, 0) };
        }
        pairing_window::notify_if_open();
    });

    if check_updates {
        let ui_updates = Arc::clone(&ui);
        let _ = std::thread::Builder::new()
            .name("omamic-update".into())
            .spawn(move || {
                if let Some(info) = crate::update_check::check_once_if_due(true) {
                    ui_updates.set_update_version(Some(info.version));
                }
            });
    }

    TRAY_QUIT_REQUESTED.store(false, Ordering::Release);
    let thread = std::thread::Builder::new()
        .name("omamic-tray".into())
        .spawn(move || run_loop(ui, open_initial_qr, Box::new(on_quit)))
        .map_err(|error| warning!("Windows tray thread failed to start: {error}"))
        .ok();

    TrayHandle { thread }
}

fn run_loop(ui: Arc<UiState>, open_initial_qr: bool, on_quit: Box<dyn Fn() + Send>) {
    let class_name = wide("omamicTrayWindow");
    let title = wide("omamic");
    // SAFETY: queries current module HINSTANCE.
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let icon = crate::windows::load_app_icon(false);
    let icon_sm = crate::windows::load_app_icon(true);

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: icon,
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: icon_sm,
    };
    // SAFETY: registers hidden tray message window class.
    unsafe { RegisterClassExW(&wc) };

    let taskbar_created = wide("TaskbarCreated");
    // SAFETY: registers (or fetches) the Explorer broadcast message id.
    let taskbar_created = unsafe { RegisterWindowMessageW(taskbar_created.as_ptr()) };
    let custom_icon = load_custom_tray_icon();
    let state = Box::into_raw(Box::new(TrayState {
        ui: Arc::clone(&ui),
        on_quit,
        taskbar_created,
        custom_icon,
        is_v4: false,
        tray_removed: false,
    }));

    // SAFETY: creates a top-level hidden `WS_OVERLAPPED` window (NOT `HWND_MESSAGE`)
    // so `WM_POWERBROADCAST` and tray callbacks are delivered reliably.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            state.cast::<c_void>(),
        )
    };
    if hwnd.is_null() {
        // SAFETY: window creation failed, reclaim `state`.
        unsafe { drop(Box::from_raw(state)) };
        return;
    }

    TRAY_HWND.store(hwnd as isize, Ordering::SeqCst);

    if TRAY_QUIT_REQUESTED.load(Ordering::SeqCst) {
        pairing_window::close_if_open();
        // SAFETY: no message loop was entered, so nothing else owns `hwnd`.
        unsafe { DestroyWindow(hwnd) };
        let mut msg = std::mem::MaybeUninit::<MSG>::uninit();
        loop {
            // SAFETY: `msg` is written by the call and read only after.
            let got = unsafe { GetMessageW(msg.as_mut_ptr(), std::ptr::null_mut(), 0, 0) };
            if got <= 0 {
                break;
            }
            // SAFETY: `msg` was initialized by `GetMessageW`.
            unsafe { TranslateMessage(msg.as_ptr()) };
            // SAFETY: `msg` was initialized by `GetMessageW`.
            unsafe { DispatchMessageW(msg.as_ptr()) };
        }
        return;
    }
    // SAFETY: `state` stays alive on this thread until `WM_DESTROY`.
    let is_v4 = add_or_update_tray(hwnd, unsafe { &*state }, true);
    // SAFETY: updates `is_v4` flag on the thread-owned `TrayState`.
    unsafe { (*state).is_v4 = is_v4 };

    if open_initial_qr {
        pairing_window::show_or_focus(&ui);
    }

    let mut msg = std::mem::MaybeUninit::<MSG>::uninit();
    loop {
        // SAFETY: pumps Win32 messages until `WM_QUIT`.
        let ret = unsafe { GetMessageW(msg.as_mut_ptr(), std::ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            break;
        }
        // SAFETY: `msg` was initialized by `GetMessageW`.
        unsafe { TranslateMessage(msg.as_ptr()) };
        // SAFETY: `msg` was initialized by `GetMessageW`.
        unsafe { DispatchMessageW(msg.as_ptr()) };
    }
}

fn add_or_update_tray(hwnd: HWND, state: &TrayState, add: bool) -> bool {
    let icon = match state.custom_icon {
        Some(custom) => custom,
        None => {
            let embedded = crate::windows::load_app_icon(true);
            if embedded.is_null() {
                // SAFETY: loads shared stock application icon; must not be passed to `DestroyIcon`.
                unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) }
            } else {
                embedded
            }
        }
    };
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_ICON,
        hIcon: icon,
        ..Default::default()
    };
    let tip = format_tooltip(&state.ui);
    for (dst, src) in nid.szTip.iter_mut().take(127).zip(tip.encode_utf16()) {
        *dst = src;
    }
    let msg = if add { NIM_ADD } else { NIM_MODIFY };
    // SAFETY: `nid` is fully initialized with valid `hWnd`.
    let ok = unsafe { Shell_NotifyIconW(msg, &nid) };
    if add {
        if ok == 0 {
            return false;
        }
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        // SAFETY: upgrades tray icon callback protocol to `NOTIFYICON_VERSION_4`.
        return unsafe { Shell_NotifyIconW(NIM_SETVERSION, &nid) } != 0;
    }
    state.is_v4
}

fn remove_tray(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        ..Default::default()
    };
    // SAFETY: removes the tray icon on exit.
    unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
}

fn is_autostart_enabled() -> bool {
    let subkey_w = wide(RUN_SUBKEY);
    let value_w = wide(RUN_VALUE_NAME);
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: opens HKCU Run key read-only to check autostart registration.
    let opened =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey_w.as_ptr(), 0, KEY_READ, &mut key) };
    if opened != ERROR_SUCCESS || key.is_null() {
        return false;
    }
    let mut len: u32 = 0;
    let mut reg_type: u32 = 0;
    // SAFETY: queries existence/size of the `omamic` Run value.
    let status = unsafe {
        RegQueryValueExW(
            key,
            value_w.as_ptr(),
            std::ptr::null(),
            &mut reg_type,
            std::ptr::null_mut(),
            &mut len,
        )
    };
    // SAFETY: closes the handle opened by `RegOpenKeyExW`.
    unsafe { RegCloseKey(key) };
    status == ERROR_SUCCESS && len > 0
}

fn set_autostart_enabled(enable: bool) {
    let subkey_w = wide(RUN_SUBKEY);
    let value_w = wide(RUN_VALUE_NAME);
    let mut key: HKEY = std::ptr::null_mut();
    if enable {
        let Ok(current_exe) = std::env::current_exe() else {
            warning!("cannot enable Start on Sign-in: executable path unavailable");
            return;
        };
        let target_exe = current_exe
            .parent()
            .map(|dir| dir.join("omamicw.exe"))
            .filter(|p| p.is_file())
            .unwrap_or(current_exe);
        let command = format!("\"{}\"", target_exe.display());
        let command_w = wide(&command);
        let mut disposition: u32 = 0;
        // SAFETY: opens or creates the current user's Run key for writing.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                std::ptr::null(),
                &mut key,
                &mut disposition,
            )
        };
        if status != ERROR_SUCCESS || key.is_null() {
            warning!("failed to open HKCU Run key (error {status})");
            return;
        }
        let byte_len = (command_w.len() * std::mem::size_of::<u16>()) as u32;
        // SAFETY: writes NUL-terminated UTF-16 command string as `REG_SZ`.
        let set_status = unsafe {
            RegSetValueExW(
                key,
                value_w.as_ptr(),
                0,
                REG_SZ,
                command_w.as_ptr().cast::<u8>(),
                byte_len,
            )
        };
        // SAFETY: closes the handle opened by `RegCreateKeyExW`.
        unsafe { RegCloseKey(key) };
        if set_status != ERROR_SUCCESS {
            warning!("failed to write HKCU Run value (error {set_status})");
        }
    } else {
        // SAFETY: opens HKCU Run key with `KEY_SET_VALUE` to delete `omamic`.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut key,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return;
        }
        if status != ERROR_SUCCESS || key.is_null() {
            warning!("failed to open HKCU Run key for removal (error {status})");
            return;
        }
        // SAFETY: deletes the `omamic` value from HKCU Run.
        let del_status = unsafe { RegDeleteValueW(key, value_w.as_ptr()) };
        // SAFETY: closes the handle opened by `RegOpenKeyExW`.
        unsafe { RegCloseKey(key) };
        if del_status != ERROR_SUCCESS && del_status != ERROR_FILE_NOT_FOUND {
            warning!("failed to remove HKCU Run value (error {del_status})");
        }
    }
}

fn show_context_menu(hwnd: HWND, ui: &UiState) {
    // SAFETY: creates a popup menu destroyed at the end of this function.
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }

    let header = wide(&format_tooltip(ui));
    let connected = ui.connected_phone().is_some();
    let mute_label = wide(if ui.is_muted() { "Unmute" } else { "Mute" });
    let pair_label = wide("Pair Phone...");
    let doctor_label = wide("Run Diagnostics (Doctor)");
    let autostart_label = wide("Start on Sign-in");
    let logs_label = wide("Open Logs Folder");
    let quit_label = wide("Quit omamic");
    let autostart_checked = is_autostart_enabled();

    // SAFETY: appends status header menu item.
    unsafe {
        AppendMenuW(
            menu,
            MF_STRING | MF_DISABLED | MF_GRAYED,
            0,
            header.as_ptr(),
        )
    };
    // SAFETY: appends Mute/Unmute menu item.
    unsafe {
        AppendMenuW(
            menu,
            MF_STRING
                | if connected {
                    MF_ENABLED
                } else {
                    MF_DISABLED | MF_GRAYED
                },
            CMD_MUTE,
            mute_label.as_ptr(),
        )
    };
    // SAFETY: appends separator.
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null()) };
    // SAFETY: appends Pair Phone... menu item.
    unsafe { AppendMenuW(menu, MF_STRING, CMD_PAIR_QR, pair_label.as_ptr()) };
    // SAFETY: appends Run Diagnostics (Doctor) menu item.
    unsafe { AppendMenuW(menu, MF_STRING, CMD_DOCTOR, doctor_label.as_ptr()) };
    // SAFETY: appends Start on Sign-in checkbox menu item.
    unsafe {
        AppendMenuW(
            menu,
            MF_STRING
                | if autostart_checked {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                },
            CMD_AUTOSTART,
            autostart_label.as_ptr(),
        )
    };
    // SAFETY: appends Open Logs Folder menu item.
    unsafe { AppendMenuW(menu, MF_STRING, CMD_OPEN_LOGS, logs_label.as_ptr()) };
    if let Some(ver) = ui.update_version() {
        let upd = wide(&format!("Update available: v{ver} →"));
        // SAFETY: appends Update available menu item.
        unsafe { AppendMenuW(menu, MF_STRING, CMD_UPDATE, upd.as_ptr()) };
    }
    // SAFETY: appends separator.
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null()) };
    // SAFETY: appends Quit omamic menu item.
    unsafe { AppendMenuW(menu, MF_STRING, CMD_QUIT, quit_label.as_ptr()) };

    let mut pt = POINT { x: 0, y: 0 };
    // SAFETY: queries cursor coordinates for menu placement.
    unsafe { GetCursorPos(&mut pt) };
    // SAFETY: required by Win32 so clicking outside closes the tray menu.
    unsafe { SetForegroundWindow(hwnd) };
    // SAFETY: displays modal tray popup menu.
    unsafe {
        TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        );
    }
    // SAFETY: destroys popup menu handle.
    unsafe { DestroyMenu(menu) };
}

fn run_doctor_console() {
    let Ok(current_exe) = std::env::current_exe() else {
        warning!("cannot launch diagnostics: executable path unavailable");
        return;
    };
    let doctor_exe = current_exe
        .parent()
        .map(|dir| dir.join("omamic.exe"))
        .filter(|p| p.is_file())
        .unwrap_or(current_exe);
    let verb = wide("open");
    let exe_w = wide(&doctor_exe.to_string_lossy());
    let args_w = wide("doctor --pause");
    // SAFETY: launches `omamic.exe doctor --pause` directly without `cmd.exe` quoting hacks.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            exe_w.as_ptr(),
            args_w.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn open_logs_folder() {
    let folder = crate::platform::directory().ok().or_else(|| {
        std::env::var_os("LOCALAPPDATA").map(|base| std::path::PathBuf::from(base).join("omamic"))
    });
    let Some(dir) = folder else {
        warning!("cannot open logs folder: LOCALAPPDATA is not set");
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let verb = wide("open");
    let dir_w = wide(&dir.to_string_lossy());
    // SAFETY: opens `%LOCALAPPDATA%\omamic` in File Explorer via ShellExecuteW.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            dir_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn open_releases_page() {
    let verb = wide("open");
    let url = wide(crate::update_check::RELEASES_PAGE_URL);
    // SAFETY: opens the GitHub releases page in the user's browser.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            // SAFETY: `lparam` points to `CREATESTRUCTW`.
            let cs = unsafe {
                &*(lparam as *const windows_sys::Win32::UI::WindowsAndMessaging::CREATESTRUCTW)
            };
            // SAFETY: stores `TrayState` in `GWLP_USERDATA`.
            unsafe {
                SetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                    cs.lpCreateParams as isize,
                );
            }
            0
        }
        WM_TRAY_REFRESH => {
            // SAFETY: retrieves `TrayState`.
            let ptr = unsafe {
                GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                )
            } as *const TrayState;
            if !ptr.is_null() {
                // SAFETY: `ptr` is valid until `WM_DESTROY`.
                let state = unsafe { &*ptr };
                add_or_update_tray(hwnd, state, false);
            }
            0
        }
        WM_TRAY_ICON => {
            let event = (lparam & 0xFFFF) as u32;
            // SAFETY: retrieves `TrayState`.
            let ptr = unsafe {
                GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                )
            } as *const TrayState;
            if !ptr.is_null() {
                // SAFETY: `ptr` is valid until `WM_DESTROY`.
                let state = unsafe { &*ptr };
                let open_menu = if state.is_v4 {
                    matches!(
                        event,
                        WM_CONTEXTMENU | WM_LBUTTONUP | NIN_SELECT | NIN_KEYSELECT
                    )
                } else {
                    matches!(event, WM_RBUTTONUP | WM_LBUTTONUP)
                };
                if open_menu {
                    show_context_menu(hwnd, &state.ui);
                }
            }
            0
        }
        WM_COMMAND => {
            let cmd = wparam & 0xFFFF;
            let mut destroy = false;
            // SAFETY: retrieves `TrayState`.
            let ptr = unsafe {
                GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                )
            } as *mut TrayState;
            if !ptr.is_null() {
                // SAFETY: `ptr` is valid until `WM_DESTROY` and does not outlive this block.
                let state = unsafe { &mut *ptr };
                match cmd {
                    CMD_MUTE => {
                        state.ui.toggle_muted();
                    }
                    CMD_PAIR_QR => {
                        pairing_window::show_or_focus(&state.ui);
                    }
                    CMD_DOCTOR => run_doctor_console(),
                    CMD_AUTOSTART => set_autostart_enabled(!is_autostart_enabled()),
                    CMD_OPEN_LOGS => open_logs_folder(),
                    CMD_UPDATE => open_releases_page(),
                    CMD_QUIT => {
                        if !state.tray_removed {
                            remove_tray(hwnd);
                            state.tray_removed = true;
                        }
                        (state.on_quit)();
                        destroy = true;
                    }
                    _ => {}
                }
            }
            if destroy {
                // SAFETY: destroys tray window after releasing the `TrayState` borrow so `WM_DESTROY` cannot alias it.
                unsafe { DestroyWindow(hwnd) };
            }
            0
        }
        WM_POWERBROADCAST => {
            // SAFETY: retrieves `TrayState`.
            let ptr = unsafe {
                GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                )
            } as *const TrayState;
            if !ptr.is_null() {
                // SAFETY: `ptr` is valid until `WM_DESTROY`.
                let state = unsafe { &*ptr };
                match wparam as u32 {
                    PBT_APMSUSPEND => {
                        // SAFETY: cancels any pending resume settle timer before suspending.
                        unsafe { KillTimer(hwnd, TIMER_POWER_RESUME) };
                        state.ui.send_power_event(PowerEvent::Suspend);
                    }
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
                        // SAFETY: arms settle timer so NICs and USB DACs finish re-enumerating.
                        unsafe { SetTimer(hwnd, TIMER_POWER_RESUME, POWER_RESUME_SETTLE_MS, None) };
                    }
                    _ => {}
                }
            }
            1
        }
        WM_TIMER => {
            if wparam == TIMER_POWER_RESUME {
                // SAFETY: disarm the one-shot resume settle timer before firing resume event.
                unsafe { KillTimer(hwnd, TIMER_POWER_RESUME) };
                // SAFETY: retrieves `TrayState`.
                let ptr = unsafe {
                    GetWindowLongPtrW(
                        hwnd,
                        windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                    )
                } as *const TrayState;
                if !ptr.is_null() {
                    // SAFETY: `ptr` is valid until `WM_DESTROY`.
                    let state = unsafe { &*ptr };
                    state.ui.send_power_event(PowerEvent::Resume);
                }
            }
            0
        }
        WM_TRAY_QUIT => {
            pairing_window::close_if_open();
            // SAFETY: destroys the tray window on shutdown.
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            TRAY_HWND.store(0, Ordering::Release);
            // SAFETY: stops any armed resume settle timer.
            unsafe { KillTimer(hwnd, TIMER_POWER_RESUME) };
            // SAFETY: retrieves and frees `TrayState`.
            let ptr = unsafe {
                GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                )
            } as *mut TrayState;
            if !ptr.is_null() {
                // SAFETY: `ptr` was allocated with `Box::into_raw`.
                let state = unsafe { Box::from_raw(ptr) };
                if !state.tray_removed {
                    remove_tray(hwnd);
                }
                drop(state);
                // SAFETY: clears `GWLP_USERDATA` after freeing `TrayState`.
                unsafe {
                    SetWindowLongPtrW(
                        hwnd,
                        windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                        0,
                    );
                }
            } else {
                remove_tray(hwnd);
            }
            // SAFETY: ends the tray thread's `GetMessageW` loop.
            unsafe { PostQuitMessage(0) };
            0
        }
        msg => {
            // SAFETY: retrieves `TrayState`; null until `WM_CREATE` stores it.
            let ptr = unsafe {
                GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                )
            } as *mut TrayState;
            if !ptr.is_null() {
                // SAFETY: `ptr` is valid until `WM_DESTROY`.
                let state = unsafe { &mut *ptr };
                if msg != 0 && msg == state.taskbar_created {
                    state.tray_removed = false;
                    state.is_v4 = add_or_update_tray(hwnd, state, true);
                    return 0;
                }
            }
            // SAFETY: forwards unhandled messages to default window proc.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}
