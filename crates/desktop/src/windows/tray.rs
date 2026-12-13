use super::pairing_window;
use crate::log::warning;
use crate::ui_state::{PowerEvent, UiState};
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, IDI_APPLICATION, LoadIconW,
    MF_DISABLED, MF_ENABLED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SW_SHOWNORMAL, SetForegroundWindow,
    SetWindowLongPtrW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, TrackPopupMenu,
    TranslateMessage, WM_APP, WM_CANCELMODE, WM_COMMAND, WM_CREATE, WM_DESTROY, WM_LBUTTONUP,
    WM_POWERBROADCAST, WM_RBUTTONUP, WNDCLASSEXW,
};
const PBT_APMSUSPEND: u32 = 4;
const PBT_APMRESUMESUSPEND: u32 = 7;
const PBT_APMRESUMEAUTOMATIC: u32 = 18;

const WM_TRAY_ICON: u32 = WM_APP + 1;
const WM_TRAY_REFRESH: u32 = WM_APP + 2;
const WM_TRAY_QUIT: u32 = WM_APP + 3;
const TRAY_UID: u32 = 1;

const CMD_MUTE: usize = 1001;
const CMD_PAIR_QR: usize = 1002;
const CMD_DOCTOR: usize = 1003;
const CMD_UPDATE: usize = 1004;
const CMD_QUIT: usize = 1005;

static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
/// Set before the quit is posted, so a restart race can never leave a tray
/// thread running for a `TrayHandle` that is already gone.
static TRAY_QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn format_tooltip(ui: &UiState) -> String {
    let text = if !ui.mic_available() {
        "omamic · Mic driver missing".to_owned()
    } else if let Some(phone) = ui.connected_phone() {
        if ui.is_muted() {
            format!("omamic · Muted ({phone})")
        } else if let Some(rtt) = ui.rtt_ms() {
            format!("omamic · Connected to {phone} ({rtt} ms)")
        } else {
            format!("omamic · Connected to {phone}")
        }
    } else {
        "omamic · Waiting for phone".to_owned()
    };
    text.chars().take(127).collect()
}

struct TrayState {
    ui: Arc<UiState>,
    on_quit: Box<dyn Fn() + Send>,
    /// Broadcast by Explorer when it restarts; the icon must be re-added.
    taskbar_created: u32,
}

pub struct TrayHandle {
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        TRAY_QUIT_REQUESTED.store(true, Ordering::Release);
        let raw = TRAY_HWND.load(Ordering::Acquire);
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

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    // SAFETY: registers hidden tray message window class.
    unsafe { RegisterClassExW(&wc) };

    let taskbar_created = wide("TaskbarCreated");
    // SAFETY: registers (or fetches) the Explorer broadcast message id.
    let taskbar_created = unsafe { RegisterWindowMessageW(taskbar_created.as_ptr()) };
    let state = Box::into_raw(Box::new(TrayState {
        ui: Arc::clone(&ui),
        on_quit,
        taskbar_created,
    }));

    // SAFETY: creates a top-level hidden window (receives `WM_POWERBROADCAST` + tray callbacks).
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            0,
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

    TRAY_HWND.store(hwnd as isize, Ordering::Release);
    // The handle could be dropped while `CreateWindowExW` ran: exit before
    // the message loop so a startup race can never hang `TrayHandle::drop`.
    if TRAY_QUIT_REQUESTED.load(Ordering::Acquire) {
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
    add_or_update_tray(hwnd, &ui, true);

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

fn add_or_update_tray(hwnd: HWND, ui: &UiState, add: bool) {
    // SAFETY: loads default application icon.
    let icon = unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) };
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_ICON,
        hIcon: icon,
        ..Default::default()
    };
    let tip = format_tooltip(ui);
    for (dst, src) in nid
        .szTip
        .iter_mut()
        .zip(tip.encode_utf16().chain(std::iter::once(0)))
    {
        *dst = src;
    }
    let msg = if add { NIM_ADD } else { NIM_MODIFY };
    // SAFETY: `nid` is fully initialized with valid `hWnd`.
    unsafe { Shell_NotifyIconW(msg, &nid) };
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

fn show_context_menu(hwnd: HWND, ui: &UiState) {
    // SAFETY: creates a popup menu destroyed at the end of this function.
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }

    let header = wide(&format_tooltip(ui));
    let connected = ui.connected_phone().is_some();
    let mute_label = wide(if ui.is_muted() { "Unmute" } else { "Mute" });
    let pair_label = wide("Pair new phone (QR)...");
    let doctor_label = wide("Run Doctor");
    let quit_label = wide("Quit");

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
    // SAFETY: appends Pair new phone (QR)... menu item.
    unsafe { AppendMenuW(menu, MF_STRING, CMD_PAIR_QR, pair_label.as_ptr()) };
    // SAFETY: appends Run Doctor menu item.
    unsafe { AppendMenuW(menu, MF_STRING, CMD_DOCTOR, doctor_label.as_ptr()) };
    if let Some(ver) = ui.update_version() {
        let upd = wide(&format!("Update available: v{ver} →"));
        // SAFETY: appends Update available menu item.
        unsafe { AppendMenuW(menu, MF_STRING, CMD_UPDATE, upd.as_ptr()) };
    }
    // SAFETY: appends separator.
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null()) };
    // SAFETY: appends Quit menu item.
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
    if let Ok(exe) = std::env::current_exe() {
        let cmd = wide("cmd.exe");
        let args = wide(&format!("/c \"\"{}\" doctor & pause\"", exe.display()));
        // SAFETY: opens a console window running `omamic doctor` and pauses so output is readable.
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                wide("open").as_ptr(),
                cmd.as_ptr(),
                args.as_ptr(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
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
                add_or_update_tray(hwnd, &state.ui, false);
            }
            0
        }
        WM_TRAY_ICON => {
            let event = (lparam & 0xFFFF) as u32;
            if event == WM_RBUTTONUP || event == WM_LBUTTONUP {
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
                    show_context_menu(hwnd, &state.ui);
                }
            }
            0
        }
        WM_COMMAND => {
            let cmd = wparam & 0xFFFF;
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
                match cmd {
                    CMD_MUTE => {
                        state.ui.toggle_muted();
                    }
                    CMD_PAIR_QR => {
                        pairing_window::show_or_focus(&state.ui);
                    }
                    CMD_DOCTOR => run_doctor_console(),
                    CMD_UPDATE => open_releases_page(),
                    CMD_QUIT => {
                        (state.on_quit)();
                        // SAFETY: destroys tray window and exits message loop.
                        unsafe { DestroyWindow(hwnd) };
                    }
                    _ => {}
                }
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
                    PBT_APMSUSPEND => state.ui.send_power_event(PowerEvent::Suspend),
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
                        state.ui.send_power_event(PowerEvent::Resume);
                    }
                    _ => {}
                }
            }
            1
        }
        WM_TRAY_QUIT => {
            // The pairing window belongs to this thread too: tear it down on
            // it, before the thread's message loop is gone.
            pairing_window::close_if_open();
            // SAFETY: destroys the tray window on shutdown.
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            TRAY_HWND.store(0, Ordering::Release);
            remove_tray(hwnd);
            // SAFETY: retrieves and frees `TrayState`.
            let ptr = unsafe {
                GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                )
            } as *mut TrayState;
            if !ptr.is_null() {
                // SAFETY: `ptr` was allocated with `Box::into_raw`.
                unsafe { drop(Box::from_raw(ptr)) };
                // SAFETY: clears `GWLP_USERDATA` after freeing `TrayState`.
                unsafe {
                    SetWindowLongPtrW(
                        hwnd,
                        windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                        0,
                    );
                }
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
            } as *const TrayState;
            if !ptr.is_null() {
                // SAFETY: `ptr` is valid until `WM_DESTROY`.
                let state = unsafe { &*ptr };
                if msg != 0 && msg == state.taskbar_created {
                    // Explorer restarted and forgot every icon: add ours back.
                    add_or_update_tray(hwnd, &state.ui, true);
                    return 0;
                }
            }
            // SAFETY: forwards unhandled messages to default window proc.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}
