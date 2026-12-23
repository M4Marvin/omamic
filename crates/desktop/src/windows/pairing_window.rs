use crate::doctor::windows::{Readiness, readiness};
use crate::ui_state::UiState;
use qrcode::QrCode;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DT_CENTER, DT_END_ELLIPSIS,
    DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, EndPaint, FillRect, GetStockObject, HFONT,
    InvalidateRect, NULL_BRUSH, PAINTSTRUCT, PS_SOLID, RoundRect, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW,
    IDC_ARROW, KillTimer, LoadCursorW, PostMessageW, RegisterClassExW, SPI_GETWORKAREA,
    SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, WM_APP, WM_CLOSE,
    WM_CREATE, WM_DESTROY, WM_DPICHANGED, WM_LBUTTONUP, WM_PAINT, WM_TIMER, WNDCLASSEXW,
    WS_CAPTION, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};

const CLIENT_W: i32 = 480;
const CLIENT_H: i32 = 360;
const BASE_DPI: u32 = 96;
const TIMER_REFRESH_ID: usize = 1;
pub const WM_PAIRING_REFRESH: u32 = WM_APP + 10;

const COL_BASE: COLORREF = 0x002E1E1E;
const COL_MANTLE: COLORREF = 0x00251818;
const COL_SURFACE0: COLORREF = 0x00443231;
const COL_TEXT: COLORREF = 0x00F4D6CD;
const COL_SUBTEXT0: COLORREF = 0x00C8ADA6;
const COL_MAUVE: COLORREF = 0x00F7A6CB;
const COL_GREEN: COLORREF = 0x00A1E3A6;
const COL_PEACH: COLORREF = 0x0087B3FA;

static ACTIVE_HWND: AtomicIsize = AtomicIsize::new(0);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn ensure_dpi_awareness() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        type SetProcessDpiAwarenessContextFn = unsafe extern "system" fn(*mut c_void) -> i32;
        const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;
        let user32 = wide("user32.dll");
        // SAFETY: `user32.dll` is already loaded in every Win32 GUI process.
        let module = unsafe { GetModuleHandleW(user32.as_ptr()) };
        if module.is_null() {
            return;
        }
        // SAFETY: looks up optional Windows 10 1703+ DPI API symbol by NUL-terminated ASCII name.
        let proc =
            unsafe { GetProcAddress(module, c"SetProcessDpiAwarenessContext".as_ptr().cast()) };
        if let Some(raw_fn) = proc {
            // SAFETY: `SetProcessDpiAwarenessContext` matches the documented Win32 ABI.
            let set_ctx: SetProcessDpiAwarenessContextFn = unsafe { std::mem::transmute(raw_fn) };
            // SAFETY: invokes `SetProcessDpiAwarenessContext` with PER_MONITOR_AWARE_V2 sentinel.
            let _ = unsafe { set_ctx(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 as *mut c_void) };
        }
    });
}

fn window_dpi(hwnd: HWND) -> u32 {
    type GetDpiForWindowFn = unsafe extern "system" fn(HWND) -> u32;
    let user32 = wide("user32.dll");
    // SAFETY: `user32.dll` is already loaded in every Win32 GUI process.
    let module = unsafe { GetModuleHandleW(user32.as_ptr()) };
    if module.is_null() {
        return BASE_DPI;
    }
    // SAFETY: looks up optional Windows 10 1607+ `GetDpiForWindow` symbol.
    let proc = unsafe { GetProcAddress(module, c"GetDpiForWindow".as_ptr().cast()) };
    if let Some(raw_fn) = proc {
        // SAFETY: `GetDpiForWindow` matches the documented Win32 ABI.
        let get_dpi: GetDpiForWindowFn = unsafe { std::mem::transmute(raw_fn) };
        // SAFETY: `hwnd` is a valid window handle owned by this thread.
        let dpi = unsafe { get_dpi(hwnd) };
        if dpi > 0 {
            return dpi;
        }
    }
    BASE_DPI
}

fn scale_px(px: i32, dpi: u32) -> i32 {
    let eff = dpi.max(BASE_DPI) as i32;
    if px >= 0 {
        (px * eff + (BASE_DPI as i32 / 2)) / BASE_DPI as i32
    } else {
        (px * eff - (BASE_DPI as i32 / 2)) / BASE_DPI as i32
    }
}

fn scale_rect(r: RECT, dpi: u32) -> RECT {
    RECT {
        left: scale_px(r.left, dpi),
        top: scale_px(r.top, dpi),
        right: scale_px(r.right, dpi),
        bottom: scale_px(r.bottom, dpi),
    }
}

fn adjust_window_rect_for_dpi(rect: &mut RECT, style: u32, menu: i32, ex_style: u32, dpi: u32) {
    type AdjustWindowRectExForDpiFn =
        unsafe extern "system" fn(*mut RECT, u32, i32, u32, u32) -> i32;
    let user32 = wide("user32.dll");
    // SAFETY: `user32.dll` is already loaded in every Win32 GUI process.
    let module = unsafe { GetModuleHandleW(user32.as_ptr()) };
    if !module.is_null() {
        // SAFETY: looks up optional Windows 10 1607+ `AdjustWindowRectExForDpi` symbol.
        let proc = unsafe { GetProcAddress(module, c"AdjustWindowRectExForDpi".as_ptr().cast()) };
        if let Some(raw_fn) = proc {
            // SAFETY: `AdjustWindowRectExForDpi` matches the documented Win32 ABI.
            let adjust_for_dpi: AdjustWindowRectExForDpiFn = unsafe { std::mem::transmute(raw_fn) };
            // SAFETY: `rect` is a valid mutable RECT for the duration of the call.
            if unsafe { adjust_for_dpi(rect, style, menu, ex_style, dpi) } != 0 {
                return;
            }
        }
    }
    // SAFETY: fallback computes outer window frame size when `AdjustWindowRectExForDpi` is unavailable.
    unsafe { AdjustWindowRectEx(rect, style, menu, ex_style) };
}

fn outer_window_size(dpi: u32) -> (i32, i32) {
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: scale_px(CLIENT_W, dpi),
        bottom: scale_px(CLIENT_H, dpi),
    };
    adjust_window_rect_for_dpi(&mut rect, style, 0, WS_EX_APPWINDOW, dpi);
    (rect.right - rect.left, rect.bottom - rect.top)
}

pub fn close_if_open() {
    let raw = ACTIVE_HWND.load(Ordering::Acquire);
    if raw != 0 {
        // SAFETY: `raw` is a live window handle owned by the calling thread.
        unsafe { DestroyWindow(raw as HWND) };
    }
}

pub fn notify_if_open() {
    let raw = ACTIVE_HWND.load(Ordering::Acquire);
    if raw != 0 {
        // SAFETY: `raw` is a live window handle cleared on `WM_DESTROY`.
        unsafe { PostMessageW(raw as HWND, WM_PAIRING_REFRESH, 0, 0) };
    }
}

pub fn show_or_focus(ui: &Arc<UiState>) {
    let raw = ACTIVE_HWND.load(Ordering::Acquire);
    if raw != 0 {
        ui.set_just_paired_phone(None);
        ui.clear_pairing_uri();
        ui.activate_qr_pairing();
        let hwnd = raw as HWND;
        // SAFETY: `hwnd` is an active window owned by the UI thread.
        unsafe { ShowWindow(hwnd, SW_SHOWNORMAL) };
        // SAFETY: `hwnd` is an active window owned by the UI thread.
        unsafe { SetForegroundWindow(hwnd) };
        return;
    }

    ensure_dpi_awareness();
    ui.set_just_paired_phone(None);
    ui.clear_pairing_uri();
    ui.activate_qr_pairing();

    let class_name = wide("omamicPairingWindow");
    let title = wide("omamic — Pair Phone");
    // SAFETY: queries current module HINSTANCE.
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    // SAFETY: loads standard arrow cursor.
    let cursor = unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) };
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
        hCursor: cursor,
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: icon_sm,
    };
    // SAFETY: `RegisterClassExW` is idempotent if already registered.
    unsafe { RegisterClassExW(&wc) };

    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let (win_w, win_h) = outer_window_size(BASE_DPI);

    let mut work = RECT {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 720,
    };
    // SAFETY: queries primary monitor work area for centering.
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) };
    let x = work.left + ((work.right - work.left) - win_w) / 2;
    let y = work.top + ((work.bottom - work.top) - win_h) / 2;

    let state = Box::new(WindowState {
        ui: Arc::clone(ui),
        default_mic_set: false,
        readiness: readiness(),
        last_readiness_at: Instant::now(),
        dpi: BASE_DPI,
        fonts: WindowFonts::new(BASE_DPI),
        animating: false,
    });
    let state_ptr = Box::into_raw(state);

    // SAFETY: creates the pairing window with `state_ptr` passed via `lpParam`.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            x.max(0),
            y.max(0),
            win_w,
            win_h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            state_ptr.cast::<c_void>(),
        )
    };
    if hwnd.is_null() {
        // SAFETY: window creation failed, reclaim `state_ptr`.
        unsafe { drop(Box::from_raw(state_ptr)) };
        ui.deactivate_qr_pairing();
        return;
    }

    ACTIVE_HWND.store(hwnd as isize, Ordering::Release);
    let actual_dpi = window_dpi(hwnd);
    if actual_dpi != BASE_DPI {
        // SAFETY: updates stored DPI and fonts on the newly created window before first show.
        let state_ref = unsafe { &mut *state_ptr };
        state_ref.dpi = actual_dpi;
        state_ref.fonts = WindowFonts::new(actual_dpi);
        let (scaled_w, scaled_h) = outer_window_size(actual_dpi);
        let scaled_x = (work.left + ((work.right - work.left) - scaled_w) / 2).max(work.left);
        let scaled_y = (work.top + ((work.bottom - work.top) - scaled_h) / 2).max(work.top);
        // SAFETY: resizes and re-centers window frame to match actual monitor DPI.
        unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                scaled_x,
                scaled_y,
                scaled_w,
                scaled_h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    let dark: i32 = 1;
    // SAFETY: enables dark titlebar on Windows 10/11.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
    // SAFETY: shows the newly created window.
    unsafe { ShowWindow(hwnd, SW_SHOWNORMAL) };
}

struct WindowState {
    ui: Arc<UiState>,
    default_mic_set: bool,

    readiness: Readiness,
    last_readiness_at: Instant,
    dpi: u32,
    fonts: WindowFonts,
    animating: bool,
}

struct WindowFonts {
    regular: HFONT,
    bold: HFONT,
    small: HFONT,
    mono: HFONT,
}
impl WindowFonts {
    fn new(dpi: u32) -> Self {
        Self {
            regular: create_ui_font(scale_px(-14, dpi), false, false),
            bold: create_ui_font(scale_px(-15, dpi), true, false),
            small: create_ui_font(scale_px(-12, dpi), false, false),
            mono: create_ui_font(scale_px(-13, dpi), false, true),
        }
    }
}
impl Drop for WindowFonts {
    fn drop(&mut self) {
        for font in [self.regular, self.bold, self.small, self.mono] {
            // SAFETY: each handle was created by this struct and is deleted once.
            unsafe { DeleteObject(font.cast()) };
        }
    }
}

fn refresh_readiness(state: &mut WindowState) {
    if state.last_readiness_at.elapsed() >= Duration::from_secs(3) {
        state.readiness = readiness();
        state.last_readiness_at = Instant::now();
    }
}

fn follow_live_meter(hwnd: HWND, state: &mut WindowState) {
    let live = state.ui.just_paired_phone().is_some();
    if live == state.animating {
        return;
    }
    state.animating = live;
    if live {
        // SAFETY: the timer belongs to this window and dies with it.
        unsafe { SetTimer(hwnd, TIMER_REFRESH_ID, 50, None) };
    } else {
        // SAFETY: no live meter, so the refresh timer must stop.
        unsafe { KillTimer(hwnd, TIMER_REFRESH_ID) };
    }
}

fn net_pill_rect(dpi: u32) -> RECT {
    scale_rect(
        RECT {
            left: 246,
            top: 16,
            right: 460,
            bottom: 44,
        },
        dpi,
    )
}

fn default_mic_btn_rect(dpi: u32) -> RECT {
    scale_rect(
        RECT {
            left: 70,
            top: 280,
            right: 300,
            bottom: 320,
        },
        dpi,
    )
}

fn done_btn_rect(dpi: u32) -> RECT {
    scale_rect(
        RECT {
            left: 316,
            top: 280,
            right: 410,
            bottom: 320,
        },
        dpi,
    )
}

fn pt_in_rect(pt: POINT, r: RECT) -> bool {
    pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            // SAFETY: `lparam` points to `CREATESTRUCTW` during `WM_CREATE`.
            let cs = unsafe {
                &*(lparam as *const windows_sys::Win32::UI::WindowsAndMessaging::CREATESTRUCTW)
            };
            // SAFETY: stores `WindowState` pointer in `GWLP_USERDATA`.
            unsafe {
                SetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                    cs.lpCreateParams as isize,
                )
            };
            let ptr = cs.lpCreateParams as *mut WindowState;
            if !ptr.is_null() {
                // SAFETY: the state stays alive until `WM_DESTROY`.
                follow_live_meter(hwnd, unsafe { &mut *ptr });
            }
            0
        }
        WM_TIMER | WM_PAIRING_REFRESH => {
            // SAFETY: retrieves `WindowState` pointer stored during `WM_CREATE`.
            let ptr = unsafe {
                GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                )
            } as *mut WindowState;
            if !ptr.is_null() {
                // SAFETY: `ptr` remains valid until `WM_DESTROY`.
                let state = unsafe { &mut *ptr };
                refresh_readiness(state);
                follow_live_meter(hwnd, state);
            }
            // SAFETY: schedules repaint of the client area.
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
            0
        }
        WM_DPICHANGED => {
            let new_dpi = ((wparam >> 16) & 0xFFFF) as u32;
            let dpi = if new_dpi > 0 { new_dpi } else { BASE_DPI };
            // SAFETY: retrieves `WindowState` pointer stored during `WM_CREATE`.
            let ptr = unsafe {
                GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                )
            } as *mut WindowState;
            if !ptr.is_null() {
                // SAFETY: `ptr` remains valid until `WM_DESTROY`.
                let state = unsafe { &mut *ptr };
                state.dpi = dpi;
                state.fonts = WindowFonts::new(dpi);
            }
            let (win_w, win_h) = outer_window_size(dpi);
            if lparam != 0 {
                // SAFETY: `lparam` points to the suggested RECT provided by Windows for `WM_DPICHANGED`.
                let suggested = unsafe { &*(lparam as *const RECT) };
                // SAFETY: resizes and moves window to the new monitor's suggested position.
                unsafe {
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        suggested.left,
                        suggested.top,
                        win_w,
                        win_h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            } else {
                // SAFETY: resizes window in place when Windows did not supply a suggested RECT.
                unsafe {
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        0,
                        0,
                        win_w,
                        win_h,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            // SAFETY: repaints client area at the new DPI scale.
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
            0
        }
        WM_LBUTTONUP => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let pt = POINT { x, y };
            // SAFETY: retrieves `WindowState` pointer stored during `WM_CREATE`.
            let ptr = unsafe {
                GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                )
            } as *mut WindowState;
            if !ptr.is_null() {
                // SAFETY: `ptr` remains valid until `WM_DESTROY`.
                let state = unsafe { &mut *ptr };
                let dpi = state.dpi;
                if pt_in_rect(pt, net_pill_rect(dpi)) {
                    if !state.readiness.network_ready {
                        open_uri("ms-settings:network-wifi");
                    }
                } else if state.ui.just_paired_phone().is_some() {
                    if pt_in_rect(pt, default_mic_btn_rect(dpi)) {
                        if super::audio_policy::set_default_omamic_mic() {
                            state.default_mic_set = true;
                        } else {
                            open_uri("ms-settings:sound");
                        }
                        // SAFETY: repaints button label.
                        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
                    } else if pt_in_rect(pt, done_btn_rect(dpi)) {
                        // SAFETY: closes the window on Done click.
                        unsafe { DestroyWindow(hwnd) };
                    }
                }
            }
            0
        }
        WM_PAINT => {
            // SAFETY: retrieves `WindowState` pointer stored during `WM_CREATE`.
            let ptr = unsafe {
                GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                )
            } as *mut WindowState;
            let mut ps = std::mem::MaybeUninit::<PAINTSTRUCT>::uninit();
            // SAFETY: pairs with `EndPaint` below.
            let hdc = unsafe { BeginPaint(hwnd, ps.as_mut_ptr()) };
            if !ptr.is_null() && !hdc.is_null() {
                // SAFETY: `ptr` is valid until `WM_DESTROY`.
                let state = unsafe { &*ptr };
                paint_window(hdc, state);
            }
            // SAFETY: `ps` was initialized by `BeginPaint`.
            unsafe { EndPaint(hwnd, ps.as_ptr()) };
            0
        }
        WM_CLOSE => {
            // SAFETY: destroys the pairing window without exiting the background agent.
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            ACTIVE_HWND.store(0, Ordering::Release);
            // SAFETY: stops the refresh timer.
            unsafe { KillTimer(hwnd, TIMER_REFRESH_ID) };
            // SAFETY: retrieves and frees `WindowState`.
            let ptr = unsafe {
                GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                )
            } as *mut WindowState;
            if !ptr.is_null() {
                // SAFETY: `ptr` was allocated with `Box::into_raw` and is freed once here.
                let state = unsafe { Box::from_raw(ptr) };
                state.ui.deactivate_qr_pairing();
                // SAFETY: clears `GWLP_USERDATA` after freeing `WindowState`.
                unsafe {
                    SetWindowLongPtrW(
                        hwnd,
                        windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                        0,
                    )
                };
            }
            0
        }
        // SAFETY: forwards unhandled messages to default window proc.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn open_uri(uri: &str) {
    let verb = wide("open");
    let target = wide(uri);
    // SAFETY: launches Windows Settings URI via ShellExecuteW.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn create_ui_font(height: i32, bold: bool, mono: bool) -> HFONT {
    let face = if mono { "Consolas" } else { "Segoe UI" };
    let face_w = wide(face);
    // SAFETY: creates a GDI font handle owned by the caller.
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            if bold { 600 } else { 400 },
            0,
            0,
            0,
            0,
            0,
            0,
            5,
            0,
            face_w.as_ptr(),
        )
    }
}

fn fill_rect_color(hdc: *mut c_void, r: RECT, color: COLORREF) {
    // SAFETY: creates a solid GDI brush owned by this function.
    let brush = unsafe { CreateSolidBrush(color) };
    // SAFETY: fills `r` with `brush`.
    unsafe { FillRect(hdc, &r, brush) };
    // SAFETY: deletes `brush` after filling.
    unsafe { DeleteObject(brush.cast()) };
}

fn draw_round_box(hdc: *mut c_void, r: RECT, fill: COLORREF, border: COLORREF, radius: i32) {
    // SAFETY: creates GDI brush for fill.
    let brush = unsafe { CreateSolidBrush(fill) };
    // SAFETY: creates GDI pen for border.
    let pen = unsafe { CreatePen(PS_SOLID, 1, border) };
    // SAFETY: selects `brush` into `hdc`.
    let old_brush = unsafe { SelectObject(hdc, brush.cast()) };
    // SAFETY: selects `pen` into `hdc`.
    let old_pen = unsafe { SelectObject(hdc, pen.cast()) };
    // SAFETY: draws rounded rectangle into `hdc`.
    unsafe { RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius, radius) };
    // SAFETY: restores previous brush.
    unsafe { SelectObject(hdc, old_brush) };
    // SAFETY: restores previous pen.
    unsafe { SelectObject(hdc, old_pen) };
    // SAFETY: deletes `brush`.
    unsafe { DeleteObject(brush.cast()) };
    // SAFETY: deletes `pen`.
    unsafe { DeleteObject(pen.cast()) };
}

fn draw_text(hdc: *mut c_void, text: &str, mut r: RECT, color: COLORREF, font: HFONT, flags: u32) {
    let mut text_w: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: selects `font` into `hdc`.
    let old_font = unsafe { SelectObject(hdc, font.cast()) };
    // SAFETY: sets transparent background mode on `hdc`.
    unsafe { SetBkMode(hdc, TRANSPARENT as i32) };
    // SAFETY: sets text foreground color on `hdc`.
    unsafe { SetTextColor(hdc, color) };
    // SAFETY: draws UTF-16 text into `r`.
    unsafe { DrawTextW(hdc, text_w.as_mut_ptr(), text_w.len() as i32, &mut r, flags) };
    // SAFETY: restores previous font.
    unsafe { SelectObject(hdc, old_font) };
}

fn paint_window(hdc: *mut c_void, state: &WindowState) {
    let dpi = state.dpi;
    let client_w = scale_px(CLIENT_W, dpi);
    let client_h = scale_px(CLIENT_H, dpi);
    let full = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    fill_rect_color(hdc, full, COL_BASE);

    let WindowFonts {
        regular: font_regular,
        bold: font_bold,
        small: font_small,
        mono: font_mono,
    } = &state.fonts;

    let ready = &state.readiness;
    let mic_pill = scale_rect(
        RECT {
            left: 20,
            top: 16,
            right: 234,
            bottom: 44,
        },
        dpi,
    );
    draw_round_box(hdc, mic_pill, COL_SURFACE0, COL_SURFACE0, scale_px(14, dpi));
    let mic_text = if ready.mic_ready {
        format!("✓ {}", ready.mic_label)
    } else {
        format!("⚠ {}", ready.mic_label)
    };
    draw_text(
        hdc,
        &mic_text,
        mic_pill,
        if ready.mic_ready {
            COL_GREEN
        } else {
            COL_PEACH
        },
        *font_small,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );

    let net_pill = net_pill_rect(dpi);
    draw_round_box(hdc, net_pill, COL_SURFACE0, COL_SURFACE0, scale_px(14, dpi));
    let net_text = if ready.network_ready {
        format!("✓ {}", ready.network_label)
    } else {
        format!("⚠ {}", ready.network_label)
    };
    draw_text(
        hdc,
        &net_text,
        net_pill,
        if ready.network_ready {
            COL_GREEN
        } else {
            COL_PEACH
        },
        *font_small,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );

    if let Some(phone) = state.ui.just_paired_phone() {
        let title_r = scale_rect(
            RECT {
                left: 24,
                top: 76,
                right: CLIENT_W - 24,
                bottom: 108,
            },
            dpi,
        );
        draw_text(
            hdc,
            &format!("Connected to {phone} — speak to test"),
            title_r,
            COL_TEXT,
            *font_bold,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let meter_bg = scale_rect(
            RECT {
                left: 48,
                top: 146,
                right: CLIENT_W - 48,
                bottom: 174,
            },
            dpi,
        );
        draw_round_box(hdc, meter_bg, COL_MANTLE, COL_SURFACE0, scale_px(12, dpi));

        let level = state.ui.mic_level();
        let pad = scale_px(4, dpi);
        let inner_w = (meter_bg.right - meter_bg.left - pad * 2) as f32;
        let fill_w = (inner_w * level.sqrt().clamp(0.0, 1.0)) as i32;
        if fill_w > pad {
            let meter_fill = RECT {
                left: meter_bg.left + pad,
                top: meter_bg.top + pad,
                right: meter_bg.left + pad + fill_w,
                bottom: meter_bg.bottom - pad,
            };
            draw_round_box(hdc, meter_fill, COL_GREEN, COL_GREEN, scale_px(8, dpi));
        }

        let hint_r = scale_rect(
            RECT {
                left: 24,
                top: 196,
                right: CLIENT_W - 24,
                bottom: 224,
            },
            dpi,
        );
        draw_text(
            hdc,
            "Select omamic Microphone in Discord, Meet, or OBS.",
            hint_r,
            COL_SUBTEXT0,
            *font_regular,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let btn_mic = default_mic_btn_rect(dpi);
        draw_round_box(hdc, btn_mic, COL_SURFACE0, COL_MAUVE, scale_px(10, dpi));
        let btn_label = if state.default_mic_set {
            "✓ Default mic set"
        } else {
            "Set as default Windows mic"
        };
        draw_text(
            hdc,
            btn_label,
            btn_mic,
            if state.default_mic_set {
                COL_GREEN
            } else {
                COL_TEXT
            },
            *font_small,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let btn_done = done_btn_rect(dpi);
        draw_round_box(hdc, btn_done, COL_MAUVE, COL_MAUVE, scale_px(10, dpi));
        draw_text(
            hdc,
            "Done",
            btn_done,
            COL_BASE,
            *font_bold,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
    } else {
        let title_r = scale_rect(
            RECT {
                left: 24,
                top: 56,
                right: CLIENT_W - 24,
                bottom: 82,
            },
            dpi,
        );
        draw_text(
            hdc,
            "Scan with omamic on your phone",
            title_r,
            COL_TEXT,
            *font_bold,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let code = state
            .ui
            .pairing_uri()
            .and_then(|uri| QrCode::new(uri.as_bytes()).ok());
        if let Some(code) = code {
            let width = code.width() as i32;
            let quiet = 2;
            let card_size = scale_px(196, dpi);
            let module_px = (card_size / (width + quiet * 2)).max(1);
            let total_px = (width + quiet * 2) * module_px;
            let ox = (client_w - total_px) / 2;
            let oy = scale_px(90, dpi);
            let margin = scale_px(6, dpi);

            let card = RECT {
                left: ox - margin,
                top: oy - margin,
                right: ox + total_px + margin,
                bottom: oy + total_px + margin,
            };
            draw_round_box(hdc, card, COL_TEXT, COL_TEXT, scale_px(12, dpi));

            // SAFETY: creates a brush for dark QR modules.
            let dark_brush = unsafe { CreateSolidBrush(COL_BASE) };
            // SAFETY: queries stock null brush.
            let _ = unsafe { GetStockObject(NULL_BRUSH) };
            for y in 0..width {
                for x in 0..width {
                    if code[(x as usize, y as usize)] == qrcode::Color::Dark {
                        let mod_r = RECT {
                            left: ox + (x + quiet) * module_px,
                            top: oy + (y + quiet) * module_px,
                            right: ox + (x + quiet + 1) * module_px,
                            bottom: oy + (y + quiet + 1) * module_px,
                        };
                        // SAFETY: fills QR module rect with `dark_brush`.
                        unsafe { FillRect(hdc, &mod_r, dark_brush) };
                    }
                }
            }
            // SAFETY: deletes `dark_brush`.
            unsafe { DeleteObject(dark_brush.cast()) };
        } else {
            let card = scale_rect(
                RECT {
                    left: 48,
                    top: 90,
                    right: CLIENT_W - 48,
                    bottom: 286,
                },
                dpi,
            );
            draw_round_box(hdc, card, COL_MANTLE, COL_SURFACE0, scale_px(12, dpi));
            draw_text(
                hdc,
                "QR unavailable — enter IP manually",
                card,
                COL_SUBTEXT0,
                *font_regular,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        let ep_text = state
            .ui
            .pairing_endpoint()
            .unwrap_or_else(|| "Starting listener...".into());
        let ep_r = scale_rect(
            RECT {
                left: 24,
                top: 300,
                right: CLIENT_W - 24,
                bottom: 322,
            },
            dpi,
        );
        draw_text(
            hdc,
            &ep_text,
            ep_r,
            COL_MAUVE,
            *font_mono,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let sub_r = scale_rect(
            RECT {
                left: 24,
                top: 324,
                right: CLIENT_W - 24,
                bottom: 346,
            },
            dpi,
        );
        draw_text(
            hdc,
            "Auto-approves while this window is open",
            sub_r,
            COL_SUBTEXT0,
            *font_small,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
    }
}
