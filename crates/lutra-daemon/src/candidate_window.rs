//! Non-activating top-most candidate popup window hosted in `lutra-daemon`.
//!
//! Incorporates key Weasel lessons:
//! - `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST` + `WM_MOUSEACTIVATE => MA_NOACTIVATE`
//!   so clicking the popup NEVER steals focus from the host application.
//! - Multi-monitor work-area clamping so the popup flips above the caret near the
//!   bottom edge and stays inside the active monitor.

use std::sync::{Arc, Mutex};
use std::thread;

use lutra_protocol::{CandidateState, CaretRect};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, SelectObject, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_LEFT,
    DT_SINGLELINE, DT_VCENTER, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PostMessageW,
    RegisterClassExW, SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    HWND_TOPMOST, MA_NOACTIVATE, MSG, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WM_APP,
    WM_MOUSEACTIVATE, WM_PAINT, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

const WM_LUTRA_REFRESH: u32 = WM_APP + 1;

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
                    let _ = PostMessageW(HWND(raw as *mut _), WM_LUTRA_REFRESH, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

// Thread-local pointer to the UI model accessed inside WndProc on the UI thread.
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
            style: CS_HREDRAW | CS_VREDRAW,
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
            320,
            72,
            None,
            None,
            hinstance,
            None,
        ) {
            Ok(h) => h,
            Err(_) => return,
        };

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

    // Dynamic horizontal popup width based on candidate count and text length.
    let chars_est: usize = state
        .candidates
        .iter()
        .map(|c| c.text.chars().count() + 4)
        .sum();
    let width = ((chars_est as i32) * 18 + 36).clamp(220, 680);
    let height = 74;

    let anchor_x = if caret.is_valid() { caret.left } else { 200 };
    let anchor_y = if caret.is_valid() { caret.bottom + 6 } else { 200 };

    // Clamp to active monitor work area (flip above caret if overflowing bottom).
    let monitor = MonitorFromPoint(POINT { x: anchor_x, y: anchor_y }, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut x, mut y) = (anchor_x, anchor_y);
    if GetMonitorInfoW(monitor, &mut mi).as_bool() {
        let wa = mi.rcWork;
        if x + width > wa.right {
            x = (wa.right - width - 8).max(wa.left);
        }
        if y + height > wa.bottom {
            y = (caret.top - height - 6).max(wa.top);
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
    let _ = InvalidateRect(hwnd, None, true);
}

unsafe fn paint_window(hwnd: HWND) {
    let state = UI_MODEL.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|arc| arc.lock().ok().map(|m| m.state.clone()))
    });

    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);

    let bg_brush = CreateSolidBrush(COLORREF(0x0024201E)); // Clean dark slate surface
    let _ = FillRect(hdc, &ps.rcPaint, bg_brush);
    let _ = DeleteObject(bg_brush);

    let _ = SetBkMode(hdc, TRANSPARENT);

    if let Some(st) = state {
        let font_preedit = CreateFontW(
            -15,
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Microsoft YaHei UI"),
        );

        let old_font = SelectObject(hdc, font_preedit);
        SetTextColor(hdc, COLORREF(0x00A8D8FF)); // Warm accent for preedit
        let mut preedit_rect = RECT {
            left: 12,
            top: 6,
            right: ps.rcPaint.right - 12,
            bottom: 30,
        };
        let mut preedit_w: Vec<u16> = st.preedit.encode_utf16().collect();
        DrawTextW(
            hdc,
            &mut preedit_w,
            &mut preedit_rect,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER,
        );

        let font_cand = CreateFontW(
            -17,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Microsoft YaHei UI"),
        );
        SelectObject(hdc, font_cand);

        let mut line = String::new();
        for (i, c) in st.candidates.iter().enumerate() {
            if i > 0 {
                line.push_str("   ");
            }
            if i == st.highlighted_index {
                line.push_str(&format!("[{}.{}]", i + 1, c.text));
            } else {
                line.push_str(&format!("{}.{}", i + 1, c.text));
            }
        }
        SetTextColor(hdc, COLORREF(0x00F5F5F5));
        let mut cand_rect = RECT {
            left: 12,
            top: 34,
            right: ps.rcPaint.right - 12,
            bottom: 66,
        };
        let mut cand_w: Vec<u16> = line.encode_utf16().collect();
        DrawTextW(
            hdc,
            &mut cand_w,
            &mut cand_rect,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER,
        );

        SelectObject(hdc, old_font);
        let _ = DeleteObject(font_preedit);
        let _ = DeleteObject(font_cand);
    }

    let _ = EndPaint(hwnd, &ps);
}
