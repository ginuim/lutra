//! Compact, non-activating top-most candidate popup window hosted in `lutra-daemon`.
//!
//! Design & Weasel best practices:
//! - `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST` + `WM_MOUSEACTIVATE => MA_NOACTIVATE`
//!   so clicking the popup NEVER steals focus from the host application.
//! - Exact text-width measurement (`GetTextExtentPoint32W`) so the window tightly wraps
//!   its actual candidates with zero wasted dark margin.
//! - Double-buffered GDI painting (`CreateCompatibleDC` + `BitBlt`) for flicker-free typing.
//! - Native Windows 11 subtle rounded corners & drop shadow via `DwmSetWindowAttribute`
//!   (gracefully ignored on older Windows 10 builds).
//! - Multi-monitor work-area clamping so the popup flips above the caret near the bottom edge.

use std::sync::{Arc, Mutex};
use std::thread;

use lutra_protocol::{CandidateState, CaretRect};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUNDSMALL,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC,
    GetMonitorInfoW, GetTextExtentPoint32W, InvalidateRect, LineTo, MonitorFromPoint, MoveToEx,
    ReleaseDC, RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_LEFT, DT_SINGLELINE, DT_VCENTER,
    FF_DONTCARE, FW_MEDIUM, FW_NORMAL, FW_SEMIBOLD, HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PostMessageW,
    RegisterClassExW, SetWindowPos, ShowWindow, TranslateMessage, CS_DROPSHADOW, CS_HREDRAW,
    CS_VREDRAW, HWND_TOPMOST, MA_NOACTIVATE, MSG, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WM_APP,
    WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_PAINT, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

const WM_LUTRA_REFRESH: u32 = WM_APP + 1;

// Compact visual metrics (in physical pixels; crisp at 100%~150% DPI).
const WIN_HEIGHT: i32 = 52;
const PAD_X: i32 = 10;
const PILL_PAD_X: i32 = 6;
const ITEM_GAP: i32 = 6;
const MIN_WIN_WIDTH: i32 = 108;
const MAX_WIN_WIDTH: i32 = 560;

// Refined dark palette (COLORREF is 0x00BBGGRR).
const COL_BG: COLORREF = COLORREF(0x00221F1E); // #1E1F22 deep slate
const COL_BORDER: COLORREF = COLORREF(0x00453F3A); // #3A3F45 subtle outline
const COL_DIVIDER: COLORREF = COLORREF(0x0036322E); // #2E3236 hairline divider
const COL_PREEDIT: COLORREF = COLORREF(0x00FFBE82); // #82BEFF calm sky-blue
const COL_PILL_BG: COLORREF = COLORREF(0x006A472B); // #2B476A soft highlight capsule
const COL_IDX_ACTIVE: COLORREF = COLORREF(0x00FFD2A3); // #A3D2FF active index
const COL_TEXT_ACTIVE: COLORREF = COLORREF(0x00FFFFFF); // #FFFFFF crisp white
const COL_IDX_NORMAL: COLORREF = COLORREF(0x00948C85); // #858C94 muted index
const COL_TEXT_NORMAL: COLORREF = COLORREF(0x00EBE6E2); // #E2E6EB soft off-white
const COL_PAGER: COLORREF = COLORREF(0x008A827A); // #7A828A subtle page arrows

#[derive(Default)]
struct UiModel {
    state: CandidateState,
    caret: CaretRect,
    visible: bool,
}

#[derive(Clone)]
pub struct CandidateWindowHandle {
    model: Arc<Mutex<UiModel>>,
    hwnd: Arc<Mutex<Option<isize>>>,
}

impl CandidateWindowHandle {
    pub fn spawn() -> Self {
        let model = Arc::new(Mutex::new(UiModel::default()));
        let hwnd_slot = Arc::new(Mutex::new(None));

        let m = Arc::clone(&model);
        let h = Arc::clone(&hwnd_slot);
        thread::spawn(move || {
            run_ui_thread(m, h);
        });

        Self {
            model,
            hwnd: hwnd_slot,
        }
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
        if let Ok(guard) = self.hwnd.lock() {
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
}

thread_local! {
    static UI_MODEL: std::cell::RefCell<Option<Arc<Mutex<UiModel>>>> = const { std::cell::RefCell::new(None) };
}

fn run_ui_thread(model: Arc<Mutex<UiModel>>, hwnd_slot: Arc<Mutex<Option<isize>>>) {
    UI_MODEL.with(|cell| {
        *cell.borrow_mut() = Some(model);
    });

    unsafe {
        let hinstance = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(_) => return,
        };

        let class_name = w!("LutraCandidateWindowClass");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let hwnd = match CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name,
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
            Ok(h) => h,
            Err(_) => return,
        };

        // Request native Windows 11 subtle rounded corners (safely ignored on Win10).
        let corner_pref = DWMWCP_ROUNDSMALL;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner_pref as *const _ as *const _,
            std::mem::size_of_val(&corner_pref) as u32,
        );

        if let Ok(mut slot) = hwnd_slot.lock() {
            *slot = Some(hwnd.0 as isize);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // Suppress background erase to eliminate flicker (we double-buffer in WM_PAINT).
        WM_ERASEBKGND => LRESULT(1),
        WM_LUTRA_REFRESH => {
            refresh_window(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            paint_window(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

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

unsafe fn measure_text_width(hdc: windows::Win32::Graphics::Gdi::HDC, text: &str) -> i32 {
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

unsafe fn compute_tight_width(hwnd: HWND, state: &CandidateState) -> i32 {
    let hdc = GetDC(hwnd);
    if hdc.is_invalid() {
        return 220;
    }

    let font_pre = make_ui_font(12, FW_MEDIUM.0 as i32);
    let font_cand = make_ui_font(14, FW_NORMAL.0 as i32);
    let font_cand_bold = make_ui_font(14, FW_SEMIBOLD.0 as i32);

    let old = SelectObject(hdc, font_pre);
    let mut preedit_row_w = measure_text_width(hdc, &state.preedit);
    if state.page > 0 || state.has_next_page {
        preedit_row_w += 28; // space for subtle pager indicators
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

unsafe fn refresh_window(hwnd: HWND) {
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

    // Clamp to active monitor work area (flip above caret if overflowing bottom).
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

unsafe fn paint_window(hwnd: HWND) {
    let state = UI_MODEL.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|arc| arc.lock().ok().map(|m| m.state.clone()))
    });

    let mut ps = PAINTSTRUCT::default();
    let screen_hdc = BeginPaint(hwnd, &mut ps);
    let rc = ps.rcPaint;
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);

    // Double-buffered offscreen DC to prevent any flicker while typing fast.
    let mem_dc = CreateCompatibleDC(screen_hdc);
    let mem_bmp = CreateCompatibleBitmap(screen_hdc, w, h);
    let old_bmp = SelectObject(mem_dc, mem_bmp);

    let full_rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };

    // 1. Background surface + subtle 1px border.
    let bg_brush = CreateSolidBrush(COL_BG);
    let _ = FillRect(mem_dc, &full_rc, bg_brush);

    let border_pen = CreatePen(PS_SOLID, 1, COL_BORDER);
    let old_pen = SelectObject(mem_dc, border_pen);
    let old_brush = SelectObject(mem_dc, bg_brush);
    let _ = RoundRect(mem_dc, 0, 0, w, h, 0, 0);

    // 2. Subtle hairline divider between preedit row and candidates row.
    let div_pen = CreatePen(PS_SOLID, 1, COL_DIVIDER);
    SelectObject(mem_dc, div_pen);
    let _ = MoveToEx(mem_dc, PAD_X - 2, 22, None);
    let _ = LineTo(mem_dc, w - (PAD_X - 2), 22);

    let _ = SetBkMode(mem_dc, TRANSPARENT);

    if let Some(st) = state {
        let font_pre = make_ui_font(12, FW_MEDIUM.0 as i32);
        let font_cand = make_ui_font(14, FW_NORMAL.0 as i32);
        let font_cand_bold = make_ui_font(14, FW_SEMIBOLD.0 as i32);

        // 3. Top row: compact preedit string + optional subtle page arrows.
        let old_font = SelectObject(mem_dc, font_pre);
        SetTextColor(mem_dc, COL_PREEDIT);
        let mut pre_rc = RECT {
            left: PAD_X,
            top: 3,
            right: w - PAD_X,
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
                (true, true) => "‹ ›",
                (true, false) => "‹  ",
                (false, true) => "  ›",
                (false, false) => "",
            };
            SetTextColor(mem_dc, COL_PAGER);
            let pw = measure_text_width(mem_dc, pager);
            let mut pager_rc = RECT {
                left: (w - PAD_X - pw).max(PAD_X),
                top: 3,
                right: w - PAD_X,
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

        // 4. Bottom row: compact candidates with rounded highlight pill for active item.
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
                let _ = RoundRect(
                    mem_dc,
                    cursor_x,
                    26,
                    cursor_x + item_w,
                    47,
                    6,
                    6,
                );
            }

            // Index number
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

            // Candidate text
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

    // Cleanup GDI objects cleanly.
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
