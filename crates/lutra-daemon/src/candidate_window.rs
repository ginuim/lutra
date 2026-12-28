//! Soft, rounded, non-activating dark UI windows hosted in `lutra-daemon`:
//! 1. Candidate popup window:
//!    - Tada-inspired deep midnight-indigo rounded card (15px radius) with soft drop shadow
//!    - Compact single-row mode & expandable 4×5 grid mode (`▾`/`▴` or `Tab`) with click-to-select
//!    - Anti-aliased tada-style white & periwinkle otter mascot badge, full-capsule `中`/`En` pill,
//!      crisp vector pagination arrows, and responsive mouse hover highlights
//! 2. Floating pill status bar (`--portable` mode):
//!    - Full-capsule draggable dark pill with the plump otter badge, `"小水獭"` wordmark,
//!      clickable `中`/`En` mode toggle, and hover-highlighted vector `×` exit button
//!
//! All windows use `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED`
//! with `UpdateLayeredWindow` (per-pixel alpha) and handle `WM_MOUSEACTIVATE => MA_NOACTIVATE`
//! so clicking or hovering them NEVER steals focus.

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, Mutex};
use std::thread;

use lutra_protocol::{CandidateState, CaretRect};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject,
    DrawTextW, GdiFlush, GetDC, GetMonitorInfoW, GetTextExtentPoint32W, MonitorFromPoint,
    ReleaseDC, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER,
    ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DRAW_TEXT_FORMAT,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    FF_DONTCARE, FW_MEDIUM, FW_NORMAL, FW_SEMIBOLD, HBITMAP, HDC, HFONT, HGDIOBJ, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, GetWindowRect,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SetCursor, SetForegroundWindow, SetWindowPos, ShowWindow, SystemParametersInfoW,
    TrackPopupMenu, TranslateMessage, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, HICON,
    HTCLIENT, HTTRANSPARENT, HWND_TOPMOST, ICONINFO, IDC_ARROW, IDC_HAND, MA_NOACTIVATE,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SPI_GETWORKAREA, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, ULW_ALPHA, WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_ERASEBKGND,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCHITTEST,
    WM_NULL, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::ui_render::{sdf_round_rect, theme, Canvas, ChevronDir, Rgba};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_LUTRA_REFRESH: u32 = WM_APP + 1;
const WM_LUTRA_STATUS_REFRESH: u32 = WM_APP + 2;
const WM_LUTRA_TRAY_ICON: u32 = WM_APP + 3;
const WM_LUTRA_SHUTDOWN: u32 = WM_APP + 4;

const TRAY_ICON_UID: u32 = 1;
const MENU_ID_TOGGLE_MODE: u32 = 1001;
const MENU_ID_TOGGLE_BAR: u32 = 1002;
const MENU_ID_SETTINGS: u32 = 1004;
const MENU_ID_QUIT: u32 = 1003;

// Logical (96-DPI) metrics for the rounded candidate popup.
const SHADOW_PAD_X: f32 = 12.0;
const SHADOW_PAD_TOP: f32 = 9.0;
const SHADOW_PAD_BOT: f32 = 16.0;
const POPUP_RADIUS: f32 = 15.0;
const HEADER_HEIGHT: f32 = 30.0;
const ROW_HEIGHT: f32 = 26.0;
const ROW_GAP: f32 = 4.0;
const ROW_TOP_GAP: f32 = 5.0;
const WIN_BOTTOM_PAD: f32 = 7.0;
const COMPACT_HEIGHT: f32 = HEADER_HEIGHT + ROW_TOP_GAP + ROW_HEIGHT + WIN_BOTTOM_PAD;
const GRID_COLS: usize = 5;
const PAD_X: f32 = 12.0;
const PILL_PAD_X: f32 = 9.0;
const ITEM_GAP: f32 = 6.0;
const MIN_WIN_WIDTH: f32 = 176.0;
const MAX_WIN_WIDTH: f32 = 740.0;

// Logical (96-DPI) metrics for the full-capsule floating status bar.
const BAR_CARD_W: f32 = 192.0;
const BAR_CARD_H: f32 = 38.0;
const BAR_DIVIDER_X: f32 = 86.0;
const BAR_TOGGLE_LEFT: f32 = 94.0;
const BAR_TOGGLE_RIGHT: f32 = 132.0;
const BAR_MINIMIZE_CENTER_X: f32 = 149.0;
const BAR_CLOSE_CENTER_X: f32 = 173.0;

/// Interactive actions emitted by clicking controls on the candidate popup or status bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAction {
    ToggleMode,
    OpenSettings,
    ConfigUpdated,
    Quit,
    ToggleExpand,
    PrevPage,
    NextPage,
    SelectCandidate(usize),
}

pub type UiActionCallback = Arc<dyn Fn(UiAction) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum BarHover {
    #[default]
    None,
    ToggleMode,
    Minimize,
    Close,
}

#[derive(Default)]
struct UiModel {
    state: CandidateState,
    caret: CaretRect,
    visible: bool,
    chinese_mode: bool,
    tray_enabled: bool,
    show_status_bar: bool,
    on_action: Option<UiActionCallback>,
    // Cached hit-test rectangles inside the layered candidate popup window (client px).
    popup_card_rect: RECT,
    popup_card_radius: f32,
    popup_toggle_rect: RECT,
    popup_expand_rect: RECT,
    popup_prev_rect: RECT,
    popup_next_rect: RECT,
    popup_item_rects: Vec<(RECT, usize)>,
    popup_hover: Option<UiAction>,
    // Cached hit-test rectangles inside the layered floating status bar window (client px).
    bar_card_rect: RECT,
    bar_card_radius: f32,
    bar_toggle_rect: RECT,
    bar_minimize_rect: RECT,
    bar_close_rect: RECT,
    bar_hover: BarHover,
}

#[derive(Clone)]
pub struct CandidateWindowHandle {
    model: Arc<Mutex<UiModel>>,
    popup_hwnd: Arc<Mutex<Option<isize>>>,
    bar_hwnd: Arc<Mutex<Option<isize>>>,
}

impl CandidateWindowHandle {
    pub fn spawn() -> Self {
        let model = Arc::new(Mutex::new(UiModel {
            chinese_mode: true,
            ..Default::default()
        }));
        let popup_slot = Arc::new(Mutex::new(None));
        let bar_slot = Arc::new(Mutex::new(None));

        let m = Arc::clone(&model);
        let p = Arc::clone(&popup_slot);
        let b = Arc::clone(&bar_slot);
        thread::spawn(move || {
            run_ui_thread(m, p, b);
        });

        Self {
            model,
            popup_hwnd: popup_slot,
            bar_hwnd: bar_slot,
        }
    }

    /// Enable the taskbar tray icon and optional floating status bar (used in `--portable` mode).
    pub fn enable_status_bar(&self, on_action: UiActionCallback, show_floating_bar: bool) {
        if let Ok(mut m) = self.model.lock() {
            m.tray_enabled = true;
            m.show_status_bar = show_floating_bar;
            m.on_action = Some(on_action);
        }
        self.notify_status_refresh();
    }

    /// Cleanly remove the taskbar tray icon and stop the UI message loop on exit.
    pub fn shutdown(&self) {
        if let Ok(guard) = self.bar_hwnd.lock() {
            if let Some(raw) = *guard {
                unsafe {
                    let _ = PostMessageW(
                        HWND(raw as *mut _),
                        WM_LUTRA_SHUTDOWN,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }

    pub fn set_chinese_mode(&self, chinese: bool) {
        if let Ok(mut m) = self.model.lock() {
            m.chinese_mode = chinese;
        }
        self.notify_refresh();
        self.notify_status_refresh();
    }

    pub fn update_candidates(&self, state: CandidateState) {
        if let Ok(mut m) = self.model.lock() {
            m.visible = !state.preedit.is_empty() && !state.candidates.is_empty();
            m.state = state;
            m.popup_hover = None;
        }
        self.notify_refresh();
    }

    pub fn update_caret(&self, rect: CaretRect) {
        if let Ok(mut m) = self.model.lock() {
            m.caret = rect;
        }
        self.notify_refresh();
    }

    pub fn hide(&self) {
        if let Ok(mut m) = self.model.lock() {
            m.visible = false;
            m.state = CandidateState::default();
            m.popup_item_rects.clear();
            m.popup_hover = None;
        }
        self.notify_refresh();
    }

    fn notify_refresh(&self) {
        if let Ok(guard) = self.popup_hwnd.lock() {
            if let Some(raw) = *guard {
                unsafe {
                    let _ = PostMessageW(
                        HWND(raw as *mut _),
                        WM_LUTRA_REFRESH,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }

    fn notify_status_refresh(&self) {
        if let Ok(guard) = self.bar_hwnd.lock() {
            if let Some(raw) = *guard {
                unsafe {
                    let _ = PostMessageW(
                        HWND(raw as *mut _),
                        WM_LUTRA_STATUS_REFRESH,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }
}

#[derive(Default)]
struct DragState {
    dragging: bool,
    start_cursor: POINT,
    start_win_pos: POINT,
}

#[derive(Default)]
struct TrayState {
    added: bool,
    cn_icon: Option<HICON>,
    en_icon: Option<HICON>,
    taskbar_created_msg: u32,
}

thread_local! {
    static UI_MODEL: std::cell::RefCell<Option<Arc<Mutex<UiModel>>>> = const { std::cell::RefCell::new(None) };
    static BAR_DRAG: std::cell::RefCell<DragState> = const { std::cell::RefCell::new(DragState {
        dragging: false,
        start_cursor: POINT { x: 0, y: 0 },
        start_win_pos: POINT { x: 0, y: 0 },
    }) };
    static TRAY_STATE: std::cell::RefCell<TrayState> = const { std::cell::RefCell::new(TrayState {
        added: false,
        cn_icon: None,
        en_icon: None,
        taskbar_created_msg: 0,
    }) };
}

fn ui_prefs_path() -> Option<PathBuf> {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            return Some(PathBuf::from(appdata).join("Lutra").join("ui_prefs.txt"));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return Some(dir.join("ui_prefs.txt"));
        }
    }
    None
}

/// Load persisted floating status bar visibility. Defaults to `false` (collapsed in taskbar tray).
pub fn load_floating_bar_pref() -> bool {
    let Some(path) = ui_prefs_path() else {
        return false;
    };
    let Ok(content) = std::fs::read_to_string(path) else {
        return false;
    };
    for line in content.lines() {
        if let Some(val) = line.trim().strip_prefix("floating_bar=") {
            return matches!(val.trim(), "1" | "true" | "yes");
        }
    }
    false
}

fn save_floating_bar_pref(visible: bool) {
    let Some(path) = ui_prefs_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, format!("floating_bar={}\n", if visible { 1 } else { 0 }));
}

fn emit_action(action: UiAction) {
    let cb = UI_MODEL.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|arc| arc.lock().ok().and_then(|m| m.on_action.clone()))
    });
    if let Some(f) = cb {
        f(action);
    }
}

#[inline]
fn rect_contains(r: &RECT, x: i32, y: i32) -> bool {
    r.right > r.left && r.bottom > r.top && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

#[inline]
fn spx(logical: f32, scale: f32) -> i32 {
    (logical * scale).round() as i32
}

unsafe fn window_dpi_scale(hwnd: HWND) -> f32 {
    let dpi = GetDpiForWindow(hwnd);
    if dpi >= 96 {
        (dpi as f32 / 96.0).clamp(1.0, 3.0)
    } else {
        1.0
    }
}

unsafe fn track_mouse_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    let _ = TrackMouseEvent(&mut tme);
}

fn run_ui_thread(
    model: Arc<Mutex<UiModel>>,
    popup_slot: Arc<Mutex<Option<isize>>>,
    bar_slot: Arc<Mutex<Option<isize>>>,
) {
    UI_MODEL.with(|cell| {
        *cell.borrow_mut() = Some(model);
    });

    unsafe {
        let taskbar_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        TRAY_STATE.with(|t| {
            t.borrow_mut().taskbar_created_msg = taskbar_msg;
        });

        let hinstance = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(_) => return,
        };
        let arrow_cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();

        // 1. Candidate popup window (per-pixel alpha layered window).
        let popup_class = w!("LutraCandidateWindowClass");
        let wc_popup = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(popup_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: arrow_cursor,
            lpszClassName: popup_class,
            ..Default::default()
        };
        RegisterClassExW(&wc_popup);

        if let Ok(hwnd) = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            popup_class,
            w!("Lutra Candidates"),
            WS_POPUP,
            0,
            0,
            240,
            96,
            None,
            None,
            hinstance,
            None,
        ) {
            if let Ok(mut slot) = popup_slot.lock() {
                *slot = Some(hwnd.0 as isize);
            }
        }

        // 2. Floating draggable capsule status bar window (bottom-right above taskbar).
        let bar_class = w!("LutraStatusBarClass");
        let wc_bar = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(bar_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: arrow_cursor,
            lpszClassName: bar_class,
            ..Default::default()
        };
        RegisterClassExW(&wc_bar);

        let mut wa = RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        };
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut wa as *mut _ as *mut _),
            Default::default(),
        );

        if let Ok(bar_hwnd) = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            bar_class,
            w!("Lutra Bar"),
            WS_POPUP,
            wa.right - 220,
            wa.bottom - 80,
            200,
            64,
            None,
            None,
            hinstance,
            None,
        ) {
            let scale = window_dpi_scale(bar_hwnd);
            let card_w = spx(BAR_CARD_W, scale);
            let card_h = spx(BAR_CARD_H, scale);
            let pad_x = spx(SHADOW_PAD_X, scale);
            let pad_top = spx(SHADOW_PAD_TOP, scale);
            let init_card_x = (wa.right - card_w - spx(24.0, scale)).max(wa.left + 12);
            let init_card_y = (wa.bottom - card_h - spx(16.0, scale)).max(wa.top + 12);
            let _ = SetWindowPos(
                bar_hwnd,
                HWND_TOPMOST,
                init_card_x - pad_x,
                init_card_y - pad_top,
                card_w + pad_x * 2,
                card_h + pad_top + spx(SHADOW_PAD_BOT, scale),
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            if let Ok(mut slot) = bar_slot.lock() {
                *slot = Some(bar_hwnd.0 as isize);
            }
            let _ = PostMessageW(bar_hwnd, WM_LUTRA_STATUS_REFRESH, WPARAM(0), LPARAM(0));
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// ---------------------------------------------------------------------------
// 32-bit top-down DIB surface + anti-aliased text compositor
// ---------------------------------------------------------------------------

struct DibSurface {
    hdc: HDC,
    hbmp: HBITMAP,
    old_bmp: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl DibSurface {
    unsafe fn new(width: i32, height: i32) -> Option<Self> {
        let w = width.max(1);
        let h = height.max(1);
        let screen_dc = GetDC(None);
        let hdc = CreateCompatibleDC(screen_dc);
        let _ = ReleaseDC(None, screen_dc);
        if hdc.is_invalid() {
            return None;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut c_void = ptr::null_mut();
        let Ok(hbmp) = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(hdc);
            return None;
        };
        if bits.is_null() {
            let _ = DeleteObject(hbmp);
            let _ = DeleteDC(hdc);
            return None;
        }

        let old_bmp = SelectObject(hdc, hbmp);
        let surface = Self {
            hdc,
            hbmp,
            old_bmp,
            bits: bits as *mut u8,
            width: w,
            height: h,
        };
        surface.as_mut_slice().fill(0);
        Some(surface)
    }

    #[inline]
    fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.width * self.height * 4) as usize) }
    }

    #[inline]
    fn as_mut_slice(&self) -> &mut [u8] {
        unsafe {
            std::slice::from_raw_parts_mut(self.bits, (self.width * self.height * 4) as usize)
        }
    }

    fn clear_rect(&self, rc: RECT) {
        let x0 = rc.left.max(0);
        let y0 = rc.top.max(0);
        let x1 = rc.right.min(self.width);
        let y1 = rc.bottom.min(self.height);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let buf = self.as_mut_slice();
        let stride = self.width as usize * 4;
        for y in y0..y1 {
            let row = y as usize * stride;
            buf[row + x0 as usize * 4..row + x1 as usize * 4].fill(0);
        }
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.hdc, self.old_bmp);
            let _ = DeleteObject(self.hbmp);
            let _ = DeleteDC(self.hdc);
        }
    }
}

unsafe fn make_ui_font(px_height: i32, weight: i32) -> HFONT {
    CreateFontW(
        -px_height.max(8),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        ANTIALIASED_QUALITY.0 as u32,
        (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
        w!("Microsoft YaHei UI"),
    )
}

unsafe fn measure_text_width(hdc: HDC, text: &str) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut sz = SIZE::default();
    if GetTextExtentPoint32W(hdc, &wide, &mut sz).as_bool() {
        sz.cx
    } else {
        (text.chars().count() as i32) * 12
    }
}

/// Draw crisp grayscale anti-aliased text onto a premultiplied BGRA `Canvas`.
unsafe fn draw_aa_text(
    canvas: &mut Canvas<'_>,
    mask: &DibSurface,
    text: &str,
    rect: RECT,
    font: HFONT,
    color: Rgba,
    flags: DRAW_TEXT_FORMAT,
) {
    if text.is_empty() || rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    // Pad clear/composite bounds slightly so overhanging glyphs are never clipped.
    let pad_rc = RECT {
        left: (rect.left - 2).max(0),
        top: (rect.top - 2).max(0),
        right: (rect.right + 2).min(mask.width),
        bottom: (rect.bottom + 2).min(mask.height),
    };
    mask.clear_rect(pad_rc);

    let old_f = SelectObject(mask.hdc, font);
    let _ = SetBkMode(mask.hdc, TRANSPARENT);
    SetTextColor(mask.hdc, COLORREF(0x00FF_FFFF));

    let mut draw_rc = rect;
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    DrawTextW(mask.hdc, &mut wide, &mut draw_rc, flags);
    let _ = GdiFlush();
    SelectObject(mask.hdc, old_f);

    canvas.composite_text_mask(
        mask.as_slice(),
        mask.width,
        pad_rc.left,
        pad_rc.top,
        pad_rc.right,
        pad_rc.bottom,
        color,
    );
}

unsafe fn present_layered(
    hwnd: HWND,
    surface: &DibSurface,
    dst_pos: Option<POINT>,
    ensure_show: bool,
) {
    let src_pt = POINT { x: 0, y: 0 };
    let size = SIZE {
        cx: surface.width,
        cy: surface.height,
    };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let _ = UpdateLayeredWindow(
        hwnd,
        None,
        dst_pos.as_ref().map(|p| p as *const POINT),
        Some(&size),
        surface.hdc,
        Some(&src_pt),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    );
    if ensure_show {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
    }
}

/// Draw the full-capsule `中` / `En` mode pill with tada periwinkle styling and hover glow.
unsafe fn draw_mode_pill(
    canvas: &mut Canvas<'_>,
    mask: &DibSurface,
    rect: RECT,
    chinese_mode: bool,
    hovered: bool,
    font: HFONT,
    scale: f32,
) {
    let x0 = rect.left as f32;
    let y0 = rect.top as f32;
    let x1 = rect.right as f32;
    let y1 = rect.bottom as f32;
    let r = (y1 - y0) * 0.5;

    if chinese_mode {
        let (top, bot) = if hovered {
            (theme::ACCENT_HOVER_TOP, theme::ACCENT_HOVER_BOT)
        } else {
            (theme::ACCENT_TOP, theme::ACCENT_BOT)
        };
        canvas.fill_round_rect_vgrad(x0, y0, x1, y1, r, top, bot);
        canvas.stroke_round_rect_vgrad(
            x0,
            y0,
            x1,
            y1,
            r,
            1.0 * scale.max(1.0),
            theme::ACCENT_BORDER,
            theme::ACCENT_BORDER,
        );
    } else {
        let bg = if hovered {
            theme::MODE_EN_BG_HOVER
        } else {
            theme::MODE_EN_BG
        };
        canvas.fill_round_rect(x0, y0, x1, y1, r, bg);
        canvas.stroke_round_rect_vgrad(
            x0,
            y0,
            x1,
            y1,
            r,
            1.0 * scale.max(1.0),
            theme::MODE_EN_BORDER,
            theme::MODE_EN_BORDER,
        );
    }

    let label = if chinese_mode { "中" } else { "En" };
    let txt_col = if chinese_mode {
        theme::MODE_CN_TEXT
    } else {
        theme::MODE_EN_TEXT
    };
    draw_aa_text(
        canvas,
        mask,
        label,
        rect,
        font,
        txt_col,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
    );
}

// ---------------------------------------------------------------------------
// Candidate popup WndProc
// ---------------------------------------------------------------------------

unsafe fn hit_test_popup(lx: i32, ly: i32) -> Option<UiAction> {
    UI_MODEL.with(|cell| {
        let borrow = cell.borrow();
        let arc = borrow.as_ref()?;
        let m = arc.lock().ok()?;

        if rect_contains(&m.popup_toggle_rect, lx, ly) {
            return Some(UiAction::ToggleMode);
        }
        if rect_contains(&m.popup_expand_rect, lx, ly) {
            return Some(UiAction::ToggleExpand);
        }
        if rect_contains(&m.popup_prev_rect, lx, ly) {
            return Some(UiAction::PrevPage);
        }
        if rect_contains(&m.popup_next_rect, lx, ly) {
            return Some(UiAction::NextPage);
        }
        for &(r, idx) in &m.popup_item_rects {
            if rect_contains(&r, lx, ly) {
                return Some(UiAction::SelectCandidate(idx));
            }
        }
        None
    })
}

unsafe fn popup_point_in_card(lx: i32, ly: i32) -> bool {
    UI_MODEL.with(|cell| {
        let borrow = cell.borrow();
        let Some(arc) = borrow.as_ref() else {
            return true;
        };
        let Ok(m) = arc.lock() else {
            return true;
        };
        let rc = m.popup_card_rect;
        if rc.right <= rc.left || rc.bottom <= rc.top {
            return true;
        }
        sdf_round_rect(
            lx as f32 + 0.5,
            ly as f32 + 0.5,
            rc.left as f32,
            rc.top as f32,
            rc.right as f32,
            rc.bottom as f32,
            m.popup_card_radius,
        ) <= 0.5
    })
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST => {
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            if popup_point_in_card(sx - wr.left, sy - wr.top) {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            let action = hit_test_popup(pt.x - wr.left, pt.y - wr.top);
            let cursor_id = if action.is_some() {
                IDC_HAND
            } else {
                IDC_ARROW
            };
            if let Ok(cur) = LoadCursorW(None, cursor_id) {
                SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            track_mouse_leave(hwnd);
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let next_hover = hit_test_popup(x, y);
            let changed = UI_MODEL.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .and_then(|arc| {
                        arc.lock().ok().map(|mut m| {
                            if m.popup_hover != next_hover {
                                m.popup_hover = next_hover;
                                true
                            } else {
                                false
                            }
                        })
                    })
                    .unwrap_or(false)
            });
            if changed {
                refresh_popup(hwnd, false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let changed = UI_MODEL.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .and_then(|arc| {
                        arc.lock().ok().map(|mut m| {
                            if m.popup_hover.is_some() {
                                m.popup_hover = None;
                                true
                            } else {
                                false
                            }
                        })
                    })
                    .unwrap_or(false)
            });
            if changed {
                refresh_popup(hwnd, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(action) = hit_test_popup(x, y) {
                emit_action(action);
            }
            LRESULT(0)
        }
        WM_LUTRA_REFRESH => {
            refresh_popup(hwnd, true);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Shrink the widest slots proportionally (water-filling) when total width
/// exceeds `budget`, guaranteeing `sum(widths) + gaps <= budget`.
fn fit_widths_to_budget(widths: &mut [i32], budget: i32, gap: i32, min_w: i32) {
    let n = widths.len();
    if n == 0 || budget <= 0 {
        return;
    }
    let total_gap = (n.saturating_sub(1) as i32) * gap;
    let max_items = (budget - total_gap).max(n as i32);
    let sum: i32 = widths.iter().sum();
    if sum <= max_items {
        return;
    }
    let floor_w = min_w.min(max_items / n as i32).max(1);
    let mut excess = sum - max_items;
    while excess > 0 {
        let slack_total: i64 = widths.iter().map(|&w| (w - floor_w).max(0) as i64).sum();
        if slack_total <= 0 {
            break;
        }
        let mut reduced = 0i32;
        for w in widths.iter_mut() {
            let slack = (*w - floor_w).max(0);
            if slack > 0 && excess > 0 {
                let cut = (((slack as i64 * excess as i64) + slack_total - 1) / slack_total)
                    .min(slack as i64)
                    .min(excess as i64) as i32;
                *w -= cut;
                excess -= cut;
                reduced += cut;
            }
        }
        if reduced == 0 {
            break;
        }
    }
}

/// Trim long preedit from the left with a leading `…` so the latest typed pinyin stays visible.
unsafe fn fit_preedit_tail(hdc: HDC, preedit: &str, max_w: i32) -> String {
    if preedit.is_empty() || max_w <= 0 || measure_text_width(hdc, preedit) <= max_w {
        return preedit.to_string();
    }
    let chars: Vec<char> = preedit.chars().collect();
    for start in 1..chars.len() {
        let mut s = String::from("…");
        for &c in &chars[start..] {
            s.push(c);
        }
        if measure_text_width(hdc, &s) <= max_w {
            return s;
        }
    }
    format!("…{}", chars.last().copied().unwrap_or(' '))
}

unsafe fn compute_popup_card_size(hwnd: HWND, state: &CandidateState, scale: f32) -> (i32, i32) {
    let hdc = GetDC(hwnd);
    if hdc.is_invalid() {
        return (spx(240.0, scale), spx(COMPACT_HEIGHT, scale));
    }

    let font_pre = make_ui_font(spx(13.0, scale), FW_MEDIUM.0 as i32);
    let font_cand = make_ui_font(spx(15.0, scale), FW_NORMAL.0 as i32);
    let font_cand_bold = make_ui_font(spx(15.0, scale), FW_SEMIBOLD.0 as i32);

    let pad_x = spx(PAD_X, scale);
    let pill_pad_x = spx(PILL_PAD_X, scale);
    let item_gap = spx(ITEM_GAP, scale);
    let idx_gap = spx(3.0, scale);

    let old = SelectObject(hdc, font_pre);
    // Header: otter badge(20) + gap(8) + preedit + gap(12) + pager(<=36) + expand(22) + mode(28)
    let can_expand = state.total_candidates > GRID_COLS || state.expanded;
    let mut header_w = spx(28.0, scale) + measure_text_width(hdc, &state.preedit) + spx(14.0, scale) + spx(30.0, scale);
    if can_expand {
        header_w += spx(22.0, scale);
    }
    if state.page > 0 || state.has_next_page {
        header_w += spx(38.0, scale);
    }

    let mut max_row_w = 0i32;
    let row_count = if state.expanded {
        (state.candidates.len() + GRID_COLS - 1) / GRID_COLS
    } else {
        1
    };

    SelectObject(hdc, font_cand_bold);
    let idx_slot_w = ["1.", "2.", "3.", "4.", "5."]
        .iter()
        .map(|s| measure_text_width(hdc, s))
        .max()
        .unwrap_or(14);

    if state.expanded {
        let mut col_w = [0i32; GRID_COLS];
        for (i, c) in state.candidates.iter().enumerate() {
            let col = i % GRID_COLS;
            // Measure every cell with the same bold font & fixed digit gutter so
            // window width and columns NEVER shift when moving highlight up/down/left/right.
            let w = pill_pad_x + idx_slot_w + idx_gap + measure_text_width(hdc, &c.text) + pill_pad_x;
            col_w[col] = col_w[col].max(w);
        }
        max_row_w = col_w.iter().sum::<i32>() + (GRID_COLS.saturating_sub(1) as i32) * item_gap;
    } else {
        for (i, c) in state.candidates.iter().enumerate() {
            if i > 0 {
                max_row_w += item_gap;
            }
            let idx_str = format!("{}.", i + 1);
            max_row_w += pill_pad_x
                + measure_text_width(hdc, &idx_str)
                + idx_gap
                + measure_text_width(hdc, &c.text)
                + pill_pad_x;
        }
    }

    SelectObject(hdc, old);
    let _ = DeleteObject(font_pre);
    let _ = DeleteObject(font_cand);
    let _ = DeleteObject(font_cand_bold);
    let _ = ReleaseDC(hwnd, hdc);

    let card_w = (header_w.max(max_row_w) + pad_x * 2)
        .clamp(spx(MIN_WIN_WIDTH, scale), spx(MAX_WIN_WIDTH, scale));
    let card_h = if state.expanded {
        spx(
            HEADER_HEIGHT
                + ROW_TOP_GAP
                + (row_count as f32) * ROW_HEIGHT
                + (row_count.saturating_sub(1) as f32) * ROW_GAP
                + WIN_BOTTOM_PAD,
            scale,
        )
    } else {
        spx(COMPACT_HEIGHT, scale)
    };
    (card_w, card_h)
}

unsafe fn refresh_popup(hwnd: HWND, reposition: bool) {
    let snapshot = UI_MODEL.with(|cell| {
        cell.borrow().as_ref().and_then(|arc| {
            arc.lock()
                .ok()
                .map(|m| (m.visible, m.caret, m.state.clone(), m.chinese_mode, m.popup_hover))
        })
    });

    let Some((visible, caret, state, chinese_mode, hover)) = snapshot else {
        return;
    };

    if !visible {
        let _ = ShowWindow(hwnd, SW_HIDE);
        return;
    }

    let scale = window_dpi_scale(hwnd);
    let (card_w, card_h) = compute_popup_card_size(hwnd, &state, scale);
    let pad_l = spx(SHADOW_PAD_X, scale);
    let pad_t = spx(SHADOW_PAD_TOP, scale);
    let pad_r = spx(SHADOW_PAD_X, scale);
    let pad_b = spx(SHADOW_PAD_BOT, scale);
    let win_w = card_w + pad_l + pad_r;
    let win_h = card_h + pad_t + pad_b;

    let dst_pos = if reposition {
        let anchor_x = if caret.is_valid() { caret.left } else { 200 };
        let anchor_y = if caret.is_valid() {
            caret.bottom + spx(5.0, scale)
        } else {
            200
        };

        let monitor = MonitorFromPoint(
            POINT {
                x: anchor_x,
                y: anchor_y,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut card_x, mut card_y) = (anchor_x, anchor_y);
        if GetMonitorInfoW(monitor, &mut mi).as_bool() {
            let wa = mi.rcWork;
            if card_x + card_w > wa.right {
                card_x = (wa.right - card_w - spx(8.0, scale)).max(wa.left);
            }
            if card_y + card_h > wa.bottom {
                card_y = (caret.top - card_h - spx(5.0, scale)).max(wa.top);
            }
        }
        Some(POINT {
            x: card_x - pad_l,
            y: card_y - pad_t,
        })
    } else {
        None
    };

    let Some(surface) = DibSurface::new(win_w, win_h) else {
        return;
    };
    let Some(mask) = DibSurface::new(win_w, win_h) else {
        return;
    };

    let mut canvas = Canvas::new(win_w, win_h, surface.as_mut_slice());
    let card_rc = RECT {
        left: pad_l,
        top: pad_t,
        right: pad_l + card_w,
        bottom: pad_t + card_h,
    };
    let card_radius = POPUP_RADIUS * scale;

    canvas.draw_card_shell(
        card_rc.left as f32,
        card_rc.top as f32,
        card_rc.right as f32,
        card_rc.bottom as f32,
        card_radius,
        scale,
    );

    let pad_x = spx(PAD_X, scale);
    let header_h = spx(HEADER_HEIGHT, scale);
    let header_y = card_rc.top + header_h;

    canvas.draw_h_divider(
        (card_rc.left + pad_x) as f32,
        (card_rc.right - pad_x) as f32,
        header_y as f32,
        theme::DIVIDER,
    );

    let font_pre = make_ui_font(spx(13.0, scale), FW_MEDIUM.0 as i32);
    let font_mode = make_ui_font(spx(11.0, scale), FW_SEMIBOLD.0 as i32);
    let font_cand = make_ui_font(spx(15.0, scale), FW_NORMAL.0 as i32);
    let font_cand_bold = make_ui_font(spx(15.0, scale), FW_SEMIBOLD.0 as i32);

    let header_mid_y = card_rc.top as f32 + header_h as f32 * 0.5;

    // 1. Tada-inspired otter brand badge on the left of the header.
    let badge_r = 9.5 * scale;
    let badge_cx = card_rc.left as f32 + pad_x as f32 + badge_r;
    canvas.draw_tada_otter_badge(badge_cx, header_mid_y, badge_r);

    // 2. Right-aligned header controls (right -> left): [中/En]  [▾/▴]  [›] [‹]
    let mode_w = spx(28.0, scale);
    let mode_h = spx(18.0, scale);
    let next_toggle_rc = RECT {
        left: (card_rc.right - pad_x - mode_w).max(card_rc.left + pad_x),
        top: card_rc.top + (header_h - mode_h) / 2,
        right: (card_rc.right - pad_x).max(card_rc.left + pad_x + mode_w),
        bottom: card_rc.top + (header_h + mode_h) / 2,
    };
    draw_mode_pill(
        &mut canvas,
        &mask,
        next_toggle_rc,
        chinese_mode,
        hover == Some(UiAction::ToggleMode),
        font_mode,
        scale,
    );

    let mut right_edge = next_toggle_rc.left - spx(4.0, scale);
    let mut next_expand_rc = RECT::default();
    let mut next_prev_rc = RECT::default();
    let mut next_next_rc = RECT::default();

    // Expand/collapse button (shown when >5 candidates exist or currently expanded).
    if state.total_candidates > GRID_COLS || state.expanded {
        let btn_s = spx(18.0, scale);
        let expand_rc = RECT {
            left: (right_edge - btn_s).max(card_rc.left + pad_x + spx(22.0, scale)),
            top: card_rc.top + (header_h - btn_s) / 2,
            right: right_edge,
            bottom: card_rc.top + (header_h + btn_s) / 2,
        };
        next_expand_rc = expand_rc;
        let is_hov = hover == Some(UiAction::ToggleExpand);
        if is_hov {
            canvas.fill_round_rect(
                expand_rc.left as f32,
                expand_rc.top as f32,
                expand_rc.right as f32,
                expand_rc.bottom as f32,
                btn_s as f32 * 0.5,
                theme::HOVER_PILL,
            );
        }
        canvas.draw_chevron(
            (expand_rc.left + expand_rc.right) as f32 * 0.5,
            (expand_rc.top + expand_rc.bottom) as f32 * 0.5,
            7.2 * scale,
            if state.expanded {
                ChevronDir::Up
            } else {
                ChevronDir::Down
            },
            if is_hov {
                theme::ICON_HOVER
            } else {
                theme::ICON_NORMAL
            },
        );
        right_edge = expand_rc.left - spx(2.0, scale);
    }

    // Clickable vector pagination chevrons.
    if state.page > 0 || state.has_next_page {
        let btn_w = spx(16.0, scale);
        let btn_h = spx(18.0, scale);
        let next_rc = RECT {
            left: (right_edge - btn_w).max(card_rc.left + pad_x + spx(22.0, scale)),
            top: card_rc.top + (header_h - btn_h) / 2,
            right: right_edge,
            bottom: card_rc.top + (header_h + btn_h) / 2,
        };
        if state.has_next_page {
            next_next_rc = next_rc;
        }
        let next_hov = state.has_next_page && hover == Some(UiAction::NextPage);
        if next_hov {
            canvas.fill_round_rect(
                next_rc.left as f32,
                next_rc.top as f32,
                next_rc.right as f32,
                next_rc.bottom as f32,
                btn_h as f32 * 0.5,
                theme::HOVER_PILL,
            );
        }
        let next_col = if !state.has_next_page {
            theme::ICON_DISABLED
        } else if next_hov {
            theme::ICON_HOVER
        } else {
            theme::ICON_NORMAL
        };
        canvas.draw_chevron(
            (next_rc.left + next_rc.right) as f32 * 0.5,
            (next_rc.top + next_rc.bottom) as f32 * 0.5,
            6.8 * scale,
            ChevronDir::Right,
            next_col,
        );
        right_edge = next_rc.left - spx(1.0, scale);

        let prev_rc = RECT {
            left: (right_edge - btn_w).max(card_rc.left + pad_x + spx(22.0, scale)),
            top: card_rc.top + (header_h - btn_h) / 2,
            right: right_edge,
            bottom: card_rc.top + (header_h + btn_h) / 2,
        };
        if state.page > 0 {
            next_prev_rc = prev_rc;
        }
        let prev_hov = state.page > 0 && hover == Some(UiAction::PrevPage);
        if prev_hov {
            canvas.fill_round_rect(
                prev_rc.left as f32,
                prev_rc.top as f32,
                prev_rc.right as f32,
                prev_rc.bottom as f32,
                btn_h as f32 * 0.5,
                theme::HOVER_PILL,
            );
        }
        let prev_col = if state.page == 0 {
            theme::ICON_DISABLED
        } else if prev_hov {
            theme::ICON_HOVER
        } else {
            theme::ICON_NORMAL
        };
        canvas.draw_chevron(
            (prev_rc.left + prev_rc.right) as f32 * 0.5,
            (prev_rc.top + prev_rc.bottom) as f32 * 0.5,
            6.8 * scale,
            ChevronDir::Left,
            prev_col,
        );
        right_edge = prev_rc.left - spx(4.0, scale);
    }

    // 3. Pinyin preedit text (left-trimmed with `…` if wider than header space).
    let pre_left = card_rc.left + pad_x + spx(25.0, scale);
    let pre_rc = RECT {
        left: pre_left,
        top: card_rc.top + spx(2.0, scale),
        right: right_edge.max(pre_left + 10),
        bottom: header_y - spx(1.0, scale),
    };
    let old_pre_f = SelectObject(mask.hdc, font_pre);
    let fitted_preedit = fit_preedit_tail(mask.hdc, &state.preedit, pre_rc.right - pre_rc.left);
    SelectObject(mask.hdc, old_pre_f);
    draw_aa_text(
        &mut canvas,
        &mask,
        &fitted_preedit,
        pre_rc,
        font_pre,
        theme::PREEDIT_TEXT,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
    );

    // 4. Candidates (compact rounded row OR aligned 4×5 expanded grid).
    let pill_pad_x = spx(PILL_PAD_X, scale);
    let item_gap = spx(ITEM_GAP, scale);
    let idx_gap = spx(3.0, scale);
    let row_h = spx(ROW_HEIGHT, scale);
    let row_gap = spx(ROW_GAP, scale);
    let row_start_y = header_y + spx(ROW_TOP_GAP, scale);
    let cand_pill_r = 10.0 * scale;
    let avail_w = (card_rc.right - pad_x) - (card_rc.left + pad_x);
    let min_item_w = spx(46.0, scale);

    let mut next_item_rects: Vec<(RECT, usize)> = Vec::new();
    let old_meas = SelectObject(mask.hdc, font_cand_bold);
    let idx_slot_w = ["1.", "2.", "3.", "4.", "5."]
        .iter()
        .map(|s| measure_text_width(mask.hdc, s))
        .max()
        .unwrap_or(14);

    if state.expanded {
        let active_row = state.highlighted_index / GRID_COLS;
        let mut col_w = [0i32; GRID_COLS];
        for (i, c) in state.candidates.iter().enumerate() {
            let col = i % GRID_COLS;
            let iw = pill_pad_x
                + idx_slot_w
                + idx_gap
                + measure_text_width(mask.hdc, &c.text)
                + pill_pad_x;
            col_w[col] = col_w[col].max(iw);
        }
        let used_cols = state.candidates.len().min(GRID_COLS);
        fit_widths_to_budget(&mut col_w[..used_cols], avail_w, item_gap, min_item_w);

        let mut col_x = [card_rc.left + pad_x; GRID_COLS];
        for c in 1..GRID_COLS {
            col_x[c] = col_x[c - 1] + col_w[c - 1] + item_gap;
        }

        for (i, c) in state.candidates.iter().enumerate() {
            let row = i / GRID_COLS;
            let col = i % GRID_COLS;
            let item_left = col_x[col];
            let item_top = row_start_y + (row as i32) * (row_h + row_gap);
            let item_rc = RECT {
                left: item_left,
                top: item_top,
                right: (item_left + col_w[col]).min(card_rc.right - pad_x),
                bottom: item_top + row_h,
            };
            next_item_rects.push((item_rc, i));

            let is_active = i == state.highlighted_index;
            let is_hovered = hover == Some(UiAction::SelectCandidate(i));
            draw_candidate_pill(
                &mut canvas,
                &mask,
                item_rc,
                cand_pill_r,
                is_active,
                is_hovered,
                if row == active_row { Some(col + 1) } else { None },
                Some(idx_slot_w),
                &c.text,
                if is_active { font_cand_bold } else { font_cand },
                pill_pad_x,
                idx_gap,
                scale,
            );
        }
    } else {
        let mut item_widths: Vec<i32> = Vec::with_capacity(state.candidates.len());
        for (i, c) in state.candidates.iter().enumerate() {
            let idx_str = format!("{}.", i + 1);
            let idx_w = measure_text_width(mask.hdc, &idx_str);
            let txt_w = measure_text_width(mask.hdc, &c.text);
            item_widths.push(pill_pad_x + idx_w + idx_gap + txt_w + pill_pad_x);
        }
        fit_widths_to_budget(&mut item_widths, avail_w, item_gap, min_item_w);

        let mut cursor_x = card_rc.left + pad_x;
        for (i, c) in state.candidates.iter().enumerate() {
            let is_active = i == state.highlighted_index;
            let is_hovered = hover == Some(UiAction::SelectCandidate(i));
            let font = if is_active { font_cand_bold } else { font_cand };
            let item_w = item_widths[i];
            let item_rc = RECT {
                left: cursor_x,
                top: row_start_y,
                right: (cursor_x + item_w).min(card_rc.right - pad_x),
                bottom: row_start_y + row_h,
            };
            next_item_rects.push((item_rc, i));

            draw_candidate_pill(
                &mut canvas,
                &mask,
                item_rc,
                cand_pill_r,
                is_active,
                is_hovered,
                Some(i + 1),
                None,
                &c.text,
                font,
                pill_pad_x,
                idx_gap,
                scale,
            );

            cursor_x += item_w + item_gap;
        }
    }

    SelectObject(mask.hdc, old_meas);
    let _ = DeleteObject(font_pre);
    let _ = DeleteObject(font_mode);
    let _ = DeleteObject(font_cand);
    let _ = DeleteObject(font_cand_bold);

    // Update cached hit-test rects atomically.
    UI_MODEL.with(|cell| {
        if let Some(arc) = cell.borrow().as_ref() {
            if let Ok(mut m) = arc.lock() {
                m.popup_card_rect = card_rc;
                m.popup_card_radius = card_radius;
                m.popup_toggle_rect = next_toggle_rc;
                m.popup_expand_rect = next_expand_rc;
                m.popup_prev_rect = next_prev_rc;
                m.popup_next_rect = next_next_rc;
                m.popup_item_rects = next_item_rects;
            }
        }
    });

    present_layered(hwnd, &surface, dst_pos, true);
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_candidate_pill(
    canvas: &mut Canvas<'_>,
    mask: &DibSurface,
    item_rc: RECT,
    radius: f32,
    is_active: bool,
    is_hovered: bool,
    display_idx: Option<usize>,
    reserved_idx_slot_w: Option<i32>,
    text: &str,
    font: HFONT,
    pill_pad_x: i32,
    idx_gap: i32,
    scale: f32,
) {
    let x0 = item_rc.left as f32;
    let y0 = item_rc.top as f32;
    let x1 = item_rc.right as f32;
    let y1 = item_rc.bottom as f32;

    if is_active {
        let (top, bot) = if is_hovered {
            (theme::ACCENT_HOVER_TOP, theme::ACCENT_HOVER_BOT)
        } else {
            (theme::ACCENT_TOP, theme::ACCENT_BOT)
        };
        canvas.fill_round_rect_vgrad(x0, y0, x1, y1, radius, top, bot);
        canvas.stroke_round_rect_vgrad(
            x0,
            y0,
            x1,
            y1,
            radius,
            1.0 * scale.max(1.0),
            theme::ACCENT_BORDER,
            theme::ACCENT_BORDER,
        );
    } else if is_hovered {
        canvas.fill_round_rect(x0, y0, x1, y1, radius, theme::HOVER_PILL);
        canvas.stroke_round_rect_vgrad(
            x0,
            y0,
            x1,
            y1,
            radius,
            1.0 * scale.max(1.0),
            theme::HOVER_PILL_BORDER,
            theme::HOVER_PILL_BORDER,
        );
    }

    let mut text_left = item_rc.left + pill_pad_x;
    if let Some(slot_w) = reserved_idx_slot_w {
        if let Some(num) = display_idx {
            let idx_str = format!("{num}.");
            let idx_rc = RECT {
                left: text_left,
                top: item_rc.top,
                right: (text_left + slot_w).min(item_rc.right - pill_pad_x),
                bottom: item_rc.bottom,
            };
            draw_aa_text(
                canvas,
                mask,
                &idx_str,
                idx_rc,
                font,
                if is_active {
                    theme::IDX_ACTIVE
                } else {
                    theme::IDX_NORMAL
                },
                DT_RIGHT | DT_SINGLELINE | DT_VCENTER,
            );
        }
        // Always advance past the reserved digit gutter on every row so candidate
        // text stays locked in place when switching rows up/down.
        text_left += slot_w + idx_gap;
    } else if let Some(num) = display_idx {
        let idx_str = format!("{num}.");
        let old_f = SelectObject(mask.hdc, font);
        let idx_w = measure_text_width(mask.hdc, &idx_str);
        SelectObject(mask.hdc, old_f);

        let idx_rc = RECT {
            left: text_left,
            top: item_rc.top,
            right: (text_left + idx_w + 2).min(item_rc.right - pill_pad_x),
            bottom: item_rc.bottom,
        };
        draw_aa_text(
            canvas,
            mask,
            &idx_str,
            idx_rc,
            font,
            if is_active {
                theme::IDX_ACTIVE
            } else {
                theme::IDX_NORMAL
            },
            DT_LEFT | DT_SINGLELINE | DT_VCENTER,
        );
        text_left += idx_w + idx_gap;
    }

    let txt_rc = RECT {
        left: text_left,
        top: item_rc.top,
        right: (item_rc.right - pill_pad_x).max(text_left),
        bottom: item_rc.bottom,
    };
    draw_aa_text(
        canvas,
        mask,
        text,
        txt_rc,
        font,
        if is_active {
            theme::TEXT_ACTIVE
        } else {
            theme::TEXT_NORMAL
        },
        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
}

// ---------------------------------------------------------------------------
// Floating draggable capsule status bar WndProc (otter badge + 小水獭 | 中/En | ×)
// ---------------------------------------------------------------------------

unsafe fn hit_test_bar(lx: i32, ly: i32) -> BarHover {
    UI_MODEL.with(|cell| {
        let borrow = cell.borrow();
        let Some(arc) = borrow.as_ref() else {
            return BarHover::None;
        };
        let Ok(m) = arc.lock() else {
            return BarHover::None;
        };
        if rect_contains(&m.bar_toggle_rect, lx, ly) {
            BarHover::ToggleMode
        } else if rect_contains(&m.bar_minimize_rect, lx, ly) {
            BarHover::Minimize
        } else if rect_contains(&m.bar_close_rect, lx, ly) {
            BarHover::Close
        } else {
            BarHover::None
        }
    })
}

unsafe fn bar_point_in_card(lx: i32, ly: i32) -> bool {
    UI_MODEL.with(|cell| {
        let borrow = cell.borrow();
        let Some(arc) = borrow.as_ref() else {
            return true;
        };
        let Ok(m) = arc.lock() else {
            return true;
        };
        let rc = m.bar_card_rect;
        if rc.right <= rc.left || rc.bottom <= rc.top {
            return true;
        }
        sdf_round_rect(
            lx as f32 + 0.5,
            ly as f32 + 0.5,
            rc.left as f32,
            rc.top as f32,
            rc.right as f32,
            rc.bottom as f32,
            m.bar_card_radius,
        ) <= 0.5
    })
}

unsafe fn set_floating_bar_visible(hwnd: HWND, visible: bool) {
    UI_MODEL.with(|cell| {
        if let Some(arc) = cell.borrow().as_ref() {
            if let Ok(mut m) = arc.lock() {
                m.show_status_bar = visible;
                m.bar_hover = BarHover::None;
            }
        }
    });
    save_floating_bar_pref(visible);
    refresh_status_bar(hwnd);
}

unsafe fn toggle_floating_bar_visible(hwnd: HWND) {
    let next = UI_MODEL.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|arc| arc.lock().ok().map(|m| !m.show_status_bar))
            .unwrap_or(true)
    });
    set_floating_bar_visible(hwnd, next);
}

unsafe fn create_tray_hicon(chinese_mode: bool) -> Option<HICON> {
    let size = 32i32;
    let surface = DibSurface::new(size, size)?;
    {
        let mut canvas = Canvas::new(size, size, surface.as_mut_slice());
        canvas.draw_tray_otter_icon(chinese_mode);
    }
    // Convert premultiplied BGRA -> straight BGRA expected by CreateIconIndirect.
    for px in surface.as_mut_slice().chunks_exact_mut(4) {
        let a = px[3];
        if a > 0 && a < 255 {
            let a32 = a as u32;
            px[0] = ((px[0] as u32 * 255) / a32).min(255) as u8;
            px[1] = ((px[1] as u32 * 255) / a32).min(255) as u8;
            px[2] = ((px[2] as u32 * 255) / a32).min(255) as u8;
        }
    }
    let _ = GdiFlush();

    let mask_bytes = vec![0u8; ((size * size) / 8) as usize];
    let hbm_mask = CreateBitmap(
        size,
        size,
        1,
        1,
        Some(mask_bytes.as_ptr() as *const c_void),
    );
    let info = ICONINFO {
        fIcon: BOOL(1),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: surface.hbmp,
    };
    let icon = CreateIconIndirect(&info).ok();
    if !hbm_mask.0.is_null() {
        let _ = DeleteObject(hbm_mask);
    }
    icon
}

unsafe fn sync_tray_icon(hwnd: HWND, enabled: bool, chinese_mode: bool, force_readd: bool) {
    TRAY_STATE.with(|cell| {
        let mut tray = cell.borrow_mut();
        if !enabled {
            if tray.added {
                let nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: TRAY_ICON_UID,
                    ..Default::default()
                };
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                tray.added = false;
            }
            return;
        }

        if tray.cn_icon.is_none() {
            tray.cn_icon = create_tray_hicon(true);
        }
        if tray.en_icon.is_none() {
            tray.en_icon = create_tray_hicon(false);
        }
        let hicon = if chinese_mode {
            tray.cn_icon
        } else {
            tray.en_icon
        }
        .unwrap_or_default();

        let tip = if chinese_mode {
            "小水獭输入法 · 中文模式（左键切换中/英，右键菜单）"
        } else {
            "小水獭输入法 · 英文模式（左键切换中/英，右键菜单）"
        };
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_LUTRA_TRAY_ICON,
            hIcon: hicon,
            ..Default::default()
        };
        for (dst, src) in nid.szTip.iter_mut().take(127).zip(tip.encode_utf16()) {
            *dst = src;
        }

        if force_readd || !tray.added {
            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                tray.added = true;
            }
        } else if !Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() {
            tray.added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
        }
    });
}

unsafe fn destroy_tray_resources(hwnd: HWND) {
    TRAY_STATE.with(|cell| {
        let mut tray = cell.borrow_mut();
        if tray.added {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: TRAY_ICON_UID,
                ..Default::default()
            };
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            tray.added = false;
        }
        if let Some(ic) = tray.cn_icon.take() {
            let _ = DestroyIcon(ic);
        }
        if let Some(ic) = tray.en_icon.take() {
            let _ = DestroyIcon(ic);
        }
    });
}

unsafe fn show_tray_context_menu(hwnd: HWND) {
    let snapshot = UI_MODEL.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|arc| arc.lock().ok().map(|m| (m.chinese_mode, m.show_status_bar)))
    });
    let Some((chinese_mode, show_bar)) = snapshot else {
        return;
    };

    let Ok(hmenu) = CreatePopupMenu() else {
        return;
    };

    let mode_label: Vec<u16> = if chinese_mode {
        "切换为英文 (En)\0".encode_utf16().collect()
    } else {
        "切换为中文 (中)\0".encode_utf16().collect()
    };
    let bar_label: Vec<u16> = "显示悬浮状态条\0".encode_utf16().collect();
    let settings_label: Vec<u16> = "设置（词库 / 快捷键）…\0".encode_utf16().collect();
    let quit_label: Vec<u16> = "退出小水獭\0".encode_utf16().collect();

    let _ = AppendMenuW(
        hmenu,
        MF_STRING,
        MENU_ID_TOGGLE_MODE as usize,
        PCWSTR(mode_label.as_ptr()),
    );
    let _ = AppendMenuW(
        hmenu,
        MF_STRING | if show_bar { MF_CHECKED } else { MF_UNCHECKED },
        MENU_ID_TOGGLE_BAR as usize,
        PCWSTR(bar_label.as_ptr()),
    );
    let _ = AppendMenuW(
        hmenu,
        MF_STRING,
        MENU_ID_SETTINGS as usize,
        PCWSTR(settings_label.as_ptr()),
    );
    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(
        hmenu,
        MF_STRING,
        MENU_ID_QUIT as usize,
        PCWSTR(quit_label.as_ptr()),
    );

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        hmenu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    )
    .0 as u32;
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(hmenu);

    match cmd {
        MENU_ID_TOGGLE_MODE => emit_action(UiAction::ToggleMode),
        MENU_ID_TOGGLE_BAR => toggle_floating_bar_visible(hwnd),
        MENU_ID_SETTINGS => emit_action(UiAction::OpenSettings),
        MENU_ID_QUIT => emit_action(UiAction::Quit),
        _ => {}
    }
}

unsafe extern "system" fn bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_msg = TRAY_STATE.with(|t| t.borrow().taskbar_created_msg);
    if taskbar_msg != 0 && msg == taskbar_msg {
        let snap = UI_MODEL.with(|cell| {
            cell.borrow()
                .as_ref()
                .and_then(|arc| arc.lock().ok().map(|m| (m.tray_enabled, m.chinese_mode)))
        });
        if let Some((tray_enabled, chinese_mode)) = snap {
            sync_tray_icon(hwnd, tray_enabled, chinese_mode, true);
        }
        return LRESULT(0);
    }

    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_LUTRA_SHUTDOWN => {
            destroy_tray_resources(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_DESTROY => {
            destroy_tray_resources(hwnd);
            LRESULT(0)
        }
        WM_LUTRA_TRAY_ICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            match ev {
                WM_LBUTTONUP => emit_action(UiAction::ToggleMode),
                WM_LBUTTONDBLCLK => toggle_floating_bar_visible(hwnd),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_tray_context_menu(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            show_tray_context_menu(hwnd);
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            if bar_point_in_card(sx - wr.left, sy - wr.top) {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            let hov = hit_test_bar(pt.x - wr.left, pt.y - wr.top);
            let cursor_id = if hov != BarHover::None {
                IDC_HAND
            } else {
                IDC_ARROW
            };
            if let Ok(cur) = LoadCursorW(None, cursor_id) {
                SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_LUTRA_STATUS_REFRESH => {
            refresh_status_bar(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if hit_test_bar(x, y) == BarHover::None && bar_point_in_card(x, y) {
                let mut cursor = POINT::default();
                let _ = GetCursorPos(&mut cursor);
                let mut wr = RECT::default();
                let _ = GetWindowRect(hwnd, &mut wr);
                BAR_DRAG.with(|d| {
                    let mut st = d.borrow_mut();
                    st.dragging = true;
                    st.start_cursor = cursor;
                    st.start_win_pos = POINT {
                        x: wr.left,
                        y: wr.top,
                    };
                });
                let _ = SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let drag = BAR_DRAG.with(|d| {
                let st = d.borrow();
                if st.dragging {
                    Some((st.start_cursor, st.start_win_pos))
                } else {
                    None
                }
            });
            if let Some((start_c, start_w)) = drag {
                let mut cur = POINT::default();
                let _ = GetCursorPos(&mut cur);
                let nx = start_w.x + (cur.x - start_c.x);
                let ny = start_w.y + (cur.y - start_c.y);
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    nx,
                    ny,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
                );
            } else {
                track_mouse_leave(hwnd);
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let next_hov = hit_test_bar(x, y);
                let changed = UI_MODEL.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .and_then(|arc| {
                            arc.lock().ok().map(|mut m| {
                                if m.bar_hover != next_hov {
                                    m.bar_hover = next_hov;
                                    true
                                } else {
                                    false
                                }
                            })
                        })
                        .unwrap_or(false)
                });
                if changed {
                    refresh_status_bar(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let changed = UI_MODEL.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .and_then(|arc| {
                        arc.lock().ok().map(|mut m| {
                            if m.bar_hover != BarHover::None {
                                m.bar_hover = BarHover::None;
                                true
                            } else {
                                false
                            }
                        })
                    })
                    .unwrap_or(false)
            });
            if changed {
                refresh_status_bar(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let was_dragging = BAR_DRAG.with(|d| {
                let mut st = d.borrow_mut();
                let was = st.dragging;
                st.dragging = false;
                was
            });
            if was_dragging {
                let _ = ReleaseCapture();
            } else {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                match hit_test_bar(x, y) {
                    BarHover::ToggleMode => emit_action(UiAction::ToggleMode),
                    BarHover::Minimize => set_floating_bar_visible(hwnd, false),
                    BarHover::Close => emit_action(UiAction::Quit),
                    BarHover::None => {}
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn refresh_status_bar(hwnd: HWND) {
    let snapshot = UI_MODEL.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|arc| {
                arc.lock().ok().map(|m| {
                    (
                        m.tray_enabled,
                        m.show_status_bar,
                        m.chinese_mode,
                        m.bar_hover,
                    )
                })
            })
    });

    let Some((tray_enabled, show, chinese_mode, hover)) = snapshot else {
        return;
    };

    sync_tray_icon(hwnd, tray_enabled, chinese_mode, false);

    if !show {
        let _ = ShowWindow(hwnd, SW_HIDE);
        return;
    }

    let scale = window_dpi_scale(hwnd);
    let card_w = spx(BAR_CARD_W, scale);
    let card_h = spx(BAR_CARD_H, scale);
    let pad_l = spx(SHADOW_PAD_X, scale);
    let pad_t = spx(SHADOW_PAD_TOP, scale);
    let pad_r = spx(SHADOW_PAD_X, scale);
    let pad_b = spx(SHADOW_PAD_BOT, scale);
    let win_w = card_w + pad_l + pad_r;
    let win_h = card_h + pad_t + pad_b;

    let Some(surface) = DibSurface::new(win_w, win_h) else {
        return;
    };
    let Some(mask) = DibSurface::new(win_w, win_h) else {
        return;
    };

    let mut canvas = Canvas::new(win_w, win_h, surface.as_mut_slice());
    let card_rc = RECT {
        left: pad_l,
        top: pad_t,
        right: pad_l + card_w,
        bottom: pad_t + card_h,
    };
    let card_radius = card_h as f32 * 0.5;

    // Full-capsule dark midnight-indigo shell with soft shadow.
    canvas.draw_card_shell(
        card_rc.left as f32,
        card_rc.top as f32,
        card_rc.right as f32,
        card_rc.bottom as f32,
        card_radius,
        scale,
    );

    let mid_y = card_rc.top as f32 + card_h as f32 * 0.5;

    // 1. Plump tada-style otter badge on the left.
    let badge_r = 12.0 * scale;
    let badge_cx = card_rc.left as f32 + 19.0 * scale;
    canvas.draw_tada_otter_badge(badge_cx, mid_y, badge_r);

    // 2. Clean brand wordmark ("小水獭").
    let brand_font = make_ui_font(spx(13.0, scale), FW_SEMIBOLD.0 as i32);
    let mode_font = make_ui_font(spx(12.0, scale), FW_SEMIBOLD.0 as i32);

    let brand_rc = RECT {
        left: card_rc.left + spx(36.0, scale),
        top: card_rc.top,
        right: card_rc.left + spx(BAR_DIVIDER_X - 4.0, scale),
        bottom: card_rc.bottom,
    };
    draw_aa_text(
        &mut canvas,
        &mask,
        "小水獭",
        brand_rc,
        brand_font,
        theme::BRAND_TEXT,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
    );

    // 3. Soft vertical hairline divider.
    canvas.draw_v_divider(
        card_rc.left as f32 + BAR_DIVIDER_X * scale,
        card_rc.top as f32 + 10.0 * scale,
        card_rc.bottom as f32 - 10.0 * scale,
        theme::DIVIDER,
    );

    // 4. Full-capsule `中` / `En` mode pill.
    let toggle_rc = RECT {
        left: card_rc.left + spx(BAR_TOGGLE_LEFT, scale),
        top: card_rc.top + spx(7.0, scale),
        right: card_rc.left + spx(BAR_TOGGLE_RIGHT, scale),
        bottom: card_rc.bottom - spx(7.0, scale),
    };
    draw_mode_pill(
        &mut canvas,
        &mask,
        toggle_rc,
        chinese_mode,
        hover == BarHover::ToggleMode,
        mode_font,
        scale,
    );

    // 5. Collapse-to-taskbar `—` button.
    let min_cx = card_rc.left as f32 + BAR_MINIMIZE_CENTER_X * scale;
    let btn_r = 11.0 * scale;
    let min_rc = RECT {
        left: (min_cx - btn_r).round() as i32,
        top: (mid_y - btn_r).round() as i32,
        right: (min_cx + btn_r).round() as i32,
        bottom: (mid_y + btn_r).round() as i32,
    };
    if hover == BarHover::Minimize {
        canvas.fill_round_rect(
            min_rc.left as f32,
            min_rc.top as f32,
            min_rc.right as f32,
            min_rc.bottom as f32,
            btn_r,
            theme::HOVER_PILL,
        );
        canvas.draw_minimize_icon(min_cx, mid_y, 8.6 * scale, theme::ICON_HOVER);
    } else {
        canvas.draw_minimize_icon(min_cx, mid_y, 8.6 * scale, theme::ICON_NORMAL);
    }

    // 6. Rounded close `×` button with soft coral hover circle.
    let close_cx = card_rc.left as f32 + BAR_CLOSE_CENTER_X * scale;
    let close_r = btn_r;
    let close_rc = RECT {
        left: (close_cx - close_r).round() as i32,
        top: (mid_y - close_r).round() as i32,
        right: (close_cx + close_r).round() as i32,
        bottom: (mid_y + close_r).round() as i32,
    };
    if hover == BarHover::Close {
        canvas.fill_round_rect(
            close_rc.left as f32,
            close_rc.top as f32,
            close_rc.right as f32,
            close_rc.bottom as f32,
            close_r,
            theme::CLOSE_HOVER_BG,
        );
        canvas.draw_close_icon(close_cx, mid_y, 8.2 * scale, theme::CLOSE_HOVER_FG);
    } else {
        canvas.draw_close_icon(close_cx, mid_y, 8.2 * scale, theme::ICON_NORMAL);
    }

    let _ = DeleteObject(brand_font);
    let _ = DeleteObject(mode_font);

    UI_MODEL.with(|cell| {
        if let Some(arc) = cell.borrow().as_ref() {
            if let Ok(mut m) = arc.lock() {
                m.bar_card_rect = card_rc;
                m.bar_card_radius = card_radius;
                m.bar_toggle_rect = toggle_rc;
                m.bar_minimize_rect = min_rc;
                m.bar_close_rect = close_rc;
            }
        }
    });

    present_layered(hwnd, &surface, None, true);
}
