//! Native Windows Settings window for Lutra IME (小水獭输入法).
//!
//! Styled to match Lutra's warm dark-charcoal + tangerine-orange visual language
//! (consistent with the candidate bar and macOS Settings), with zero extra crate
//! dependencies. Runs on its own dedicated Win32 message-loop thread so file
//! pickers and dictionary compilation never block the keyboard hook or popup.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use lutra_core::{export_dict_templates, DictPackSource, LutraConfig, ToggleHotkey};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, FillRect, InvalidateRect, RoundRect, SelectObject,
    SetBkColor, SetBkMode, SetTextColor, StretchDIBits, ANTIALIASED_QUALITY, BACKGROUND_MODE,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER,
    FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC, HFONT, OUT_DEFAULT_PRECIS, PS_SOLID, RGBQUAD,
    SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_BUTTON, ODT_COMBOBOX, ODT_LISTBOX};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowTextW, IsWindow, LoadCursorW, MessageBoxW, PostQuitMessage,
    RegisterClassExW, SendMessageW, SetForegroundWindow, SetWindowTextW, ShowWindow,
    SystemParametersInfoW, TranslateMessage, BS_OWNERDRAW, CBS_DROPDOWNLIST, CBS_HASSTRINGS,
    CBS_OWNERDRAWFIXED, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CB_SETITEMHEIGHT, CBN_SELCHANGE,
    CS_HREDRAW, CS_VREDRAW, ES_AUTOHSCROLL, HMENU, IDC_ARROW, IDYES, LBS_HASSTRINGS, LBS_NOTIFY,
    LBS_OWNERDRAWFIXED, LB_ADDSTRING, LB_GETCURSEL, LB_RESETCONTENT, LB_SETCURSEL, LB_SETITEMHEIGHT,
    LBN_DBLCLK, MB_ICONERROR, MB_ICONQUESTION, MB_OK, MB_YESNO, MSG, SPI_GETWORKAREA, SW_HIDE,
    SW_RESTORE, SW_SHOW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN,
    WM_CTLCOLOREDIT,
    WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM, WM_ERASEBKGND, WM_MEASUREITEM,
    WM_PAINT, WM_SETFONT, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use crate::ui_render::Canvas;

const IDC_HOTKEY_COMBO: usize = 2001;
const IDC_DICT_SUMMARY: usize = 2002;
const IDC_DICT_LIST: usize = 2003;
const IDC_CAT_COMBO: usize = 2004;
const IDC_WEIGHT_COMBO: usize = 2005;
const IDC_NAME_EDIT: usize = 2006;
const IDC_BTN_IMPORT: usize = 2007;
const IDC_BTN_TOGGLE: usize = 2008;
const IDC_BTN_DELETE: usize = 2009;
const IDC_BTN_EXPORT_TPL: usize = 2010;
const IDC_BTN_OPEN_DIR: usize = 2011;
const IDC_STATUS_LABEL: usize = 2012;

const CATEGORIES: &[&str] = &["企业词库", "部门词库", "个人词库", "通用词库"];
const WEIGHT_OPTIONS: &[(&str, f32)] = &[
    ("2.5（推荐 · 企业优先）", 2.5),
    ("4.0（高优 · 强置顶）", 4.0),
    ("1.5（温和加权）", 1.5),
    ("1.0（标准权重）", 1.0),
];

// DWM attributes (Windows 10 2004+ / Windows 11).
const DWMWA_USE_IMMERSIVE_DARK_MODE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(20);
const DWMWA_WINDOW_CORNER_PREFERENCE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);
const DWMWCP_ROUND: u32 = 2;

// Warm dark-charcoal + tangerine-orange palette matching candidate bar & macOS Settings.
#[inline]
const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

const COL_BG: COLORREF = rgb(22, 20, 21); // #161415
const COL_CARD: COLORREF = rgb(31, 28, 30); // #1F1C1E
const COL_CARD_BORDER: COLORREF = rgb(68, 58, 54); // #443A36
const COL_INPUT_BG: COLORREF = rgb(23, 20, 22); // #171416
const COL_INPUT_BORDER: COLORREF = rgb(78, 66, 61); // #4E423D
const COL_DIVIDER: COLORREF = rgb(52, 45, 44); // #342D2C

const COL_ACCENT: COLORREF = rgb(235, 108, 34); // #EB6C22
const COL_ACCENT_PRESSED: COLORREF = rgb(208, 88, 22); // #D05816
const COL_ACCENT_BORDER: COLORREF = rgb(255, 178, 122); // #FFB27A
const COL_ACCENT_TEXT: COLORREF = rgb(255, 192, 134); // #FFC086

const COL_BTN_BG: COLORREF = rgb(46, 41, 43); // #2E292B
const COL_BTN_PRESSED: COLORREF = rgb(62, 55, 57); // #3E3739
const COL_BTN_BORDER: COLORREF = rgb(86, 74, 68); // #564A44

const COL_DANGER_BG: COLORREF = rgb(48, 36, 37); // #302425
const COL_DANGER_PRESSED: COLORREF = rgb(78, 38, 38); // #4E2626
const COL_DANGER_BORDER: COLORREF = rgb(118, 68, 68); // #764444
const COL_DANGER_FG: COLORREF = rgb(255, 162, 156); // #FFA29C

const COL_SEL_BG: COLORREF = rgb(54, 42, 36); // #362A24
const COL_SEL_BORDER: COLORREF = rgb(235, 108, 34);

const COL_PILL_ON_BG: COLORREF = rgb(36, 62, 48);
const COL_PILL_ON_FG: COLORREF = rgb(132, 226, 166);
const COL_PILL_OFF_BG: COLORREF = rgb(48, 43, 44);
const COL_PILL_OFF_FG: COLORREF = rgb(162, 148, 139);

const COL_TITLE: COLORREF = rgb(252, 240, 232); // #FCF0E8
const COL_TEXT: COLORREF = rgb(244, 237, 232); // #F4EDE8
const COL_HINT: COLORREF = rgb(158, 143, 134); // #9E8F86
const COL_WHITE: COLORREF = rgb(255, 255, 255);

/// Callback invoked whenever `config.json` changes so the engine hot-reloads immediately.
pub type ConfigChangedCallback = Arc<dyn Fn() + Send + Sync>;

struct ActiveWindowSlot {
    hwnd: Option<isize>,
}

static ACTIVE_SETTINGS_HWND: OnceLock<Mutex<ActiveWindowSlot>> = OnceLock::new();

fn active_slot() -> &'static Mutex<ActiveWindowSlot> {
    ACTIVE_SETTINGS_HWND.get_or_init(|| Mutex::new(ActiveWindowSlot { hwnd: None }))
}

/// Open the Settings window (or bring an already-open Settings window to front).
pub fn open_settings_window(
    base_dict_entries: usize,
    char_pinyin: Arc<HashMap<char, String>>,
    on_changed: ConfigChangedCallback,
) {
    if let Ok(mut slot) = active_slot().lock() {
        if let Some(raw) = slot.hwnd {
            let hwnd = HWND(raw as *mut c_void);
            unsafe {
                if IsWindow(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let _ = SetForegroundWindow(hwnd);
                    return;
                }
            }
            slot.hwnd = None;
        }
    }

    thread::spawn(move || {
        run_settings_thread(base_dict_entries, char_pinyin, on_changed);
    });
}

struct LayoutRects {
    scale: f32,
    header_badge: RECT,
    card1: RECT,
    card2: RECT,
    card3: RECT,
    scheme_pill: RECT,
    scheme_note: RECT,
    name_frame: RECT,
    list_frame: RECT,
}

struct SettingsWinState {
    base_dict_entries: usize,
    char_pinyin: Arc<HashMap<char, String>>,
    config_path: PathBuf,
    dicts_dir: PathBuf,
    config: LutraConfig,
    on_changed: ConfigChangedCallback,
    layout: LayoutRects,
    otter_rgba: Vec<u8>,
    otter_size: i32,
    brush_bg: HBRUSH,
    brush_card: HBRUSH,
    brush_input: HBRUSH,
    font_title: HFONT,
    font_section: HFONT,
    font_regular: HFONT,
    font_small: HFONT,
    font_bold: HFONT,
    hotkey_combo: HWND,
    summary_label: HWND,
    dict_list: HWND,
    empty_label: HWND,
    hk_hint: HWND,
    fmt_hint: HWND,
    name_edit: HWND,
    cat_combo: HWND,
    weight_combo: HWND,
    status_label: HWND,
}

thread_local! {
    static SETTINGS_STATE: RefCell<Option<SettingsWinState>> = const { RefCell::new(None) };
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[inline]
fn sx(logical: i32, scale: f32) -> i32 {
    ((logical as f32) * scale).round() as i32
}

#[inline]
fn make_rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

unsafe fn make_font(px: i32, bold: bool) -> HFONT {
    CreateFontW(
        -px.max(10),
        0,
        0,
        0,
        if bold { FW_SEMIBOLD.0 } else { FW_NORMAL.0 } as i32,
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

unsafe fn set_ctrl_font(hwnd: HWND, font: HFONT) {
    let _ = SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
}

fn render_otter_bgra(size: i32) -> Vec<u8> {
    let mut buf = vec![0u8; (size * size * 4) as usize];
    let mut canvas = Canvas::new(size, size, &mut buf);
    canvas.draw_tada_otter_badge(size as f32 * 0.5, size as f32 * 0.5, size as f32 * 0.48);
    buf
}

fn run_settings_thread(
    base_dict_entries: usize,
    char_pinyin: Arc<HashMap<char, String>>,
    on_changed: ConfigChangedCallback,
) {
    let config_path = LutraConfig::default_config_path();
    let dicts_dir = LutraConfig::default_dicts_dir();
    let config = LutraConfig::load_or_default(&config_path);

    unsafe {
        let Ok(hinstance) = GetModuleHandleW(None) else {
            return;
        };
        let class_name = w!("LutraSettingsWindowClassV2");
        let brush_bg = CreateSolidBrush(COL_BG);
        let brush_card = CreateSolidBrush(COL_CARD);
        let brush_input = CreateSolidBrush(COL_INPUT_BG);

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(settings_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: brush_bg,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let mut wa = RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 800,
        };
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut wa as *mut _ as *mut _),
            Default::default(),
        );

        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("小水獭输入法 Lutra · 设置"),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
            wa.left + 120,
            wa.top + 80,
            660,
            660,
            None,
            None,
            hinstance,
            None,
        ) else {
            let _ = DeleteObject(brush_bg);
            let _ = DeleteObject(brush_card);
            let _ = DeleteObject(brush_input);
            return;
        };

        // Enable Windows 10/11 dark title bar & rounded window corners (best-effort).
        let dark_mode: u32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_mode as *const _ as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
        let corner_pref: u32 = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner_pref as *const _ as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );

        if let Ok(mut slot) = active_slot().lock() {
            slot.hwnd = Some(hwnd.0 as isize);
        }

        let dpi = GetDpiForWindow(hwnd);
        let scale = if dpi >= 96 {
            (dpi as f32 / 96.0).clamp(1.0, 2.5)
        } else {
            1.0
        };

        let win_w = sx(668, scale);
        let win_h = sx(668, scale);
        let cx = wa.left + ((wa.right - wa.left) - win_w) / 2;
        let cy = wa.top + ((wa.bottom - wa.top) - win_h) / 2;
        let _ = windows::Win32::UI::WindowsAndMessaging::MoveWindow(
            hwnd,
            cx.max(wa.left + 16),
            cy.max(wa.top + 16),
            win_w,
            win_h,
            true,
        );

        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let client_w = (client.right - client.left).max(sx(640, scale));

        let font_title = make_font(sx(18, scale), true);
        let font_section = make_font(sx(14, scale), true);
        let font_regular = make_font(sx(13, scale), false);
        let font_bold = make_font(sx(13, scale), true);
        let font_small = make_font(sx(12, scale), false);

        let pad = sx(20, scale);
        let card_w = client_w - pad * 2;
        let inner_x = pad + sx(16, scale);
        let inner_w = card_w - sx(32, scale);

        // --- Header ---
        let header_badge = make_rect(pad, sx(16, scale), sx(38, scale), sx(38, scale));

        // --- Card 1: 快捷键设置 ---
        let card1 = make_rect(pad, sx(68, scale), card_w, sx(106, scale));
        let mut y = card1.top + sx(14, scale);

        let sec1 = create_static(hwnd, hinstance, "一、快捷键设置（中 / 英文切换）", inner_x, y, inner_w, sx(22, scale), 0);
        set_ctrl_font(sec1, font_section);
        y += sx(28, scale);

        let hk_lbl = create_static(hwnd, hinstance, "切换快捷键：", inner_x, y + sx(5, scale), sx(90, scale), sx(22, scale), 0);
        set_ctrl_font(hk_lbl, font_regular);

        let hotkey_combo = create_dark_combo(
            hwnd,
            hinstance,
            inner_x + sx(92, scale),
            y,
            sx(310, scale),
            sx(260, scale),
            IDC_HOTKEY_COMBO,
            scale,
        );
        set_ctrl_font(hotkey_combo, font_regular);

        let mut selected_hk_idx = 0usize;
        for (idx, hk) in ToggleHotkey::ALL.iter().enumerate() {
            let w_label = to_wide(hk.display_label());
            let _ = SendMessageW(hotkey_combo, CB_ADDSTRING, WPARAM(0), LPARAM(w_label.as_ptr() as isize));
            if *hk == config.toggle_hotkey {
                selected_hk_idx = idx;
            }
        }
        let _ = SendMessageW(hotkey_combo, CB_SETCURSEL, WPARAM(selected_hk_idx), LPARAM(0));
        y += sx(34, scale);

        let hk_hint = create_static(
            hwnd,
            hinstance,
            "单按 Shift / Ctrl 在松开时切换（组词中轻按直接上屏原字母）；Ctrl + Space 组合键直接拦截，不漏给底层输入法。",
            inner_x,
            y,
            inner_w,
            sx(22, scale),
            0,
        );
        set_ctrl_font(hk_hint, font_small);

        // --- Card 2: 输入方案 ---
        let card2 = make_rect(pad, card1.bottom + sx(12, scale), card_w, sx(70, scale));
        let sec2 = create_static(hwnd, hinstance, "二、输入方案", inner_x, card2.top + sx(12, scale), inner_w, sx(22, scale), 0);
        set_ctrl_font(sec2, font_section);

        let scheme_pill = make_rect(inner_x, card2.top + sx(38, scale), sx(48, scale), sx(21, scale));
        let scheme_note = make_rect(
            scheme_pill.right + sx(10, scale),
            card2.top + sx(39, scale),
            inner_w - sx(58, scale),
            sx(20, scale),
        );

        // --- Card 3: 词库管理 ---
        let card3_top = card2.bottom + sx(12, scale);
        let card3_h = sx(322, scale);
        let card3 = make_rect(pad, card3_top, card_w, card3_h);
        y = card3.top + sx(14, scale);

        let sec3 = create_static(hwnd, hinstance, "三、词库管理（企业词库 / 部门词库 / 自定义词库）", inner_x, y, inner_w, sx(22, scale), 0);
        set_ctrl_font(sec3, font_section);
        y += sx(24, scale);

        let summary_label = create_static(hwnd, hinstance, "", inner_x, y, inner_w, sx(18, scale), IDC_DICT_SUMMARY);
        set_ctrl_font(summary_label, font_small);
        y += sx(24, scale);

        let list_h = sx(148, scale);
        let list_frame = make_rect(inner_x, y, inner_w, list_h);
        let empty_txt = to_wide("暂未导入扩展词库\n点击下方「导入词库…」添加，或点击「导出模板…」获取示例模板");
        let empty_label = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            PCWSTR(empty_txt.as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x0001), // SS_CENTER
            list_frame.left + sx(16, scale),
            list_frame.top + sx(54, scale),
            (list_frame.right - list_frame.left - sx(32, scale)).max(40),
            sx(44, scale),
            hwnd,
            HMENU(0 as *mut c_void),
            hinstance,
            None,
        )
        .unwrap_or_default();
        set_ctrl_font(empty_label, font_small);
        let dict_list = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("LISTBOX"),
            PCWSTR::null(),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_VSCROLL
                | WINDOW_STYLE((LBS_NOTIFY | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32),
            list_frame.left + 1,
            list_frame.top + 1,
            (list_frame.right - list_frame.left - 2).max(10),
            (list_frame.bottom - list_frame.top - 2).max(10),
            hwnd,
            HMENU(IDC_DICT_LIST as *mut c_void),
            hinstance,
            None,
        )
        .unwrap_or_default();
        set_ctrl_font(dict_list, font_regular);
        let _ = SendMessageW(dict_list, LB_SETITEMHEIGHT, WPARAM(0), LPARAM(sx(48, scale) as isize));
        y += list_h + sx(12, scale);

        // Metadata inputs row: Name / Category / Weight (generous widths, zero clipping)
        let name_lbl = create_static(hwnd, hinstance, "名称", inner_x, y + sx(5, scale), sx(32, scale), sx(20, scale), 0);
        set_ctrl_font(name_lbl, font_regular);

        let name_frame = make_rect(inner_x + sx(36, scale), y, sx(144, scale), sx(28, scale));
        let name_edit = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            name_frame.left + sx(8, scale),
            name_frame.top + sx(5, scale),
            (name_frame.right - name_frame.left - sx(16, scale)).max(20),
            sx(19, scale),
            hwnd,
            HMENU(IDC_NAME_EDIT as *mut c_void),
            hinstance,
            None,
        )
        .unwrap_or_default();
        set_ctrl_font(name_edit, font_regular);

        let cat_lbl_x = name_frame.right + sx(14, scale);
        let cat_lbl = create_static(hwnd, hinstance, "分类", cat_lbl_x, y + sx(5, scale), sx(32, scale), sx(20, scale), 0);
        set_ctrl_font(cat_lbl, font_regular);
        let cat_combo = create_dark_combo(
            hwnd,
            hinstance,
            cat_lbl_x + sx(36, scale),
            y,
            sx(108, scale),
            sx(160, scale),
            IDC_CAT_COMBO,
            scale,
        );
        set_ctrl_font(cat_combo, font_regular);
        for cat in CATEGORIES {
            let w_cat = to_wide(cat);
            let _ = SendMessageW(cat_combo, CB_ADDSTRING, WPARAM(0), LPARAM(w_cat.as_ptr() as isize));
        }
        let _ = SendMessageW(cat_combo, CB_SETCURSEL, WPARAM(0), LPARAM(0));

        let wt_lbl_x = cat_lbl_x + sx(36 + 108 + 14, scale);
        let wt_lbl = create_static(hwnd, hinstance, "权重", wt_lbl_x, y + sx(5, scale), sx(32, scale), sx(20, scale), 0);
        set_ctrl_font(wt_lbl, font_regular);
        let wt_combo_x = wt_lbl_x + sx(36, scale);
        let wt_combo_w = (inner_x + inner_w - wt_combo_x).max(sx(160, scale));
        let weight_combo = create_dark_combo(
            hwnd,
            hinstance,
            wt_combo_x,
            y,
            wt_combo_w,
            sx(160, scale),
            IDC_WEIGHT_COMBO,
            scale,
        );
        set_ctrl_font(weight_combo, font_regular);
        for (label, _) in WEIGHT_OPTIONS {
            let w_opt = to_wide(label);
            let _ = SendMessageW(weight_combo, CB_ADDSTRING, WPARAM(0), LPARAM(w_opt.as_ptr() as isize));
        }
        let _ = SendMessageW(weight_combo, CB_SETCURSEL, WPARAM(0), LPARAM(0));
        y += sx(40, scale);

        // Action buttons row (owner-drawn modern flat rounded buttons)
        let btn_h = sx(32, scale);
        let gap = sx(8, scale);
        let b1_w = sx(118, scale);
        let b2_w = sx(106, scale);
        let b3_w = sx(96, scale);
        let b4_w = sx(110, scale);
        let b5_w = (inner_w - b1_w - b2_w - b3_w - b4_w - gap * 4).max(sx(90, scale));

        let mut bx = inner_x;
        let b1 = create_owner_button(hwnd, hinstance, "导入词库…", bx, y, b1_w, btn_h, IDC_BTN_IMPORT);
        bx += b1_w + gap;
        let b2 = create_owner_button(hwnd, hinstance, "启用 / 停用", bx, y, b2_w, btn_h, IDC_BTN_TOGGLE);
        bx += b2_w + gap;
        let b3 = create_owner_button(hwnd, hinstance, "删除词库", bx, y, b3_w, btn_h, IDC_BTN_DELETE);
        bx += b3_w + gap;
        let b4 = create_owner_button(hwnd, hinstance, "导出模板…", bx, y, b4_w, btn_h, IDC_BTN_EXPORT_TPL);
        bx += b4_w + gap;
        let b5 = create_owner_button(hwnd, hinstance, "打开目录", bx, y, b5_w, btn_h, IDC_BTN_OPEN_DIR);
        for b in [b1, b2, b3, b4, b5] {
            set_ctrl_font(b, font_regular);
        }
        y += btn_h + sx(10, scale);

        let fmt_hint = create_static(
            hwnd,
            hinstance,
            "支持 TSV / 纯汉字 .txt（自动注音）/ Rime .dict.yaml / .ltrd · 名称留空默认取文件名 · 双击列表项快速开关",
            inner_x,
            y,
            inner_w,
            sx(18, scale),
            0,
        );
        set_ctrl_font(fmt_hint, font_small);

        // --- Bottom status bar ---
        let status_label = create_static(
            hwnd,
            hinstance,
            "提示：点击「导出模板…」可在词库目录生成 TSV / TXT / Rime YAML 示例模板并自动打开文件夹。",
            pad,
            card3.bottom + sx(10, scale),
            card_w,
            sx(34, scale),
            IDC_STATUS_LABEL,
        );
        set_ctrl_font(status_label, font_small);

        let otter_size = sx(44, scale).clamp(32, 96);
        let otter_rgba = render_otter_bgra(otter_size);

        SETTINGS_STATE.with(|cell| {
            *cell.borrow_mut() = Some(SettingsWinState {
                base_dict_entries,
                char_pinyin,
                config_path,
                dicts_dir,
                config,
                on_changed,
                layout: LayoutRects {
                    scale,
                    header_badge,
                    card1,
                    card2,
                    card3,
                    scheme_pill,
                    scheme_note,
                    name_frame,
                    list_frame,
                },
                otter_rgba,
                otter_size,
                brush_bg,
                brush_card,
                brush_input,
                font_title,
                font_section,
                font_regular,
                font_small,
                font_bold,
                hotkey_combo,
                summary_label,
                dict_list,
                empty_label,
                hk_hint,
                fmt_hint,
                name_edit,
                cat_combo,
                weight_combo,
                status_label,
            });
        });

        refresh_dict_list_ui();
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        SETTINGS_STATE.with(|cell| {
            if let Some(st) = cell.borrow_mut().take() {
                let _ = DeleteObject(st.brush_bg);
                let _ = DeleteObject(st.brush_card);
                let _ = DeleteObject(st.brush_input);
                let _ = DeleteObject(st.font_title);
                let _ = DeleteObject(st.font_section);
                let _ = DeleteObject(st.font_regular);
                let _ = DeleteObject(st.font_small);
                let _ = DeleteObject(st.font_bold);
            }
        });
        if let Ok(mut slot) = active_slot().lock() {
            slot.hwnd = None;
        }
    }
}

unsafe fn create_static(
    parent: HWND,
    hinstance: windows::Win32::Foundation::HMODULE,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
) -> HWND {
    let wt = to_wide(text);
    CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        PCWSTR(wt.as_ptr()),
        WS_CHILD | WS_VISIBLE,
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as *mut c_void),
        hinstance,
        None,
    )
    .unwrap_or_default()
}

unsafe fn create_dark_combo(
    parent: HWND,
    hinstance: windows::Win32::Foundation::HMODULE,
    x: i32,
    y: i32,
    w: i32,
    drop_h: i32,
    id: usize,
    scale: f32,
) -> HWND {
    let cb = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("COMBOBOX"),
        PCWSTR::null(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_VSCROLL
            | WINDOW_STYLE((CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS) as u32),
        x,
        y,
        w,
        drop_h,
        parent,
        HMENU(id as *mut c_void),
        hinstance,
        None,
    )
    .unwrap_or_default();
    let _ = SendMessageW(cb, CB_SETITEMHEIGHT, WPARAM(usize::MAX), LPARAM(sx(22, scale) as isize));
    let _ = SendMessageW(cb, CB_SETITEMHEIGHT, WPARAM(0), LPARAM(sx(24, scale) as isize));
    cb
}

unsafe fn create_owner_button(
    parent: HWND,
    hinstance: windows::Win32::Foundation::HMODULE,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
) -> HWND {
    let wt = to_wide(text);
    CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("BUTTON"),
        PCWSTR(wt.as_ptr()),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as *mut c_void),
        hinstance,
        None,
    )
    .unwrap_or_default()
}

unsafe fn set_status_text(hwnd: HWND, text: &str) {
    SETTINGS_STATE.with(|cell| {
        if let Some(st) = cell.borrow().as_ref() {
            let wt = to_wide(text);
            let _ = SetWindowTextW(st.status_label, PCWSTR(wt.as_ptr()));
            let _ = InvalidateRect(st.status_label, None, true);
            let _ = InvalidateRect(hwnd, None, false);
        }
    });
}

unsafe fn refresh_dict_list_ui() {
    SETTINGS_STATE.with(|cell| {
        let borrow = cell.borrow();
        let Some(st) = borrow.as_ref() else {
            return;
        };

        let prev_sel = SendMessageW(st.dict_list, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
        let _ = SendMessageW(st.dict_list, LB_RESETCONTENT, WPARAM(0), LPARAM(0));

        let mut enabled_packs = 0usize;
        let mut enabled_entries = 0usize;
        for pack in &st.config.dictionaries {
            if pack.enabled {
                enabled_packs += 1;
                enabled_entries += pack.entry_count;
            }
            let w_line = to_wide(&pack.name);
            let _ = SendMessageW(st.dict_list, LB_ADDSTRING, WPARAM(0), LPARAM(w_line.as_ptr() as isize));
        }

        if prev_sel >= 0 && (prev_sel as usize) < st.config.dictionaries.len() {
            let _ = SendMessageW(st.dict_list, LB_SETCURSEL, WPARAM(prev_sel as usize), LPARAM(0));
        } else if !st.config.dictionaries.is_empty() {
            let _ = SendMessageW(st.dict_list, LB_SETCURSEL, WPARAM(0), LPARAM(0));
        }

        let has_items = !st.config.dictionaries.is_empty();
        let _ = ShowWindow(st.dict_list, if has_items { SW_SHOW } else { SW_HIDE });
        let _ = ShowWindow(st.empty_label, if has_items { SW_HIDE } else { SW_SHOW });
        let _ = InvalidateRect(st.empty_label, None, true);

        let total = st.base_dict_entries + enabled_entries;
        let summary = format!(
            "基础离线词库：{} 条  ·  已启用扩展词库：{} 个（+{} 条）  ·  总计：{} 条",
            st.base_dict_entries, enabled_packs, enabled_entries, total
        );
        let w_sum = to_wide(&summary);
        let _ = SetWindowTextW(st.summary_label, PCWSTR(w_sum.as_ptr()));
        let _ = InvalidateRect(st.summary_label, None, true);
        let _ = InvalidateRect(st.dict_list, None, true);
    });
}

unsafe fn draw_rounded_box(hdc: HDC, rc: &RECT, radius: i32, fill: COLORREF, border: COLORREF) {
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, border);
    let old_b = SelectObject(hdc, brush);
    let old_p = SelectObject(hdc, pen);
    let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    let _ = DeleteObject(brush);
    let _ = DeleteObject(pen);
}

unsafe fn draw_text_line(
    hdc: HDC,
    text: &str,
    rc: &RECT,
    color: COLORREF,
    font: HFONT,
    flags: u32,
) {
    let old_f = SelectObject(hdc, font);
    let old_c = SetTextColor(hdc, color);
    let old_bk = SetBkMode(hdc, TRANSPARENT);
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut box_rc = *rc;
    let _ = DrawTextW(
        hdc,
        &mut wide,
        &mut box_rc,
        windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT(flags),
    );
    SetBkMode(hdc, BACKGROUND_MODE(old_bk as u32));
    SetTextColor(hdc, old_c);
    SelectObject(hdc, old_f);
}

unsafe fn paint_settings_window(hwnd: HWND) {
    use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);

    SETTINGS_STATE.with(|cell| {
        let borrow = cell.borrow();
        let Some(st) = borrow.as_ref() else {
            return;
        };
        let scale = st.layout.scale;
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        FillRect(hdc, &client, st.brush_bg);

        // Draw rounded section cards.
        let card_r = sx(14, scale);
        draw_rounded_box(hdc, &st.layout.card1, card_r, COL_CARD, COL_CARD_BORDER);
        draw_rounded_box(hdc, &st.layout.card2, card_r, COL_CARD, COL_CARD_BORDER);
        draw_rounded_box(hdc, &st.layout.card3, card_r, COL_CARD, COL_CARD_BORDER);

        // Draw rounded input / listbox frames.
        draw_rounded_box(hdc, &st.layout.list_frame, sx(8, scale), COL_INPUT_BG, COL_INPUT_BORDER);
        draw_rounded_box(hdc, &st.layout.name_frame, sx(6, scale), COL_INPUT_BG, COL_INPUT_BORDER);

        // Draw otter badge in header (alpha-blended over COL_BG).
        let b_rc = st.layout.header_badge;
        let bw = (b_rc.right - b_rc.left).max(1);
        let bh = (b_rc.bottom - b_rc.top).max(1);
        let mem_dc = CreateCompatibleDC(hdc);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: st.otter_size,
                biHeight: -st.otter_size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            bmiColors: [RGBQUAD::default(); 1],
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        if let Ok(dib) = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bits.is_null() {
                let old_bmp = SelectObject(mem_dc, dib);
                // Pre-composite premultiplied otter BGRA onto solid COL_BG.
                let dst = std::slice::from_raw_parts_mut(bits as *mut u8, st.otter_rgba.len());
                let bg_r = (COL_BG.0 & 0xFF) as f32;
                let bg_g = ((COL_BG.0 >> 8) & 0xFF) as f32;
                let bg_b = ((COL_BG.0 >> 16) & 0xFF) as f32;
                for (out_px, src_px) in dst.chunks_exact_mut(4).zip(st.otter_rgba.chunks_exact(4)) {
                    let a = src_px[3] as f32 / 255.0;
                    let inv = 1.0 - a;
                    out_px[0] = (src_px[0] as f32 + bg_b * inv).clamp(0.0, 255.0) as u8;
                    out_px[1] = (src_px[1] as f32 + bg_g * inv).clamp(0.0, 255.0) as u8;
                    out_px[2] = (src_px[2] as f32 + bg_r * inv).clamp(0.0, 255.0) as u8;
                    out_px[3] = 255;
                }
                if bw == st.otter_size && bh == st.otter_size {
                    let _ = BitBlt(hdc, b_rc.left, b_rc.top, bw, bh, mem_dc, 0, 0, SRCCOPY);
                } else {
                    let _ = StretchDIBits(
                        hdc,
                        b_rc.left,
                        b_rc.top,
                        bw,
                        bh,
                        0,
                        0,
                        st.otter_size,
                        st.otter_size,
                        Some(bits),
                        &bmi,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                }
                SelectObject(mem_dc, old_bmp);
            }
            let _ = DeleteObject(dib);
        }
        let _ = DeleteDC(mem_dc);

        // Header text.
        let title_rc = make_rect(b_rc.right + sx(12, scale), sx(15, scale), sx(460, scale), sx(24, scale));
        draw_text_line(hdc, "小水獭输入法 Lutra · 设置", &title_rc, COL_TITLE, st.font_title, (DT_LEFT | DT_SINGLELINE | DT_VCENTER).0);
        let sub_rc = make_rect(b_rc.right + sx(12, scale), sx(38, scale), sx(480, scale), sx(18, scale));
        draw_text_line(hdc, "100% 离线 · 隐私优先 · 词库与快捷键修改后毫秒级热加载", &sub_rc, COL_HINT, st.font_small, (DT_LEFT | DT_SINGLELINE | DT_VCENTER).0);

        // Card 2 scheme pill ("全拼") + description.
        draw_rounded_box(hdc, &st.layout.scheme_pill, sx(10, scale), COL_ACCENT, COL_ACCENT_BORDER);
        draw_text_line(
            hdc,
            "全拼",
            &st.layout.scheme_pill,
            COL_WHITE,
            st.font_bold,
            (DT_CENTER | DT_SINGLELINE | DT_VCENTER).0,
        );
        draw_text_line(
            hdc,
            "双拼（小鹤 / 微软 / 自然码）与 五笔 86 / 98 将在后续阶段接入",
            &st.layout.scheme_note,
            COL_HINT,
            st.font_regular,
            (DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS).0,
        );
    });

    let _ = EndPaint(hwnd, &ps);
}

unsafe fn handle_draw_item(dis: &DRAWITEMSTRUCT) {
    SETTINGS_STATE.with(|cell| {
        let borrow = cell.borrow();
        let Some(st) = borrow.as_ref() else {
            return;
        };
        let scale = st.layout.scale;
        let hdc = dis.hDC;
        let rc = dis.rcItem;

        if dis.CtlType == ODT_BUTTON {
            let id = dis.CtlID as usize;
            let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
            let (bg, border, fg, font, label) = match id {
                IDC_BTN_IMPORT => (
                    if pressed { COL_ACCENT_PRESSED } else { COL_ACCENT },
                    COL_ACCENT_BORDER,
                    COL_WHITE,
                    st.font_bold,
                    "导入词库…",
                ),
                IDC_BTN_TOGGLE => (
                    if pressed { COL_BTN_PRESSED } else { COL_BTN_BG },
                    COL_BTN_BORDER,
                    COL_TEXT,
                    st.font_regular,
                    "启用 / 停用",
                ),
                IDC_BTN_DELETE => (
                    if pressed { COL_DANGER_PRESSED } else { COL_DANGER_BG },
                    COL_DANGER_BORDER,
                    COL_DANGER_FG,
                    st.font_regular,
                    "删除词库",
                ),
                IDC_BTN_EXPORT_TPL => (
                    if pressed { COL_BTN_PRESSED } else { COL_BTN_BG },
                    COL_BTN_BORDER,
                    COL_ACCENT_TEXT,
                    st.font_regular,
                    "导出模板…",
                ),
                _ => (
                    if pressed { COL_BTN_PRESSED } else { COL_BTN_BG },
                    COL_BTN_BORDER,
                    COL_TEXT,
                    st.font_regular,
                    "打开目录",
                ),
            };
            FillRect(hdc, &rc, st.brush_card);
            draw_rounded_box(hdc, &rc, sx(8, scale), bg, border);
            draw_text_line(
                hdc,
                label,
                &rc,
                fg,
                font,
                (DT_CENTER | DT_SINGLELINE | DT_VCENTER).0,
            );
            return;
        }

        if dis.CtlType == ODT_COMBOBOX {
            let id = dis.CtlID as usize;
            let selected = (dis.itemState.0 & ODS_SELECTED.0) != 0;
            let is_edit_area = (dis.itemState.0 & 0x1000) != 0; // ODS_COMBOBOXEDIT
            let bg = if is_edit_area {
                COL_INPUT_BG
            } else if selected {
                COL_SEL_BG
            } else {
                COL_CARD
            };
            let brush = CreateSolidBrush(bg);
            FillRect(hdc, &rc, brush);
            let _ = DeleteObject(brush);

            let idx = dis.itemID as usize;
            let text = match id {
                IDC_HOTKEY_COMBO => ToggleHotkey::ALL.get(idx).map(|h| h.display_label()).unwrap_or(""),
                IDC_CAT_COMBO => CATEGORIES.get(idx).copied().unwrap_or(""),
                IDC_WEIGHT_COMBO => WEIGHT_OPTIONS.get(idx).map(|(l, _)| *l).unwrap_or(""),
                _ => "",
            };
            let mut tr = rc;
            tr.left += sx(8, scale);
            tr.right -= sx(6, scale);
            draw_text_line(
                hdc,
                text,
                &tr,
                COL_TEXT,
                st.font_regular,
                (DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS).0,
            );
            return;
        }

        if dis.CtlType == ODT_LISTBOX {
            FillRect(hdc, &rc, st.brush_input);
            let idx = dis.itemID as usize;
            let Some(pack) = st.config.dictionaries.get(idx) else {
                return;
            };
            let selected = (dis.itemState.0 & ODS_SELECTED.0) != 0;
            let mut row_rc = rc;
            row_rc.left += sx(6, scale);
            row_rc.right -= sx(6, scale);
            row_rc.top += sx(3, scale);
            row_rc.bottom -= sx(3, scale);

            if selected {
                draw_rounded_box(hdc, &row_rc, sx(7, scale), COL_SEL_BG, COL_SEL_BORDER);
            } else {
                let div_rc = RECT {
                    left: row_rc.left + sx(6, scale),
                    top: rc.bottom - 1,
                    right: row_rc.right - sx(6, scale),
                    bottom: rc.bottom,
                };
                let db = CreateSolidBrush(COL_DIVIDER);
                FillRect(hdc, &div_rc, db);
                let _ = DeleteObject(db);
            }

            // Status pill ("已启用" / "已停用")
            let pill_w = sx(52, scale);
            let pill_h = sx(20, scale);
            let pill_rc = make_rect(
                row_rc.left + sx(10, scale),
                row_rc.top + ((row_rc.bottom - row_rc.top) - pill_h) / 2,
                pill_w,
                pill_h,
            );
            let (p_bg, p_fg, p_txt) = if pack.enabled {
                (COL_PILL_ON_BG, COL_PILL_ON_FG, "已启用")
            } else {
                (COL_PILL_OFF_BG, COL_PILL_OFF_FG, "已停用")
            };
            draw_rounded_box(hdc, &pill_rc, sx(10, scale), p_bg, p_bg);
            draw_text_line(
                hdc,
                p_txt,
                &pill_rc,
                p_fg,
                st.font_small,
                (DT_CENTER | DT_SINGLELINE | DT_VCENTER).0,
            );

            // Name + category + metadata
            let text_x = pill_rc.right + sx(12, scale);
            let title = format!("{}   [{}]", pack.name, pack.category);
            let title_rc = make_rect(text_x, row_rc.top + sx(4, scale), row_rc.right - text_x - sx(8, scale), sx(19, scale));
            draw_text_line(
                hdc,
                &title,
                &title_rc,
                if pack.enabled { COL_TEXT } else { COL_HINT },
                st.font_bold,
                (DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS).0,
            );

            let src_tag = match pack.source {
                DictPackSource::LocalImport => "本地",
                DictPackSource::ManagedSync => "推送",
            };
            let short_hash: String = pack.sha256.chars().take(8).collect();
            let meta = format!(
                "{} 词 · 权重 {:.1} · v{} ({}) · sha256:{}",
                pack.entry_count, pack.weight, pack.version, src_tag, short_hash
            );
            let meta_rc = make_rect(text_x, row_rc.top + sx(23, scale), row_rc.right - text_x - sx(8, scale), sx(16, scale));
            draw_text_line(
                hdc,
                &meta,
                &meta_rc,
                COL_HINT,
                st.font_small,
                (DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS).0,
            );
        }
    });
}

unsafe fn read_edit_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = GetWindowTextW(hwnd, &mut buf);
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize]).trim().to_string()
}

unsafe fn pick_dictionary_file(owner: HWND) -> Option<PathBuf> {
    let mut file_buf = [0u16; 1024];
    let filter: Vec<u16> = "词库文件 (*.tsv;*.txt;*.yaml;*.yml;*.ltrd)\0*.tsv;*.txt;*.yaml;*.yml;*.ltrd\0所有文件 (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = to_wide("选择要导入的词库文件（支持 TSV / 纯文本词表 / Rime YAML / .ltrd）");
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if GetOpenFileNameW(&mut ofn).as_bool() {
        let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
        let path = String::from_utf16_lossy(&file_buf[..end]);
        if !path.is_empty() {
            return Some(PathBuf::from(path));
        }
    }
    None
}

unsafe fn handle_hotkey_changed(hwnd: HWND) {
    let changed_label = SETTINGS_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return None;
        };
        let sel = SendMessageW(st.hotkey_combo, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
        if sel < 0 || (sel as usize) >= ToggleHotkey::ALL.len() {
            return None;
        }
        let next_hk = ToggleHotkey::ALL[sel as usize];
        st.config.toggle_hotkey = next_hk;
        if let Err(err) = st.config.save_to_file(&st.config_path) {
            return Some(format!("保存配置失败：{err}"));
        }
        (st.on_changed)();
        Some(format!("已更新中 / 英文切换快捷键：{}（已立即生效）", next_hk.display_label()))
    });
    if let Some(msg) = changed_label {
        set_status_text(hwnd, &msg);
    }
}

unsafe fn handle_import_clicked(hwnd: HWND) {
    let Some(source_path) = pick_dictionary_file(hwnd) else {
        return;
    };

    let result = SETTINGS_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return Err("设置状态未初始化".to_string());
        };

        let custom_name = read_edit_text(st.name_edit);
        let cat_idx = SendMessageW(st.cat_combo, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
        let category = CATEGORIES
            .get(cat_idx.max(0) as usize)
            .copied()
            .unwrap_or("自定义词库");
        let wt_idx = SendMessageW(st.weight_combo, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
        let weight = WEIGHT_OPTIONS
            .get(wt_idx.max(0) as usize)
            .map(|(_, w)| *w)
            .unwrap_or(2.5);

        let meta = st
            .config
            .import_dict_pack_with_char_map(
                &source_path,
                &st.dicts_dir,
                &st.char_pinyin,
                if custom_name.is_empty() {
                    None
                } else {
                    Some(custom_name.as_str())
                },
                Some(category),
                weight,
            )
            .map_err(|e| e.to_string())?;

        st.config
            .save_to_file(&st.config_path)
            .map_err(|e| format!("写入配置失败: {e}"))?;
        let empty = to_wide("");
        let _ = SetWindowTextW(st.name_edit, PCWSTR(empty.as_ptr()));
        (st.on_changed)();
        Ok(meta)
    });

    match result {
        Ok(meta) => {
            refresh_dict_list_ui();
            set_status_text(
                hwnd,
                &format!(
                    "已导入「{}」（{}，{} 词，已自动启用并热加载生效）",
                    meta.name, meta.category, meta.entry_count
                ),
            );
        }
        Err(err) => {
            let msg = to_wide(&format!("词库导入失败：\n{err}"));
            let cap = to_wide("小水獭输入法 · 导入失败");
            let _ = MessageBoxW(hwnd, PCWSTR(msg.as_ptr()), PCWSTR(cap.as_ptr()), MB_OK | MB_ICONERROR);
            set_status_text(hwnd, &format!("导入失败：{err}"));
        }
    }
}

unsafe fn handle_toggle_selected_dict(hwnd: HWND) {
    let feedback = SETTINGS_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return None;
        };
        let sel = SendMessageW(st.dict_list, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
        if sel < 0 || (sel as usize) >= st.config.dictionaries.len() {
            return Some("请先在列表中选中一个词库".to_string());
        }
        let pack = &mut st.config.dictionaries[sel as usize];
        pack.enabled = !pack.enabled;
        let name = pack.name.clone();
        let enabled = pack.enabled;
        if let Err(err) = st.config.save_to_file(&st.config_path) {
            return Some(format!("保存配置失败：{err}"));
        }
        (st.on_changed)();
        Some(format!(
            "已{}词库「{}」（热加载生效）",
            if enabled { "启用" } else { "停用" },
            name
        ))
    });
    refresh_dict_list_ui();
    if let Some(msg) = feedback {
        set_status_text(hwnd, &msg);
    }
}

unsafe fn handle_delete_selected_dict(hwnd: HWND) {
    let target = SETTINGS_STATE.with(|cell| {
        let borrow = cell.borrow();
        let st = borrow.as_ref()?;
        let sel = SendMessageW(st.dict_list, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
        if sel < 0 || (sel as usize) >= st.config.dictionaries.len() {
            return None;
        }
        let pack = &st.config.dictionaries[sel as usize];
        Some((pack.id.clone(), pack.name.clone()))
    });

    let Some((id, name)) = target else {
        set_status_text(hwnd, "请先在列表中选中要删除的词库");
        return;
    };

    let prompt = to_wide(&format!("确定要删除词库「{name}」及其本地编译包吗？"));
    let cap = to_wide("删除词库确认");
    if MessageBoxW(
        hwnd,
        PCWSTR(prompt.as_ptr()),
        PCWSTR(cap.as_ptr()),
        MB_YESNO | MB_ICONQUESTION,
    ) != IDYES
    {
        return;
    }

    let feedback = SETTINGS_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return None;
        };
        st.config.remove_dict_pack(&id, &st.dicts_dir);
        if let Err(err) = st.config.save_to_file(&st.config_path) {
            return Some(format!("保存配置失败：{err}"));
        }
        (st.on_changed)();
        Some(format!("已删除词库「{name}」"))
    });
    refresh_dict_list_ui();
    if let Some(msg) = feedback {
        set_status_text(hwnd, &msg);
    }
}

unsafe fn handle_export_templates(hwnd: HWND) {
    let tpl_dir = SETTINGS_STATE.with(|cell| {
        cell.borrow().as_ref().map(|st| st.dicts_dir.join("templates"))
    });
    let Some(dir) = tpl_dir else {
        return;
    };
    match export_dict_templates(&dir) {
        Ok(path) => {
            let w_dir = to_wide(&path.to_string_lossy());
            let _ = ShellExecuteW(
                hwnd,
                w!("open"),
                PCWSTR(w_dir.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOW,
            );
            set_status_text(
                hwnd,
                &format!(
                    "已导出 3 种词库模板 + 使用说明至：{}（修改后点击「导入词库…」即可）",
                    path.display()
                ),
            );
        }
        Err(err) => {
            set_status_text(hwnd, &format!("导出模板失败：{err}"));
        }
    }
}

unsafe fn handle_open_dicts_dir(hwnd: HWND) {
    let dir = SETTINGS_STATE.with(|cell| {
        cell.borrow().as_ref().map(|st| st.dicts_dir.clone())
    });
    if let Some(d) = dir {
        let _ = std::fs::create_dir_all(&d);
        let w_dir = to_wide(&d.to_string_lossy());
        let _ = ShellExecuteW(
            hwnd,
            w!("open"),
            PCWSTR(w_dir.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOW,
        );
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            paint_settings_window(hwnd);
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let ctrl = HWND(lparam.0 as *mut c_void);
            SetBkMode(hdc, TRANSPARENT);
            let mut bg_kind = 1u8; // 0=bg, 1=card, 2=input
            SETTINGS_STATE.with(|cell| {
                if let Some(st) = cell.borrow().as_ref() {
                    if ctrl == st.status_label {
                        bg_kind = 0;
                        SetTextColor(hdc, COL_ACCENT_TEXT);
                    } else if ctrl == st.empty_label {
                        bg_kind = 2;
                        SetTextColor(hdc, COL_HINT);
                    } else if ctrl == st.summary_label || ctrl == st.hk_hint || ctrl == st.fmt_hint {
                        SetTextColor(hdc, COL_HINT);
                    } else {
                        SetTextColor(hdc, COL_TEXT);
                    }
                }
            });
            SETTINGS_STATE
                .with(|cell| {
                    cell.borrow().as_ref().map(|st| {
                        let bg = match bg_kind {
                            0 => st.brush_bg,
                            2 => st.brush_input,
                            _ => st.brush_card,
                        };
                        LRESULT(bg.0 as isize)
                    })
                })
                .unwrap_or(LRESULT(0))
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut c_void);
            SetTextColor(hdc, COL_TEXT);
            SetBkColor(hdc, COL_INPUT_BG);
            SETTINGS_STATE
                .with(|cell| cell.borrow().as_ref().map(|st| LRESULT(st.brush_input.0 as isize)))
                .unwrap_or(LRESULT(0))
        }
        WM_CTLCOLORLISTBOX => {
            let hdc = HDC(wparam.0 as *mut c_void);
            SetTextColor(hdc, COL_TEXT);
            SetBkColor(hdc, COL_INPUT_BG);
            SETTINGS_STATE
                .with(|cell| cell.borrow().as_ref().map(|st| LRESULT(st.brush_input.0 as isize)))
                .unwrap_or(LRESULT(0))
        }
        WM_CTLCOLORBTN => SETTINGS_STATE
            .with(|cell| cell.borrow().as_ref().map(|st| LRESULT(st.brush_card.0 as isize)))
            .unwrap_or(LRESULT(0)),
        WM_MEASUREITEM => {
            let mis = &mut *(lparam.0 as *mut MEASUREITEMSTRUCT);
            let scale = SETTINGS_STATE
                .with(|cell| cell.borrow().as_ref().map(|st| st.layout.scale))
                .unwrap_or(1.0);
            if mis.CtlType == ODT_LISTBOX {
                mis.itemHeight = sx(48, scale) as u32;
            } else if mis.CtlType == ODT_COMBOBOX {
                mis.itemHeight = sx(24, scale) as u32;
            }
            LRESULT(1)
        }
        WM_DRAWITEM => {
            let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
            handle_draw_item(dis);
            LRESULT(1)
        }
        WM_COMMAND => {
            let ctrl_id = (wparam.0 & 0xFFFF) as usize;
            let notify = ((wparam.0 >> 16) & 0xFFFF) as u32;
            match ctrl_id {
                IDC_HOTKEY_COMBO if notify == CBN_SELCHANGE => handle_hotkey_changed(hwnd),
                IDC_DICT_LIST if notify == LBN_DBLCLK => handle_toggle_selected_dict(hwnd),
                IDC_BTN_IMPORT => handle_import_clicked(hwnd),
                IDC_BTN_TOGGLE => handle_toggle_selected_dict(hwnd),
                IDC_BTN_DELETE => handle_delete_selected_dict(hwnd),
                IDC_BTN_EXPORT_TPL => handle_export_templates(hwnd),
                IDC_BTN_OPEN_DIR => handle_open_dicts_dir(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
