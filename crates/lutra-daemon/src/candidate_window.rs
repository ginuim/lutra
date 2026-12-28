//! Compact, non-activating UI windows hosted in `lutra-daemon`:
//! 1. Candidate popup window (tightly hugs candidates, mini otter brand badge,
//!    clickable `中`/`En` pill, double-buffered, Win11 subtle rounded corners).
//! 2. Floating compact status bar (`--portable` mode): draggable brand pill with
//!    an otter head emblem, clickable `中`/`En` mode toggle (avoids Shift conflicts
//!    with WeChat IME / Windows), and a clean `×` exit button.
//!
//! All windows use `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST` and
//! handle `WM_MOUSEACTIVATE => MA_NOACTIVATE` so clicking them NEVER steals focus.

use std::sync::{Arc, Mutex};
use std::thread;

use lutra_protocol::{CandidateState, CaretRect};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DWMWCP_ROUNDSMALL,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect, GetDC,
    GetMonitorInfoW, GetTextExtentPoint32W, InvalidateRect, LineTo, MonitorFromPoint, MoveToEx,
    ReleaseDC, RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_LEFT, DT_SINGLELINE,
    DT_VCENTER, FF_DONTCARE, FW_MEDIUM, FW_NORMAL, FW_SEMIBOLD, HDC, HFONT, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetWindowRect, LoadCursorW,
    PostMessageW, RegisterClassExW, SetCursor, SetWindowPos, ShowWindow, SystemParametersInfoW,
    TranslateMessage, CS_DROPSHADOW, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, IDC_ARROW, IDC_HAND,
    MA_NOACTIVATE, MSG, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_HIDE, WM_APP, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEACTIVATE,
    WM_PAINT, WM_SETCURSOR, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

const WM_LUTRA_REFRESH: u32 = WM_APP + 1;
const WM_LUTRA_STATUS_REFRESH: u32 = WM_APP + 2;

// Candidate popup metrics (compact & crisp).
const WIN_HEIGHT: i32 = 52;
const PAD_X: i32 = 10;
const PILL_PAD_X: i32 = 6;
const ITEM_GAP: i32 = 6;
const MIN_WIN_WIDTH: i32 = 136;
const MAX_WIN_WIDTH: i32 = 580;

// Floating status bar metrics.
const BAR_WIDTH: i32 = 148;
const BAR_HEIGHT: i32 = 30;
const BAR_TOGGLE_LEFT: i32 = 78;
const BAR_TOGGLE_RIGHT: i32 = 118;
const BAR_CLOSE_LEFT: i32 = 122;

// Refined dark palette + warm otter brand accent (COLORREF is 0x00BBGGRR).
const COL_BG: COLORREF = COLORREF(0x00221F1E); // #1E1F22 deep slate
const COL_BORDER: COLORREF = COLORREF(0x00463F3B); // #3B3F46 subtle outline
const COL_DIVIDER: COLORREF = COLORREF(0x0036322E); // #2E3236 hairline divider
const COL_PREEDIT: COLORREF = COLORREF(0x00FFBE82); // #82BEFF calm sky-blue
const COL_PILL_BG: COLORREF = COLORREF(0x006A472B); // #2B476A active candidate capsule
const COL_IDX_ACTIVE: COLORREF = COLORREF(0x00FFD2A3); // #A3D2FF active index
const COL_TEXT_ACTIVE: COLORREF = COLORREF(0x00FFFFFF); // #FFFFFF crisp white
const COL_IDX_NORMAL: COLORREF = COLORREF(0x00948C85); // #858C94 muted index
const COL_TEXT_NORMAL: COLORREF = COLORREF(0x00EBE6E2); // #E2E6EB soft off-white
const COL_PAGER: COLORREF = COLORREF(0x008A827A); // #7A828A subtle page arrows

// Lutra (otter) brand colors.
const COL_OTTER_FUR: COLORREF = COLORREF(0x004A7DB5); // #B57D4A warm otter brown
const COL_OTTER_EAR: COLORREF = COLORREF(0x00355F8F); // #8F5F35 darker ear brown
const COL_OTTER_MUZZLE: COLORREF = COLORREF(0x00B8D7F2); // #F2D7B8 soft cream muzzle
const COL_OTTER_NOSE: COLORREF = COLORREF(0x002A2422); // #22242A dark nose/eyes
const COL_BRAND_TEXT: COLORREF = COLORREF(0x00A8C7E8); // #E8C7A8 warm sand wordmark
const COL_MODE_CN_BG: COLORREF = COLORREF(0x003A6BA8); // #A86B3A warm amber pill for 中
const COL_MODE_EN_BG: COLORREF = COLORREF(0x003A3532); // #32353A calm slate pill for En
const COL_MODE_CN_TXT: COLORREF = COLORREF(0x00FFFFFF);
const COL_MODE_EN_TXT: COLORREF = COLORREF(0x00C8C0BA);
const COL_CLOSE_TXT: COLORREF = COLORREF(0x008C8580);

pub type ActionCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct UiModel {
    state: CandidateState,
    caret: CaretRect,
    visible: bool,
    chinese_mode: bool,
    show_status_bar: bool,
    on_toggle_mode: Option<ActionCallback>,
    on_quit: Option<ActionCallback>,
    /// Cached toggle pill rect inside candidate popup (for click hit-testing).
    popup_toggle_rect: RECT,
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

    /// Enable the floating draggable status bar (used in `--portable` mode).
    pub fn enable_status_bar(&self, on_toggle_mode: ActionCallback, on_quit: ActionCallback) {
        if let Ok(mut m) = self.model.lock() {
            m.show_status_bar = true;
            m.on_toggle_mode = Some(on_toggle_mode);
            m.on_quit = Some(on_quit);
        }
        self.notify_status_refresh();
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

thread_local! {
    static UI_MODEL: std::cell::RefCell<Option<Arc<Mutex<UiModel>>>> = const { std::cell::RefCell::new(None) };
    static BAR_DRAG: std::cell::RefCell<DragState> = const { std::cell::RefCell::new(DragState {
        dragging: false,
        start_cursor: POINT { x: 0, y: 0 },
        start_win_pos: POINT { x: 0, y: 0 },
    }) };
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
        let hinstance = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(_) => return,
        };

        let arrow_cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();

        // 1. Register & create candidate popup window.
        let popup_class = w!("LutraCandidateWindowClass");
        let wc_popup = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(popup_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: arrow_cursor,
            lpszClassName: popup_class,
            ..Default::default()
        };
        RegisterClassExW(&wc_popup);

        if let Ok(hwnd) = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            popup_class,
            w!("Lutra Candidates"),
            WS_POPUP,
            0,
            0,
            200,
            WIN_HEIGHT,
            None,
            None,
            hinstance,
            None,
        ) {
            let corner_pref = DWMWCP_ROUNDSMALL;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner_pref as *const _ as *const _,
                std::mem::size_of_val(&corner_pref) as u32,
            );
            if let Ok(mut slot) = popup_slot.lock() {
                *slot = Some(hwnd.0 as isize);
            }
        }

        // 2. Register & create floating status bar window (bottom-right above taskbar).
        let bar_class = w!("LutraStatusBarClass");
        let wc_bar = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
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
        let init_x = (wa.right - BAR_WIDTH - 24).max(wa.left + 12);
        let init_y = (wa.bottom - BAR_HEIGHT - 16).max(wa.top + 12);

        if let Ok(bar_hwnd) = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            bar_class,
            w!("Lutra Bar"),
            WS_POPUP,
            init_x,
            init_y,
            BAR_WIDTH,
            BAR_HEIGHT,
            None,
            None,
            hinstance,
            None,
        ) {
            let corner_pref = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                bar_hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner_pref as *const _ as *const _,
                std::mem::size_of_val(&corner_pref) as u32,
            );
            if let Ok(mut slot) = bar_slot.lock() {
                *slot = Some(bar_hwnd.0 as isize);
            }
            // If enable_status_bar() raced before hwnd creation, refresh immediately.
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
// Shared drawing helpers
// ---------------------------------------------------------------------------

unsafe fn make_ui_font(px_height: i32, weight: i32) -> HFONT {
    CreateFontW(
        -px_height,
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
        CLEARTYPE_QUALITY.0 as u32,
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

/// Draw a minimalist geometric otter face emblem ("小水獭") using pure Win32 GDI.
unsafe fn draw_otter_icon(hdc: HDC, x: i32, y: i32, size: i32) {
    let ear_brush = CreateSolidBrush(COL_OTTER_EAR);
    let ear_pen = CreatePen(PS_SOLID, 1, COL_OTTER_EAR);
    let fur_brush = CreateSolidBrush(COL_OTTER_FUR);
    let fur_pen = CreatePen(PS_SOLID, 1, COL_OTTER_FUR);
    let muz_brush = CreateSolidBrush(COL_OTTER_MUZZLE);
    let muz_pen = CreatePen(PS_SOLID, 1, COL_OTTER_MUZZLE);
    let nose_brush = CreateSolidBrush(COL_OTTER_NOSE);
    let nose_pen = CreatePen(PS_SOLID, 1, COL_OTTER_NOSE);

    let old_b = SelectObject(hdc, ear_brush);
    let old_p = SelectObject(hdc, ear_pen);

    // Two small rounded ears.
    let ear_r = (size / 5).max(2);
    let _ = Ellipse(hdc, x, y, x + ear_r * 2, y + ear_r * 2);
    let _ = Ellipse(
        hdc,
        x + size - ear_r * 2,
        y,
        x + size,
        y + ear_r * 2,
    );

    // Round otter head.
    SelectObject(hdc, fur_brush);
    SelectObject(hdc, fur_pen);
    let _ = Ellipse(hdc, x, y + 1, x + size, y + size);

    // Soft cream muzzle oval.
    SelectObject(hdc, muz_brush);
    SelectObject(hdc, muz_pen);
    let mx1 = x + size / 5;
    let mx2 = x + size - size / 5;
    let my1 = y + (size * 45) / 100;
    let my2 = y + size - 1;
    let _ = Ellipse(hdc, mx1, my1, mx2, my2);

    // Tiny eyes and nose.
    SelectObject(hdc, nose_brush);
    SelectObject(hdc, nose_pen);
    let dot = if size >= 14 { 2 } else { 1 };
    let eye_y = y + (size * 36) / 100;
    let _ = Ellipse(
        hdc,
        x + (size * 28) / 100,
        eye_y,
        x + (size * 28) / 100 + dot,
        eye_y + dot,
    );
    let _ = Ellipse(
        hdc,
        x + (size * 68) / 100 - dot / 2,
        eye_y,
        x + (size * 68) / 100 + dot - dot / 2,
        eye_y + dot,
    );
    let cx = x + size / 2;
    let ny = y + (size * 58) / 100;
    let _ = Ellipse(hdc, cx - 1, ny, cx + 2, ny + 2);

    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    let _ = DeleteObject(ear_brush);
    let _ = DeleteObject(ear_pen);
    let _ = DeleteObject(fur_brush);
    let _ = DeleteObject(fur_pen);
    let _ = DeleteObject(muz_brush);
    let _ = DeleteObject(muz_pen);
    let _ = DeleteObject(nose_brush);
    let _ = DeleteObject(nose_pen);
}

unsafe fn draw_mode_pill(hdc: HDC, rect: RECT, chinese_mode: bool, font_height: i32) {
    let bg_col = if chinese_mode {
        COL_MODE_CN_BG
    } else {
        COL_MODE_EN_BG
    };
    let txt_col = if chinese_mode {
        COL_MODE_CN_TXT
    } else {
        COL_MODE_EN_TXT
    };

    let pill_brush = CreateSolidBrush(bg_col);
    let pill_pen = CreatePen(PS_SOLID, 1, bg_col);
    let old_b = SelectObject(hdc, pill_brush);
    let old_p = SelectObject(hdc, pill_pen);
    let _ = RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, 6, 6);

    let font = make_ui_font(font_height, FW_SEMIBOLD.0 as i32);
    let old_f = SelectObject(hdc, font);
    SetTextColor(hdc, txt_col);
    let mut rc = rect;
    let label = if chinese_mode { "中" } else { "En" };
    let mut w_txt: Vec<u16> = label.encode_utf16().collect();
    DrawTextW(hdc, &mut w_txt, &mut rc, DT_CENTER | DT_SINGLELINE | DT_VCENTER);

    SelectObject(hdc, old_f);
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    let _ = DeleteObject(font);
    let _ = DeleteObject(pill_brush);
    let _ = DeleteObject(pill_pen);
}

fn trigger_toggle_mode() {
    let cb = UI_MODEL.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|arc| arc.lock().ok().and_then(|m| m.on_toggle_mode.clone()))
    });
    if let Some(f) = cb {
        f();
    }
}

fn trigger_quit() {
    let cb = UI_MODEL.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|arc| arc.lock().ok().and_then(|m| m.on_quit.clone()))
    });
    if let Some(f) = cb {
        f();
    }
}

// ---------------------------------------------------------------------------
// Candidate popup WndProc
// ---------------------------------------------------------------------------

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            let lx = pt.x - wr.left;
            let ly = pt.y - wr.top;
            let over_toggle = UI_MODEL.with(|cell| {
                cell.borrow().as_ref().and_then(|arc| {
                    arc.lock().ok().map(|m| {
                        let r = m.popup_toggle_rect;
                        lx >= r.left && lx <= r.right && ly >= r.top && ly <= r.bottom
                    })
                })
            });
            let cursor_id = if over_toggle == Some(true) {
                IDC_HAND
            } else {
                IDC_ARROW
            };
            if let Ok(cur) = LoadCursorW(None, cursor_id) {
                SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let hit = UI_MODEL.with(|cell| {
                cell.borrow().as_ref().and_then(|arc| {
                    arc.lock().ok().map(|m| {
                        let r = m.popup_toggle_rect;
                        x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
                    })
                })
            });
            if hit == Some(true) {
                trigger_toggle_mode();
            }
            LRESULT(0)
        }
        WM_LUTRA_REFRESH => {
            refresh_popup(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            paint_popup(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn compute_tight_width(hwnd: HWND, state: &CandidateState) -> i32 {
    let hdc = GetDC(hwnd);
    if hdc.is_invalid() {
        return 220;
    }

    let font_pre = make_ui_font(12, FW_MEDIUM.0 as i32);
    let font_cand = make_ui_font(14, FW_NORMAL.0 as i32);
    let font_cand_bold = make_ui_font(14, FW_SEMIBOLD.0 as i32);

    let old = SelectObject(hdc, font_pre);
    // Space for otter mini-icon (14px) + gap (5px) + preedit + pager + mode pill (26px).
    let mut preedit_row_w = 14 + 5 + measure_text_width(hdc, &state.preedit) + 12 + 28;
    if state.page > 0 || state.has_next_page {
        preedit_row_w += 22;
    }

    let mut cand_row_w = 0i32;
    for (i, c) in state.candidates.iter().enumerate() {
        if i > 0 {
            cand_row_w += ITEM_GAP;
        }
        let is_active = i == state.highlighted_index;
        SelectObject(hdc, if is_active { font_cand_bold } else { font_cand });
        let idx_str = format!("{}.", i + 1);
        let idx_w = measure_text_width(hdc, &idx_str);
        let txt_w = measure_text_width(hdc, &c.text);
        cand_row_w += PILL_PAD_X + idx_w + 2 + txt_w + PILL_PAD_X;
    }

    SelectObject(hdc, old);
    let _ = DeleteObject(font_pre);
    let _ = DeleteObject(font_cand);
    let _ = DeleteObject(font_cand_bold);
    let _ = ReleaseDC(hwnd, hdc);

    let content_w = preedit_row_w.max(cand_row_w);
    (content_w + PAD_X * 2).clamp(MIN_WIN_WIDTH, MAX_WIN_WIDTH)
}

unsafe fn refresh_popup(hwnd: HWND) {
    let snapshot = UI_MODEL.with(|cell| {
        cell.borrow().as_ref().and_then(|arc| {
            arc.lock()
                .ok()
                .map(|m| (m.visible, m.caret, m.state.clone()))
        })
    });

    let Some((visible, caret, state)) = snapshot else {
        return;
    };

    if !visible {
        let _ = ShowWindow(hwnd, SW_HIDE);
        return;
    }

    let width = compute_tight_width(hwnd, &state);
    let height = WIN_HEIGHT;

    let anchor_x = if caret.is_valid() { caret.left } else { 200 };
    let anchor_y = if caret.is_valid() { caret.bottom + 4 } else { 200 };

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
    let (mut x, mut y) = (anchor_x, anchor_y);
    if GetMonitorInfoW(monitor, &mut mi).as_bool() {
        let wa = mi.rcWork;
        if x + width > wa.right {
            x = (wa.right - width - 6).max(wa.left);
        }
        if y + height > wa.bottom {
            y = (caret.top - height - 4).max(wa.top);
        }
    }

    let _ = SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        x,
        y,
        width,
        height,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    let _ = InvalidateRect(hwnd, None, false);
}

unsafe fn paint_popup(hwnd: HWND) {
    let snapshot = UI_MODEL.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|arc| arc.lock().ok().map(|m| (m.state.clone(), m.chinese_mode)))
    });

    let mut ps = PAINTSTRUCT::default();
    let screen_hdc = BeginPaint(hwnd, &mut ps);
    let rc = ps.rcPaint;
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);

    let mem_dc = CreateCompatibleDC(screen_hdc);
    let mem_bmp = CreateCompatibleBitmap(screen_hdc, w, h);
    let old_bmp = SelectObject(mem_dc, mem_bmp);

    let full_rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };

    let bg_brush = CreateSolidBrush(COL_BG);
    let _ = FillRect(mem_dc, &full_rc, bg_brush);

    let border_pen = CreatePen(PS_SOLID, 1, COL_BORDER);
    let old_pen = SelectObject(mem_dc, border_pen);
    let old_brush = SelectObject(mem_dc, bg_brush);
    let _ = RoundRect(mem_dc, 0, 0, w, h, 0, 0);

    let div_pen = CreatePen(PS_SOLID, 1, COL_DIVIDER);
    SelectObject(mem_dc, div_pen);
    let _ = MoveToEx(mem_dc, PAD_X - 2, 22, None);
    let _ = LineTo(mem_dc, w - (PAD_X - 2), 22);

    let _ = SetBkMode(mem_dc, TRANSPARENT);

    if let Some((st, chinese_mode)) = snapshot {
        let font_pre = make_ui_font(12, FW_MEDIUM.0 as i32);
        let font_cand = make_ui_font(14, FW_NORMAL.0 as i32);
        let font_cand_bold = make_ui_font(14, FW_SEMIBOLD.0 as i32);

        // Mini otter brand emblem on the left of the preedit row.
        draw_otter_icon(mem_dc, PAD_X, 5, 13);

        // Clickable 中/En mode pill on the right of the preedit row.
        let toggle_rc = RECT {
            left: (w - PAD_X - 24).max(PAD_X),
            top: 3,
            right: (w - PAD_X).max(PAD_X + 24),
            bottom: 19,
        };
        UI_MODEL.with(|cell| {
            if let Some(arc) = cell.borrow().as_ref() {
                if let Ok(mut m) = arc.lock() {
                    m.popup_toggle_rect = toggle_rc;
                }
            }
        });
        draw_mode_pill(mem_dc, toggle_rc, chinese_mode, 11);

        // Preedit string.
        let old_font = SelectObject(mem_dc, font_pre);
        SetTextColor(mem_dc, COL_PREEDIT);
        let mut pre_rc = RECT {
            left: PAD_X + 18,
            top: 3,
            right: (toggle_rc.left - 6).max(PAD_X + 20),
            bottom: 20,
        };
        let mut pre_w: Vec<u16> = st.preedit.encode_utf16().collect();
        DrawTextW(
            mem_dc,
            &mut pre_w,
            &mut pre_rc,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER,
        );

        if st.page > 0 || st.has_next_page {
            let pager = match (st.page > 0, st.has_next_page) {
                (true, true) => "‹›",
                (true, false) => "‹",
                (false, true) => "›",
                (false, false) => "",
            };
            SetTextColor(mem_dc, COL_PAGER);
            let pw = measure_text_width(mem_dc, pager);
            let mut pager_rc = RECT {
                left: (toggle_rc.left - 6 - pw).max(PAD_X + 20),
                top: 3,
                right: toggle_rc.left - 4,
                bottom: 20,
            };
            let mut pager_w: Vec<u16> = pager.encode_utf16().collect();
            DrawTextW(
                mem_dc,
                &mut pager_w,
                &mut pager_rc,
                DT_LEFT | DT_SINGLELINE | DT_VCENTER,
            );
        }

        // Bottom row: candidates with active highlight pill.
        let pill_brush = CreateSolidBrush(COL_PILL_BG);
        let pill_pen = CreatePen(PS_SOLID, 1, COL_PILL_BG);

        let mut cursor_x = PAD_X;
        for (i, c) in st.candidates.iter().enumerate() {
            let is_active = i == st.highlighted_index;
            SelectObject(mem_dc, if is_active { font_cand_bold } else { font_cand });

            let idx_str = format!("{}.", i + 1);
            let idx_w = measure_text_width(mem_dc, &idx_str);
            let txt_w = measure_text_width(mem_dc, &c.text);
            let item_w = PILL_PAD_X + idx_w + 2 + txt_w + PILL_PAD_X;

            if is_active {
                SelectObject(mem_dc, pill_brush);
                SelectObject(mem_dc, pill_pen);
                let _ = RoundRect(mem_dc, cursor_x, 26, cursor_x + item_w, 47, 6, 6);
            }

            SetTextColor(
                mem_dc,
                if is_active {
                    COL_IDX_ACTIVE
                } else {
                    COL_IDX_NORMAL
                },
            );
            let mut idx_rc = RECT {
                left: cursor_x + PILL_PAD_X,
                top: 26,
                right: cursor_x + PILL_PAD_X + idx_w + 2,
                bottom: 47,
            };
            let mut idx_u16: Vec<u16> = idx_str.encode_utf16().collect();
            DrawTextW(
                mem_dc,
                &mut idx_u16,
                &mut idx_rc,
                DT_LEFT | DT_SINGLELINE | DT_VCENTER,
            );

            SetTextColor(
                mem_dc,
                if is_active {
                    COL_TEXT_ACTIVE
                } else {
                    COL_TEXT_NORMAL
                },
            );
            let mut txt_rc = RECT {
                left: cursor_x + PILL_PAD_X + idx_w + 2,
                top: 26,
                right: cursor_x + item_w - PILL_PAD_X + 2,
                bottom: 47,
            };
            let mut txt_u16: Vec<u16> = c.text.encode_utf16().collect();
            DrawTextW(
                mem_dc,
                &mut txt_u16,
                &mut txt_rc,
                DT_LEFT | DT_SINGLELINE | DT_VCENTER,
            );

            cursor_x += item_w + ITEM_GAP;
        }

        SelectObject(mem_dc, old_font);
        let _ = DeleteObject(pill_brush);
        let _ = DeleteObject(pill_pen);
        let _ = DeleteObject(font_pre);
        let _ = DeleteObject(font_cand);
        let _ = DeleteObject(font_cand_bold);
    }

    let _ = BitBlt(screen_hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);

    SelectObject(mem_dc, old_pen);
    SelectObject(mem_dc, old_brush);
    SelectObject(mem_dc, old_bmp);
    let _ = DeleteObject(div_pen);
    let _ = DeleteObject(border_pen);
    let _ = DeleteObject(bg_brush);
    let _ = DeleteObject(mem_bmp);
    let _ = DeleteDC(mem_dc);

    let _ = EndPaint(hwnd, &ps);
}

// ---------------------------------------------------------------------------
// Floating draggable status bar WndProc (brand + 中/En toggle + exit ×)
// ---------------------------------------------------------------------------

unsafe extern "system" fn bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            let lx = pt.x - wr.left;
            let cursor_id = if (BAR_TOGGLE_LEFT..=BAR_TOGGLE_RIGHT).contains(&lx)
                || lx >= BAR_CLOSE_LEFT
            {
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
            let show = UI_MODEL.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .and_then(|arc| arc.lock().ok().map(|m| m.show_status_bar))
                    .unwrap_or(false)
            });
            if show {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE | SWP_SHOWWINDOW | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE,
                );
                let _ = InvalidateRect(hwnd, None, false);
            } else {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            // Start drag only when grabbing the left brand area.
            if x < BAR_TOGGLE_LEFT {
                let mut cursor = POINT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor);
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
                let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cur);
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
                if (BAR_TOGGLE_LEFT..=BAR_TOGGLE_RIGHT).contains(&x) {
                    trigger_toggle_mode();
                } else if x >= BAR_CLOSE_LEFT {
                    trigger_quit();
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            paint_status_bar(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn paint_status_bar(hwnd: HWND) {
    let chinese_mode = UI_MODEL.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|arc| arc.lock().ok().map(|m| m.chinese_mode))
            .unwrap_or(true)
    });

    let mut ps = PAINTSTRUCT::default();
    let screen_hdc = BeginPaint(hwnd, &mut ps);
    let w = BAR_WIDTH;
    let h = BAR_HEIGHT;

    let mem_dc = CreateCompatibleDC(screen_hdc);
    let mem_bmp = CreateCompatibleBitmap(screen_hdc, w, h);
    let old_bmp = SelectObject(mem_dc, mem_bmp);

    let full_rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    let bg_brush = CreateSolidBrush(COL_BG);
    let _ = FillRect(mem_dc, &full_rc, bg_brush);

    let border_pen = CreatePen(PS_SOLID, 1, COL_BORDER);
    let old_pen = SelectObject(mem_dc, border_pen);
    let old_brush = SelectObject(mem_dc, bg_brush);
    let _ = RoundRect(mem_dc, 0, 0, w, h, 8, 8);

    let _ = SetBkMode(mem_dc, TRANSPARENT);

    // 1. Otter brand emblem + "小水獭" wordmark (drag handle).
    draw_otter_icon(mem_dc, 9, 6, 17);

    let brand_font = make_ui_font(12, FW_SEMIBOLD.0 as i32);
    let old_font = SelectObject(mem_dc, brand_font);
    SetTextColor(mem_dc, COL_BRAND_TEXT);
    let mut brand_rc = RECT {
        left: 30,
        top: 0,
        right: BAR_TOGGLE_LEFT - 4,
        bottom: h,
    };
    let mut brand_w: Vec<u16> = "小水獭".encode_utf16().collect();
    DrawTextW(
        mem_dc,
        &mut brand_w,
        &mut brand_rc,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
    );

    // Subtle divider before mode pill.
    let div_pen = CreatePen(PS_SOLID, 1, COL_DIVIDER);
    SelectObject(mem_dc, div_pen);
    let _ = MoveToEx(mem_dc, BAR_TOGGLE_LEFT - 5, 7, None);
    let _ = LineTo(mem_dc, BAR_TOGGLE_LEFT - 5, h - 7);

    // 2. Clickable 中 / En mode toggle pill.
    let toggle_rc = RECT {
        left: BAR_TOGGLE_LEFT,
        top: 5,
        right: BAR_TOGGLE_RIGHT,
        bottom: h - 5,
    };
    draw_mode_pill(mem_dc, toggle_rc, chinese_mode, 12);

    // 3. Subtle close button (×).
    let close_font = make_ui_font(13, FW_NORMAL.0 as i32);
    SelectObject(mem_dc, close_font);
    SetTextColor(mem_dc, COL_CLOSE_TXT);
    let mut close_rc = RECT {
        left: BAR_CLOSE_LEFT,
        top: 0,
        right: w - 6,
        bottom: h,
    };
    let mut close_w: Vec<u16> = "×".encode_utf16().collect();
    DrawTextW(
        mem_dc,
        &mut close_w,
        &mut close_rc,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
    );

    let _ = BitBlt(screen_hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);

    SelectObject(mem_dc, old_font);
    SelectObject(mem_dc, old_pen);
    SelectObject(mem_dc, old_brush);
    SelectObject(mem_dc, old_bmp);
    let _ = DeleteObject(close_font);
    let _ = DeleteObject(brand_font);
    let _ = DeleteObject(div_pen);
    let _ = DeleteObject(border_pen);
    let _ = DeleteObject(bg_brush);
    let _ = DeleteObject(mem_bmp);
    let _ = DeleteDC(mem_dc);

    let _ = EndPaint(hwnd, &ps);
}
