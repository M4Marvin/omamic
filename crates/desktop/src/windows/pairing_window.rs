use crate::doctor::windows::{Readiness, readiness};
use crate::ui_state::UiState;
use qrcode::QrCode;
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DT_CENTER, DT_LEFT, DT_SINGLELINE,
    DT_VCENTER, DeleteObject, DrawTextW, EndPaint, FillRect, GetStockObject, HBRUSH, HFONT,
    InvalidateRect, NULL_BRUSH, PAINTSTRUCT, PS_SOLID, RoundRect, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW,
    IDC_ARROW, KillTimer, LoadCursorW, PostMessageW, RegisterClassExW, SPI_GETWORKAREA,
    SW_SHOWNORMAL, SetForegroundWindow, SetTimer, SetWindowLongPtrW, ShowWindow,
    SystemParametersInfoW, WM_APP, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_LBUTTONUP, WM_PAINT,
    WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};

const CLIENT_W: i32 = 480;
const CLIENT_H: i32 = 360;
const TIMER_REFRESH_ID: usize = 1;
pub const WM_PAIRING_REFRESH: u32 = WM_APP + 10;

// Catppuccin Mocha COLORREF (0x00BBGGRR)
const COL_BASE: COLORREF = 0x002E1E1E; // #1E1E2E
const COL_MANTLE: COLORREF = 0x00251818; // #181825
const COL_SURFACE0: COLORREF = 0x00443231; // #313244
const COL_TEXT: COLORREF = 0x00F4D6CD; // #CDD6F4
const COL_SUBTEXT0: COLORREF = 0x00C8ADA6; // #A6ADC8
const COL_MAUVE: COLORREF = 0x00F7A6CB; // #CBA6F7
const COL_GREEN: COLORREF = 0x00A1E3A6; // #A6E3A1
const COL_PEACH: COLORREF = 0x0087B3FA; // #FAB387

static ACTIVE_HWND: AtomicIsize = AtomicIsize::new(0);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Destroys the pairing window. Only the tray thread that owns it may call
/// this, and `WM_DESTROY` on that thread frees every GDI font, the QR token
/// and the `ACTIVE_HWND` slot.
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
        // Re-focus always requests a fresh bound token: never leave a
        // stale/dead QR on screen.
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

    ui.set_just_paired_phone(None);
    ui.clear_pairing_uri();
    ui.activate_qr_pairing();

    let class_name = wide("omamicPairingWindow");
    let title = wide("omamic — Pair Phone");
    // SAFETY: queries current module HINSTANCE.
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    // SAFETY: loads standard arrow cursor.
    let cursor = unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) };

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: std::ptr::null_mut(),
        hCursor: cursor,
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    // SAFETY: `RegisterClassExW` is idempotent if already registered.
    unsafe { RegisterClassExW(&wc) };

    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: CLIENT_W,
        bottom: CLIENT_H,
    };
    // SAFETY: computes outer window frame size for fixed 480x360 client area.
    unsafe { AdjustWindowRectEx(&mut rect, style, 0, WS_EX_APPWINDOW) };
    let win_w = rect.right - rect.left;
    let win_h = rect.bottom - rect.top;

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
        fonts: WindowFonts::new(),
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
    /// PnP and COM are far too slow for a 20 Hz timer, so readiness is cached
    /// and refreshed on demand or every few seconds.
    readiness: Readiness,
    last_readiness_at: Instant,
    fonts: WindowFonts,
    animating: bool,
}

/// The four GDI fonts a paint needs, created once for the window's lifetime.
struct WindowFonts {
    regular: HFONT,
    bold: HFONT,
    small: HFONT,
    mono: HFONT,
}
impl WindowFonts {
    fn new() -> Self {
        Self {
            regular: create_ui_font(-14, false, false),
            bold: create_ui_font(-15, true, false),
            small: create_ui_font(-12, false, false),
            mono: create_ui_font(-13, false, true),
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

/// Re-reads readiness only when it can have changed and nobody told us.
fn refresh_readiness(state: &mut WindowState) {
    if state.last_readiness_at.elapsed() >= Duration::from_secs(3) {
        state.readiness = readiness();
        state.last_readiness_at = Instant::now();
    }
}

/// The 50 ms timer exists only to animate the live mic meter.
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

fn net_pill_rect() -> RECT {
    RECT {
        left: 246,
        top: 16,
        right: 460,
        bottom: 44,
    }
}

fn default_mic_btn_rect() -> RECT {
    RECT {
        left: 70,
        top: 280,
        right: 300,
        bottom: 320,
    }
}

fn done_btn_rect() -> RECT {
    RECT {
        left: 316,
        top: 280,
        right: 410,
        bottom: 320,
    }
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
                if pt_in_rect(pt, net_pill_rect()) {
                    if !state.readiness.network_ready {
                        open_uri("ms-settings:network-wifi");
                    }
                } else if state.ui.just_paired_phone().is_some() {
                    if pt_in_rect(pt, default_mic_btn_rect()) {
                        if set_default_omamic_mic() {
                            state.default_mic_set = true;
                        } else {
                            open_uri("ms-settings:sound");
                        }
                        // SAFETY: repaints button label.
                        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
                    } else if pt_in_rect(pt, done_btn_rect()) {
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
            5, // CLEARTYPE_QUALITY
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
    let full = RECT {
        left: 0,
        top: 0,
        right: CLIENT_W,
        bottom: CLIENT_H,
    };
    fill_rect_color(hdc, full, COL_BASE);

    let WindowFonts {
        regular: font_regular,
        bold: font_bold,
        small: font_small,
        mono: font_mono,
    } = &state.fonts;

    // 1. Readiness Strip (Top)
    let ready = &state.readiness;
    let mic_pill = RECT {
        left: 20,
        top: 16,
        right: 234,
        bottom: 44,
    };
    draw_round_box(hdc, mic_pill, COL_SURFACE0, COL_SURFACE0, 14);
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
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    let net_pill = net_pill_rect();
    draw_round_box(hdc, net_pill, COL_SURFACE0, COL_SURFACE0, 14);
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
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    if let Some(phone) = state.ui.just_paired_phone() {
        // 3. Proof-of-Life State
        let title_r = RECT {
            left: 24,
            top: 76,
            right: CLIENT_W - 24,
            bottom: 108,
        };
        draw_text(
            hdc,
            &format!("Connected to {phone} — speak to test"),
            title_r,
            COL_TEXT,
            *font_bold,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        let meter_bg = RECT {
            left: 48,
            top: 146,
            right: CLIENT_W - 48,
            bottom: 174,
        };
        draw_round_box(hdc, meter_bg, COL_MANTLE, COL_SURFACE0, 12);

        let level = state.ui.mic_level();
        let inner_w = (meter_bg.right - meter_bg.left - 8) as f32;
        let fill_w = (inner_w * level.sqrt().clamp(0.0, 1.0)) as i32;
        if fill_w > 4 {
            let meter_fill = RECT {
                left: meter_bg.left + 4,
                top: meter_bg.top + 4,
                right: meter_bg.left + 4 + fill_w,
                bottom: meter_bg.bottom - 4,
            };
            draw_round_box(hdc, meter_fill, COL_GREEN, COL_GREEN, 8);
        }

        let hint_r = RECT {
            left: 24,
            top: 196,
            right: CLIENT_W - 24,
            bottom: 224,
        };
        draw_text(
            hdc,
            "Select omamic Microphone in Discord, Meet, or OBS.",
            hint_r,
            COL_SUBTEXT0,
            *font_regular,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        let btn_mic = default_mic_btn_rect();
        draw_round_box(hdc, btn_mic, COL_SURFACE0, COL_MAUVE, 10);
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
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        let btn_done = done_btn_rect();
        draw_round_box(hdc, btn_done, COL_MAUVE, COL_MAUVE, 10);
        draw_text(
            hdc,
            "Done",
            btn_done,
            COL_BASE,
            *font_bold,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    } else {
        // 2. QR Pairing State
        let title_r = RECT {
            left: 24,
            top: 56,
            right: CLIENT_W - 24,
            bottom: 82,
        };
        draw_text(
            hdc,
            "Scan with omamic on your phone",
            title_r,
            COL_TEXT,
            *font_bold,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        let code = state
            .ui
            .pairing_uri()
            .and_then(|uri| QrCode::new(uri.as_bytes()).ok());
        if let Some(code) = code {
            let width = code.width() as i32;
            let quiet = 2;
            let card_size = 196;
            let module_px = (card_size / (width + quiet * 2)).max(2);
            let total_px = (width + quiet * 2) * module_px;
            let ox = (CLIENT_W - total_px) / 2;
            let oy = 90;

            let card = RECT {
                left: ox - 6,
                top: oy - 6,
                right: ox + total_px + 6,
                bottom: oy + total_px + 6,
            };
            draw_round_box(hdc, card, COL_TEXT, COL_TEXT, 12);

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
            // No URI yet, or a URI too long for a QR symbol: say so instead
            // of leaving an empty card.
            let card = RECT {
                left: 48,
                top: 90,
                right: CLIENT_W - 48,
                bottom: 286,
            };
            draw_round_box(hdc, card, COL_MANTLE, COL_SURFACE0, 12);
            draw_text(
                hdc,
                "QR unavailable — enter IP manually",
                card,
                COL_SUBTEXT0,
                *font_regular,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        let ep_text = state
            .ui
            .pairing_endpoint()
            .unwrap_or_else(|| "Starting listener...".into());
        let ep_r = RECT {
            left: 24,
            top: 300,
            right: CLIENT_W - 24,
            bottom: 322,
        };
        draw_text(
            hdc,
            &ep_text,
            ep_r,
            COL_MAUVE,
            *font_mono,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        let sub_r = RECT {
            left: 24,
            top: 324,
            right: CLIENT_W - 24,
            bottom: 346,
        };
        draw_text(
            hdc,
            "Auto-approves while this window is open",
            sub_r,
            COL_SUBTEXT0,
            *font_small,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }

    let _ = DT_LEFT;
    let _ = HBRUSH::default();
}

/// Attempts to set the VB-CABLE capture endpoint as the default Windows
/// microphone, so calling apps pick up what the phone sends without setup.
fn set_default_omamic_mic() -> bool {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE_ACTIVE, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eCommunications,
        eConsole, eMultimedia,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize, STGM_READ,
    };
    use windows::core::{GUID, HRESULT, PCWSTR};

    /// Frees the COM apartment this thread initialized, and nothing when COM
    /// was already initialized by someone else.
    struct ComGuard(bool);
    impl ComGuard {
        fn init() -> Self {
            // SAFETY: initializes COM on the calling UI thread.
            Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
        }
    }
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: only the call that initialized the apartment
                // uninitializes it.
                unsafe { CoUninitialize() };
            }
        }
    }

    #[windows::core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    unsafe trait IPolicyConfig: windows::core::IUnknown {
        fn get_mix_format(&self, device_id: PCWSTR, format: *mut *mut c_void) -> HRESULT;
        fn get_device_format(
            &self,
            device_id: PCWSTR,
            default: i32,
            format: *mut *mut c_void,
        ) -> HRESULT;
        fn reset_device_format(&self, device_id: PCWSTR) -> HRESULT;
        fn set_device_format(
            &self,
            device_id: PCWSTR,
            ep: *const c_void,
            mix: *const c_void,
        ) -> HRESULT;
        fn get_processing_period(
            &self,
            device_id: PCWSTR,
            default: i32,
            pm1: *mut i64,
            pm2: *mut i64,
        ) -> HRESULT;
        fn set_processing_period(&self, device_id: PCWSTR, pm: *mut i64) -> HRESULT;
        fn get_share_mode(&self, device_id: PCWSTR, mode: *mut c_void) -> HRESULT;
        fn set_share_mode(&self, device_id: PCWSTR, mode: *const c_void) -> HRESULT;
        fn get_property_value(
            &self,
            device_id: PCWSTR,
            fx: i32,
            key: *const c_void,
            pv: *mut c_void,
        ) -> HRESULT;
        fn set_property_value(
            &self,
            device_id: PCWSTR,
            fx: i32,
            key: *const c_void,
            pv: *const c_void,
        ) -> HRESULT;
        fn set_default_endpoint(&self, device_id: PCWSTR, role: i32) -> HRESULT;
    }

    const CLSID_POLICY_CONFIG_CLIENT: GUID =
        GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    let _com = ComGuard::init();

    // SAFETY: enumerates active capture endpoints to locate VB-CABLE.
    let Ok(enumerator): windows::core::Result<IMMDeviceEnumerator> =
        (unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) })
    else {
        return false;
    };
    // SAFETY: enumerates active capture devices.
    let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) })
    else {
        return false;
    };
    // SAFETY: queries device count.
    let Ok(count) = (unsafe { collection.GetCount() }) else {
        return false;
    };

    let mut target_id = None;
    for i in 0..count {
        // SAFETY: gets capture device `i`.
        let Ok(device) = (unsafe { collection.Item(i) }) else {
            continue;
        };
        // SAFETY: opens device property store.
        let Ok(store) = (unsafe { device.OpenPropertyStore(STGM_READ) }) else {
            continue;
        };
        // SAFETY: reads friendly name property.
        let Ok(prop) = (unsafe { store.GetValue(&PKEY_Device_FriendlyName) }) else {
            continue;
        };
        // SAFETY: converts PROPVARIANT to an owned PWSTR.
        let Ok(name_pwstr) = (unsafe { PropVariantToStringAlloc(&prop) }) else {
            continue;
        };
        // SAFETY: reads the UTF-16 string, then frees the allocated copy.
        let name = unsafe { name_pwstr.to_string() }.unwrap_or_default();
        // SAFETY: the buffer came from PropVariantToStringAlloc, so we own it.
        unsafe { CoTaskMemFree(Some(name_pwstr.0 as *const c_void)) };
        // SAFETY: retrieves the endpoint id, also caller-owned.
        let Ok(id) = (unsafe { device.GetId() }) else {
            continue;
        };
        // SAFETY: reads the UTF-16 endpoint id before freeing it.
        let id_text = unsafe { id.to_string() }.unwrap_or_default();
        // SAFETY: the id buffer belongs to us after GetId.
        unsafe { CoTaskMemFree(Some(id.0 as *const c_void)) };
        // Name first so people can rename nothing: the devnode service is the
        // authority, but a localized "CABLE Output" is cheap to trust.
        if name.to_ascii_lowercase().contains("cable output")
            || crate::audio::wasapi::is_cable_id(&id_text)
        {
            target_id = Some(
                id_text
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect::<Vec<u16>>(),
            );
            break;
        }
    }

    let Some(id) = target_id else {
        return false;
    };
    // SAFETY: creates `CPolicyConfigClient` COM instance.
    let Ok(policy): windows::core::Result<IPolicyConfig> =
        (unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) })
    else {
        return false;
    };
    let id = PCWSTR(id.as_ptr());

    // SAFETY: sets the virtual mic as default for Console role.
    let c_ok = unsafe { policy.set_default_endpoint(id, eConsole.0).is_ok() };
    // SAFETY: sets the virtual mic as default for Multimedia role.
    let m_ok = unsafe { policy.set_default_endpoint(id, eMultimedia.0).is_ok() };
    // SAFETY: sets the virtual mic as default for Communications role.
    let k_ok = unsafe { policy.set_default_endpoint(id, eCommunications.0).is_ok() };
    c_ok && m_ok && k_ok
}
