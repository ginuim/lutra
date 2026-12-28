//! Native Windows Settings window for Lutra IME (小水獭输入法).
//!
//! Runs on its own dedicated Win32 message-loop thread so file pickers and
//! dictionary compilation NEVER block the keyboard hook or candidate popup.
//!
//! Features:
//! - Global CN/EN toggle hotkey selector (Shift / Left Shift / Right Shift /
//!   Ctrl / Left Ctrl / Right Ctrl / Ctrl+Space / Disabled)
//! - Input scheme overview (Phase 1: Full Pinyin; Shuangpin & Wubi reserved)
//! - Layered enterprise/department dictionary manager (import TSV / TXT / Rime
//!   YAML / `.ltrd`, toggle on/off with instant hot reload, delete, open folder)

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use lutra_core::{LutraConfig, ToggleHotkey};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, GetStockObject, HBRUSH, HFONT, WHITE_BRUSH,
    ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, FF_DONTCARE,
    FW_NORMAL, FW_SEMIBOLD, OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetWindowTextW,
    IsWindow, LoadCursorW, MessageBoxW, PostQuitMessage, RegisterClassExW, SendMessageW,
    SetForegroundWindow, SetWindowTextW, ShowWindow, SystemParametersInfoW, TranslateMessage,
    BS_PUSHBUTTON, CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE,
    CS_HREDRAW, CS_VREDRAW, ES_AUTOHSCROLL, HMENU, IDC_ARROW, IDYES, LBS_NOTIFY, LB_ADDSTRING,
    LB_GETCURSEL, LB_RESETCONTENT, LB_SETCURSEL, LBN_DBLCLK, MB_ICONERROR, MB_ICONQUESTION,
    MB_OK, MB_YESNO, MSG, SPI_GETWORKAREA, SW_RESTORE, SW_SHOW, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_SETFONT, WNDCLASSEXW, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_EX_CLIENTEDGE, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    WS_VSCROLL,
};

const IDC_HOTKEY_COMBO: usize = 2001;
const IDC_DICT_SUMMARY: usize = 2002;
const IDC_DICT_LIST: usize = 2003;
const IDC_CAT_COMBO: usize = 2004;
const IDC_WEIGHT_COMBO: usize = 2005;
const IDC_NAME_EDIT: usize = 2006;
const IDC_BTN_IMPORT: usize = 2007;
const IDC_BTN_TOGGLE: usize = 2008;
const IDC_BTN_DELETE: usize = 2009;
const IDC_BTN_OPEN_DIR: usize = 2010;
const IDC_STATUS_LABEL: usize = 2011;

const CATEGORIES: &[&str] = &["企业词库", "部门词库", "个人词库", "通用词库"];
const WEIGHT_OPTIONS: &[(&str, f32)] = &[
    ("2.5（推荐 · 企业词优先）", 2.5),
    ("4.0（高优 · 强置顶）", 4.0),
    ("1.5（温和加权）", 1.5),
    ("1.0（标准权重）", 1.0),
];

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

struct SettingsWinState {
    base_dict_entries: usize,
    char_pinyin: Arc<HashMap<char, String>>,
    config_path: PathBuf,
    dicts_dir: PathBuf,
    config: LutraConfig,
    on_changed: ConfigChangedCallback,
    font_regular: HFONT,
    font_bold: HFONT,
    hotkey_combo: HWND,
    summary_label: HWND,
    dict_list: HWND,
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
        let class_name = w!("LutraSettingsWindowClass");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(settings_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH(GetStockObject(WHITE_BRUSH).0),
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

        let init_w = 600;
        let init_h = 560;
        let x = wa.left + ((wa.right - wa.left) - init_w) / 2;
        let y = wa.top + ((wa.bottom - wa.top) - init_h) / 2;

        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("小水獭输入法 Lutra · 设置"),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            x.max(wa.left + 20),
            y.max(wa.top + 20),
            init_w,
            init_h,
            None,
            None,
            hinstance,
            None,
        ) else {
            return;
        };

        if let Ok(mut slot) = active_slot().lock() {
            slot.hwnd = Some(hwnd.0 as isize);
        }

        let dpi = GetDpiForWindow(hwnd);
        let scale = if dpi >= 96 {
            (dpi as f32 / 96.0).clamp(1.0, 2.5)
        } else {
            1.0
        };

        let win_w = sx(600, scale);
        let win_h = sx(565, scale);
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

        let font_regular = make_font(sx(14, scale), false);
        let font_bold = make_font(sx(15, scale), true);
        let font_small = make_font(sx(12, scale), false);

        let pad = sx(20, scale);
        let content_w = sx(544, scale);
        let mut cur_y = sx(16, scale);

        // --- Section 1: 快捷键设置 ---
        let sec1 = create_static(hwnd, hinstance, "一、快捷键设置（中/英文切换）", pad, cur_y, content_w, sx(22, scale), 0);
        set_ctrl_font(sec1, font_bold);
        cur_y += sx(28, scale);

        let hk_lbl = create_static(hwnd, hinstance, "切换快捷键：", pad, cur_y + sx(4, scale), sx(96, scale), sx(22, scale), 0);
        set_ctrl_font(hk_lbl, font_regular);

        let hotkey_combo = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("COMBOBOX"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            pad + sx(100, scale),
            cur_y,
            sx(260, scale),
            sx(220, scale),
            hwnd,
            HMENU(IDC_HOTKEY_COMBO as *mut c_void),
            hinstance,
            None,
        )
        .unwrap_or_default();
        set_ctrl_font(hotkey_combo, font_regular);

        let mut selected_hk_idx = 0usize;
        for (idx, hk) in ToggleHotkey::ALL.iter().enumerate() {
            let w_label = to_wide(hk.display_label());
            let _ = SendMessageW(
                hotkey_combo,
                CB_ADDSTRING,
                WPARAM(0),
                LPARAM(w_label.as_ptr() as isize),
            );
            if *hk == config.toggle_hotkey {
                selected_hk_idx = idx;
            }
        }
        let _ = SendMessageW(hotkey_combo, CB_SETCURSEL, WPARAM(selected_hk_idx), LPARAM(0));
        cur_y += sx(32, scale);

        let hk_hint = create_static(
            hwnd,
            hinstance,
            "说明：单按 Shift/Ctrl 在松开时切换（输入中轻按直接上屏原字母）；Ctrl+Space 组合键将直接拦截，不漏给底层输入法。",
            pad,
            cur_y,
            content_w,
            sx(34, scale),
            0,
        );
        set_ctrl_font(hk_hint, font_small);
        cur_y += sx(42, scale);

        // --- Section 2: 输入方案（预留双拼/五笔） ---
        let sec2 = create_static(hwnd, hinstance, "二、输入方案", pad, cur_y, content_w, sx(22, scale), 0);
        set_ctrl_font(sec2, font_bold);
        cur_y += sx(26, scale);

        let scheme_lbl = create_static(
            hwnd,
            hinstance,
            "当前方案：全拼（小鹤/微软/自然码双拼 与 五笔 86/98 将在下一阶段接入，配置结构已预留）",
            pad,
            cur_y,
            content_w,
            sx(22, scale),
            0,
        );
        set_ctrl_font(scheme_lbl, font_regular);
        cur_y += sx(32, scale);

        // --- Section 3: 词库管理 ---
        let sec3 = create_static(
            hwnd,
            hinstance,
            "三、词库管理（支持泰康词库、部门词库导入与即时开关）",
            pad,
            cur_y,
            content_w,
            sx(22, scale),
            0,
        );
        set_ctrl_font(sec3, font_bold);
        cur_y += sx(26, scale);

        let summary_label = create_static(
            hwnd,
            hinstance,
            "",
            pad,
            cur_y,
            content_w,
            sx(20, scale),
            IDC_DICT_SUMMARY,
        );
        set_ctrl_font(summary_label, font_small);
        cur_y += sx(24, scale);

        let dict_list = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            w!("LISTBOX"),
            PCWSTR::null(),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_VSCROLL
                | WS_BORDER
                | WINDOW_STYLE(LBS_NOTIFY as u32),
            pad,
            cur_y,
            content_w,
            sx(150, scale),
            hwnd,
            HMENU(IDC_DICT_LIST as *mut c_void),
            hinstance,
            None,
        )
        .unwrap_or_default();
        set_ctrl_font(dict_list, font_regular);
        cur_y += sx(158, scale);

        // Import options row: Name (optional), Category, Weight
        let name_lbl = create_static(hwnd, hinstance, "名称：", pad, cur_y + sx(4, scale), sx(42, scale), sx(22, scale), 0);
        set_ctrl_font(name_lbl, font_regular);
        let name_edit = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            w!("EDIT"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            pad + sx(44, scale),
            cur_y,
            sx(130, scale),
            sx(25, scale),
            hwnd,
            HMENU(IDC_NAME_EDIT as *mut c_void),
            hinstance,
            None,
        )
        .unwrap_or_default();
        set_ctrl_font(name_edit, font_regular);

        let cat_lbl = create_static(hwnd, hinstance, "分类：", pad + sx(184, scale), cur_y + sx(4, scale), sx(42, scale), sx(22, scale), 0);
        set_ctrl_font(cat_lbl, font_regular);
        let cat_combo = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("COMBOBOX"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            pad + sx(228, scale),
            cur_y,
            sx(108, scale),
            sx(160, scale),
            hwnd,
            HMENU(IDC_CAT_COMBO as *mut c_void),
            hinstance,
            None,
        )
        .unwrap_or_default();
        set_ctrl_font(cat_combo, font_regular);
        for cat in CATEGORIES {
            let w_cat = to_wide(cat);
            let _ = SendMessageW(cat_combo, CB_ADDSTRING, WPARAM(0), LPARAM(w_cat.as_ptr() as isize));
        }
        let _ = SendMessageW(cat_combo, CB_SETCURSEL, WPARAM(0), LPARAM(0));

        let wt_lbl = create_static(hwnd, hinstance, "权重：", pad + sx(346, scale), cur_y + sx(4, scale), sx(42, scale), sx(22, scale), 0);
        set_ctrl_font(wt_lbl, font_regular);
        let weight_combo = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("COMBOBOX"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            pad + sx(390, scale),
            cur_y,
            sx(154, scale),
            sx(160, scale),
            hwnd,
            HMENU(IDC_WEIGHT_COMBO as *mut c_void),
            hinstance,
            None,
        )
        .unwrap_or_default();
        set_ctrl_font(weight_combo, font_regular);
        for (label, _) in WEIGHT_OPTIONS {
            let w_opt = to_wide(label);
            let _ = SendMessageW(weight_combo, CB_ADDSTRING, WPARAM(0), LPARAM(w_opt.as_ptr() as isize));
        }
        let _ = SendMessageW(weight_combo, CB_SETCURSEL, WPARAM(0), LPARAM(0));
        cur_y += sx(36, scale);

        // Action buttons row
        let btn_h = sx(30, scale);
        let b1 = create_button(hwnd, hinstance, "导入词库…", pad, cur_y, sx(118, scale), btn_h, IDC_BTN_IMPORT);
        let b2 = create_button(hwnd, hinstance, "启用 / 停用", pad + sx(128, scale), cur_y, sx(118, scale), btn_h, IDC_BTN_TOGGLE);
        let b3 = create_button(hwnd, hinstance, "删除词库", pad + sx(256, scale), cur_y, sx(104, scale), btn_h, IDC_BTN_DELETE);
        let b4 = create_button(hwnd, hinstance, "打开词库目录", pad + sx(370, scale), cur_y, sx(126, scale), btn_h, IDC_BTN_OPEN_DIR);
        for b in [b1, b2, b3, b4] {
            set_ctrl_font(b, font_regular);
        }
        cur_y += sx(40, scale);

        let status_label = create_static(
            hwnd,
            hinstance,
            "支持格式：TSV、纯汉字词表(.txt，自动注音)、Rime(.dict.yaml) 与 .ltrd；名称留空则默认取文件名。双击列表项可快速开关。",
            pad,
            cur_y,
            content_w,
            sx(34, scale),
            IDC_STATUS_LABEL,
        );
        set_ctrl_font(status_label, font_small);

        SETTINGS_STATE.with(|cell| {
            *cell.borrow_mut() = Some(SettingsWinState {
                base_dict_entries,
                char_pinyin,
                config_path,
                dicts_dir,
                config,
                on_changed,
                font_regular,
                font_bold,
                hotkey_combo,
                summary_label,
                dict_list,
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

        let _ = DeleteObject(font_small);
        SETTINGS_STATE.with(|cell| {
            if let Some(st) = cell.borrow_mut().take() {
                let _ = DeleteObject(st.font_regular);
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

unsafe fn create_button(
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
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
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

unsafe fn set_status_text(text: &str) {
    SETTINGS_STATE.with(|cell| {
        if let Some(st) = cell.borrow().as_ref() {
            let wt = to_wide(text);
            let _ = SetWindowTextW(st.status_label, PCWSTR(wt.as_ptr()));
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
            let status_tag = if pack.enabled { "[已启用]" } else { "[已停用]" };
            let src_tag = match pack.source {
                lutra_core::DictPackSource::LocalImport => "本地",
                lutra_core::DictPackSource::ManagedSync => "推送",
            };
            let line = format!(
                "{status_tag} {}  |  {}  |  {} 词  |  权重 {:.1}  |  v{} ({})",
                pack.name, pack.category, pack.entry_count, pack.weight, pack.version, src_tag
            );
            let w_line = to_wide(&line);
            let _ = SendMessageW(
                st.dict_list,
                LB_ADDSTRING,
                WPARAM(0),
                LPARAM(w_line.as_ptr() as isize),
            );
        }

        if prev_sel >= 0 && (prev_sel as usize) < st.config.dictionaries.len() {
            let _ = SendMessageW(st.dict_list, LB_SETCURSEL, WPARAM(prev_sel as usize), LPARAM(0));
        } else if !st.config.dictionaries.is_empty() {
            let _ = SendMessageW(st.dict_list, LB_SETCURSEL, WPARAM(0), LPARAM(0));
        }

        let summary = format!(
            "基础离线词库：{} 条  |  已启用扩展词库：{} 个（+{} 条）",
            st.base_dict_entries, enabled_packs, enabled_entries
        );
        let w_sum = to_wide(&summary);
        let _ = SetWindowTextW(st.summary_label, PCWSTR(w_sum.as_ptr()));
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

unsafe fn handle_hotkey_changed() {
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
            return Some(format!("保存配置失败: {err}"));
        }
        (st.on_changed)();
        Some(format!("已更新中/英文切换快捷键：{}（已立即生效）", next_hk.display_label()))
    });
    if let Some(msg) = changed_label {
        set_status_text(&msg);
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
            set_status_text(&format!(
                "已导入「{}」（{}，{} 词，已自动启用并热加载生效）",
                meta.name, meta.category, meta.entry_count
            ));
        }
        Err(err) => {
            let msg = to_wide(&format!("词库导入失败：\n{err}"));
            let cap = to_wide("小水獭输入法 · 导入失败");
            let _ = MessageBoxW(hwnd, PCWSTR(msg.as_ptr()), PCWSTR(cap.as_ptr()), MB_OK | MB_ICONERROR);
            set_status_text(&format!("导入失败: {err}"));
        }
    }
}

unsafe fn handle_toggle_selected_dict() {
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
            return Some(format!("保存配置失败: {err}"));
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
        set_status_text(&msg);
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
        set_status_text("请先在列表中选中要删除的词库");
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
            return Some(format!("保存配置失败: {err}"));
        }
        (st.on_changed)();
        Some(format!("已删除词库「{name}」"))
    });
    refresh_dict_list_ui();
    if let Some(msg) = feedback {
        set_status_text(&msg);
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
        WM_COMMAND => {
            let ctrl_id = (wparam.0 & 0xFFFF) as usize;
            let notify = ((wparam.0 >> 16) & 0xFFFF) as u32;
            match ctrl_id {
                IDC_HOTKEY_COMBO if notify == CBN_SELCHANGE => handle_hotkey_changed(),
                IDC_DICT_LIST if notify == LBN_DBLCLK => handle_toggle_selected_dict(),
                IDC_BTN_IMPORT => handle_import_clicked(hwnd),
                IDC_BTN_TOGGLE => handle_toggle_selected_dict(),
                IDC_BTN_DELETE => handle_delete_selected_dict(hwnd),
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
