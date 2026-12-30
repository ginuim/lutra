//! Zero-admin, registry-free portable preview mode (`lutra-daemon --portable`).
//!
//! Uses a user-mode low-level keyboard hook (`WH_KEYBOARD_LL`) combined with
//! `SendInput(KEYEVENTF_UNICODE)`, the compact/expandable candidate popup,
//! persistent user frequency learning (`%APPDATA%\Lutra\user_dict.ltru`), and
//! the floating draggable brand status bar (`[otter] 小水獭 | 中/En | ×`).
//!
//! Controls:
//! - Tap `Shift` alone: commit raw letters & switch to English when composing, or toggle CN/EN when idle
//!   (enabled by default; pass `--no-shift-toggle` to disable)
//! - Click tray icon (left-click) or `中`/`En` pill to toggle CN/EN
//! - Click `▾`/`▴` (or press `Tab` / `↓`) while composing to expand/collapse 4×5 grid
//! - Click any candidate directly (or press `1-5` on the active row / `Space`) to commit
//! - Click `‹`/`›` (or press `-`/`=`) to paginate

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use lutra_core::{LutraConfig, LutraEngine, ToggleHotkey};
use lutra_protocol::{CaretRect, Modifiers};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::Ime::{ImmGetDefaultIMEWnd, IMC_SETOPENSTATUS};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, SendInput, ToUnicode, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CAPITAL, VK_CONTROL, VK_LCONTROL,
    VK_LSHIFT, VK_LWIN, VK_MENU, VK_NUMLOCK, VK_RCONTROL, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo,
    GetMessageW, GetWindowRect, GetWindowThreadProcessId, IsWindowUnicode, PostMessageW,
    PostThreadMessageW, SendMessageTimeoutW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, GUITHREADINFO, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
    SMTO_ABORTIFHUNG, WH_KEYBOARD_LL, WM_APP, WM_CHAR, WM_IME_CONTROL, WM_KEYDOWN, WM_KEYUP,
    WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::candidate_window::{
    load_floating_bar_pref, CandidateWindowHandle, UiAction, UiActionCallback,
};
use crate::pipe_server::load_daemon_engine;
use crate::settings_window::open_settings_window;

/// Signature tag placed in `dwExtraInfo` on every `SendInput` call so our own
/// injected Unicode characters are never re-intercepted by the hook.
const LUTRA_INJECTED_TAG: usize = 0x4C54_5241; // "LTRA"

const WM_PORTABLE_ACTION: u32 = WM_APP + 10;
const WM_PORTABLE_COMMIT: u32 = WM_APP + 11;
const WM_PORTABLE_CLOSE_IME: u32 = WM_APP + 12;

struct PortableState {
    engine: LutraEngine,
    ui: CandidateWindowHandle,
    char_pinyin: Arc<HashMap<char, String>>,
    on_action: UiActionCallback,
    hook_thread_id: u32,
    pending_commits: VecDeque<(isize, String)>,
    toggle_hotkey: ToggleHotkey,
    no_shift_cli_override: bool,
    solo_mod_pending: Option<u16>,
    last_foreground: isize,
}

thread_local! {
    static PORTABLE_STATE: RefCell<Option<PortableState>> = const { RefCell::new(None) };
    static HOOK_HANDLE: RefCell<Option<HHOOK>> = const { RefCell::new(None) };
}

pub fn run_portable(ui: CandidateWindowHandle) -> Result<(), String> {
    let no_shift_cli_override = std::env::args().any(|a| a == "--no-shift-toggle");
    let show_floating_bar = if std::env::args().any(|a| a == "--float-bar") {
        true
    } else if std::env::args().any(|a| a == "--tray" || a == "--minimized") {
        false
    } else {
        load_floating_bar_pref()
    };
    let config_path = LutraConfig::default_config_path();
    let cfg = LutraConfig::load_or_default(&config_path);
    let toggle_hotkey = if no_shift_cli_override {
        ToggleHotkey::Disabled
    } else {
        cfg.toggle_hotkey
    };
    let engine = load_daemon_engine();
    let char_pinyin = Arc::new(engine.dictionary().char_to_primary_pinyin());

    println!("============================================================");
    println!("  小水獭输入法 (Lutra) — 免管理员绿色体验模式 (--portable)");
    println!(
        "  已加载离线词库: {} 条（含 {} 个扩展词库）  |  已学习用户词: {} 条",
        engine.dict_entry_count(),
        engine.active_overlay_count(),
        engine.user_dict_entry_count()
    );
    println!("  任务栏托盘: 左键切换中/英 · 右键可打开「设置（词库/快捷键）」或显示悬浮条");
    println!("  展开选词: 点击候选栏上的 [▾/▴] 或按 ↓/Tab；支持直接鼠标点击或按当前行 1-5 选词");
    println!("  中/英切换快捷键: {}", toggle_hotkey.display_label());
    println!("  在托盘右键「退出小水獭」或关闭本控制台窗口即可干净退出。");
    println!("============================================================");

    let hook_thread_id = unsafe { GetCurrentThreadId() };
    let action_queue: Arc<Mutex<VecDeque<UiAction>>> = Arc::new(Mutex::new(VecDeque::new()));
    let q_tx = Arc::clone(&action_queue);

    let on_action: UiActionCallback = Arc::new(move |action: UiAction| {
        if let UiAction::Quit = action {
            unsafe {
                let _ = PostThreadMessageW(hook_thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            return;
        }
        if let Ok(mut q) = q_tx.lock() {
            q.push_back(action);
        }
        unsafe {
            let _ = PostThreadMessageW(hook_thread_id, WM_PORTABLE_ACTION, WPARAM(0), LPARAM(0));
        }
    });

    ui.set_chinese_mode(true);
    ui.enable_status_bar(Arc::clone(&on_action), show_floating_bar);

    PORTABLE_STATE.with(|cell| {
        *cell.borrow_mut() = Some(PortableState {
            engine,
            ui,
            char_pinyin,
            on_action,
            hook_thread_id,
            pending_commits: VecDeque::new(),
            toggle_hotkey,
            no_shift_cli_override,
            solo_mod_pending: None,
            last_foreground: 0,
        });
    });

    unsafe {
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), None, 0)
            .map_err(|e| format!("SetWindowsHookExW failed: {e}"))?;

        HOOK_HANDLE.with(|h| {
            *h.borrow_mut() = Some(hook);
        });

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_PORTABLE_ACTION {
                drain_ui_actions(&action_queue);
                continue;
            }
            if msg.message == WM_PORTABLE_COMMIT {
                drain_pending_commits();
                continue;
            }
            if msg.message == WM_PORTABLE_CLOSE_IME {
                let fg = HWND(msg.wParam.0 as *mut std::ffi::c_void);
                close_underlying_ime(fg);
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnhookWindowsHookEx(hook);
    }

    // Ensure user dictionary is flushed and tray icon is removed cleanly on exit.
    PORTABLE_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.engine.flush_user_dict();
            st.ui.shutdown();
        }
    });

    Ok(())
}

fn drain_ui_actions(queue: &Arc<Mutex<VecDeque<UiAction>>>) {
    loop {
        let next = queue.lock().ok().and_then(|mut q| q.pop_front());
        let Some(action) = next else {
            break;
        };
        handle_ui_action(action);
    }
}

fn handle_ui_action(action: UiAction) {
    PORTABLE_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return;
        };
        match action {
            UiAction::ToggleMode => {
                let next_mode = !st.engine.is_chinese_mode();
                st.engine.set_chinese_mode(next_mode);
                st.ui.set_chinese_mode(next_mode);
                if !next_mode {
                    st.ui.hide();
                }
                println!(
                    "[Lutra] 切换为: {}",
                    if next_mode { "中文拼音" } else { "英文模式" }
                );
            }
            UiAction::ToggleExpand => {
                let out = st.engine.toggle_expanded();
                st.ui.update_candidates(out.candidate_state);
            }
            UiAction::PrevPage => {
                let out = st.engine.prev_page_outcome();
                st.ui.update_candidates(out.candidate_state);
            }
            UiAction::NextPage => {
                let out = st.engine.next_page_outcome();
                st.ui.update_candidates(out.candidate_state);
            }
            UiAction::SelectCandidate(idx) => {
                let out = st.engine.select_in_page_outcome(idx);
                st.ui.update_candidates(out.candidate_state);
                if let Some(commit) = out.commit {
                    unsafe {
                        let fg = GetForegroundWindow();
                        deliver_committed_text(fg, &commit);
                    }
                }
            }
            UiAction::OpenSettings => {
                let base_entries = st.engine.base_dict_entry_count();
                let char_map = Arc::clone(&st.char_pinyin);
                let action_cb = Arc::clone(&st.on_action);
                open_settings_window(
                    base_entries,
                    char_map,
                    Arc::new(move || action_cb(UiAction::ConfigUpdated)),
                );
            }
            UiAction::ConfigUpdated => {
                let cfg = LutraConfig::load_or_default(&LutraConfig::default_config_path());
                let dicts_dir = LutraConfig::default_dicts_dir();
                let warns = st.engine.reload_overlays(&cfg, &dicts_dir);
                for w in warns {
                    eprintln!("[Lutra] {w}");
                }
                if !st.no_shift_cli_override {
                    st.toggle_hotkey = cfg.toggle_hotkey;
                }
                st.solo_mod_pending = None;
                println!(
                    "[Lutra] 配置已热加载: 快捷键={} | 扩展词库={} 个 (总词条 {})",
                    st.toggle_hotkey.display_label(),
                    st.engine.active_overlay_count(),
                    st.engine.dict_entry_count()
                );
            }
            UiAction::Quit => {}
        }
    });
}

unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(None, code, wparam, lparam);
    }

    let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);

    // Never intercept our own injected Unicode events or synthetic SendInput traffic.
    if kb.dwExtraInfo == LUTRA_INJECTED_TAG || (kb.flags.0 & LLKHF_INJECTED.0) != 0 {
        return CallNextHookEx(None, code, wparam, lparam);
    }

    let msg = wparam.0 as u32;
    let vk = kb.vkCode as u16;

    let swallow = PORTABLE_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return false;
        };

        // Reset composition if user switched active foreground window.
        let fg = GetForegroundWindow();
        let fg_raw = fg.0 as isize;
        if fg_raw != st.last_foreground {
            st.last_foreground = fg_raw;
            if st.engine.is_composing() {
                st.engine.reset();
                st.ui.hide();
            }
            st.engine.clear_context();
            let _ = PostThreadMessageW(
                st.hook_thread_id,
                WM_PORTABLE_CLOSE_IME,
                WPARAM(fg_raw as usize),
                LPARAM(0),
            );
        }

        // Handle configurable solo modifier tap (Shift / LeftShift / RightShift / Ctrl / LeftCtrl / RightCtrl):
        // - While composing: commit raw ASCII input verbatim and switch to English mode.
        // - While idle: toggle Chinese (`中`) <-> English (`En`).
        if matches_solo_modifier(st.toggle_hotkey, vk) {
            let mods = current_modifiers();
            let other_mod = has_other_modifier_for_solo(st.toggle_hotkey, mods);
            match msg {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    if !other_mod
                        && (st.solo_mod_pending.is_none() || st.solo_mod_pending == Some(vk))
                    {
                        st.solo_mod_pending = Some(vk);
                    } else {
                        st.solo_mod_pending = None;
                    }
                }
                WM_KEYUP | WM_SYSKEYUP => {
                    if st.solo_mod_pending == Some(vk) && !other_mod {
                        st.solo_mod_pending = None;
                        trigger_mode_toggle(st);
                    } else {
                        st.solo_mod_pending = None;
                    }
                }
                _ => {}
            }
            return false;
        }

        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            st.solo_mod_pending = None;
        }

        if msg != WM_KEYDOWN && msg != WM_SYSKEYDOWN {
            return false;
        }

        let modifiers = current_modifiers();

        // Handle chorded Ctrl+Space toggle (swallowed cleanly on KEYDOWN so underlying IME never sees it).
        if st.toggle_hotkey == ToggleHotkey::CtrlSpace
            && vk == VK_SPACE.0
            && modifiers.ctrl
            && !modifiers.alt
            && !modifiers.shift
            && !is_win_down()
        {
            trigger_mode_toggle(st);
            return true;
        }

        if modifiers.ctrl || modifiers.alt || is_win_down() {
            return false;
        }

        let ascii_char = vk_to_ascii(vk, kb.scanCode);

        // Stay inside Lutra in English mode: swallow printable ASCII keys and inject
        // them directly via KEYEVENTF_UNICODE so whichever Windows IME is active
        // underneath (e.g. WeType / Microsoft Pinyin) never intercepts them.
        if !st.engine.is_chinese_mode() {
            if let Some(ch) = ascii_char.filter(|c| c.is_ascii_graphic()) {
                enqueue_commit(st, fg, ch.to_string());
                return true;
            }
            return false;
        }

        if !st.engine.test_key(vk, ascii_char, modifiers) {
            // Non-pinyin key outside composition breaks adjacent Chinese phrase pairing
            // (e.g. Enter / Backspace / Arrows / Space / punctuation).
            if !st.engine.is_composing() {
                st.engine.break_phrase_chain();
                // Also keep uppercase English letters (Shift / Caps Lock) inside Lutra
                // when not composing so the underlying IME cannot hijack them.
                if let Some(ch) = ascii_char.filter(|c| c.is_ascii_alphabetic()) {
                    enqueue_commit(st, fg, ch.to_string());
                    return true;
                }
            }
            return false;
        }

        let out = st.engine.process_key(vk, ascii_char, modifiers);
        if !out.handled {
            return false;
        }

        if let Some(caret) = query_foreground_caret(fg) {
            st.ui.update_caret(caret);
        }
        st.ui.update_candidates(out.candidate_state);

        if let Some(commit) = out.commit {
            enqueue_commit(st, fg, commit);
        }

        true
    });

    if swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(None, code, wparam, lparam)
    }
}

unsafe fn trigger_mode_toggle(st: &mut PortableState) {
    let out = st.engine.handle_shift_tap();
    st.ui.set_chinese_mode(st.engine.is_chinese_mode());
    st.ui.update_candidates(out.candidate_state);
    if let Some(commit) = out.commit {
        let fg = GetForegroundWindow();
        enqueue_commit(st, fg, commit);
    }
}

/// Queue committed text for asynchronous injection right after `ll_keyboard_proc` returns `LRESULT(1)`.
unsafe fn enqueue_commit(st: &mut PortableState, fg: HWND, text: String) {
    if text.is_empty() {
        return;
    }
    st.pending_commits.push_back((fg.0 as isize, text));
    let _ = PostThreadMessageW(st.hook_thread_id, WM_PORTABLE_COMMIT, WPARAM(0), LPARAM(0));
}

unsafe fn drain_pending_commits() {
    loop {
        let next = PORTABLE_STATE.with(|cell| {
            cell.borrow_mut()
                .as_mut()
                .and_then(|st| st.pending_commits.pop_front())
        });
        let Some((fg_raw, text)) = next else {
            break;
        };
        let fg = if fg_raw != 0 {
            HWND(fg_raw as *mut std::ffi::c_void)
        } else {
            GetForegroundWindow()
        };
        deliver_committed_text(fg, &text);
    }
}

/// Resolve the focused child window (`hwndFocus`) of the foreground window's GUI thread.
unsafe fn resolve_focus_hwnd(fg: HWND) -> HWND {
    if fg.0.is_null() {
        return fg;
    }
    let tid = GetWindowThreadProcessId(fg, None);
    if tid != 0 {
        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(tid, &mut gti).is_ok() && !gti.hwndFocus.0.is_null() {
            return gti.hwndFocus;
        }
    }
    fg
}

/// Best-effort close the foreground window's underlying Windows IME (e.g. Microsoft Pinyin /
/// Sogou / WeType) so it stays in alphanumeric mode while Lutra portable is active.
unsafe fn close_underlying_ime(fg: HWND) {
    if fg.0.is_null() {
        return;
    }
    let target = resolve_focus_hwnd(fg);
    let ime_wnd = ImmGetDefaultIMEWnd(target);
    if !ime_wnd.0.is_null() {
        let _ = SendMessageTimeoutW(
            ime_wnd,
            WM_IME_CONTROL,
            WPARAM(IMC_SETOPENSTATUS as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            20,
            None,
        );
    }
}

/// Returns true for CJK/Fullwidth punctuation code points (`U+2014`, `U+3001..=U+3011`,
/// `U+FF01..=U+FFE5`) that active Windows Chinese IMEs commonly intercept and swallow when
/// delivered via `SendInput(KEYEVENTF_UNICODE)` (`VK_PACKET`).
fn contains_ime_swallowed_punct(text: &str) -> bool {
    text.chars().any(|ch| {
        let cp = ch as u32;
        cp == 0x2014 || (0x3001..=0x3011).contains(&cp) || (0xFF01..=0xFFE5).contains(&cp)
    })
}

/// Deliver committed text into the active foreground window.
///
/// - For commits containing CJK/Fullwidth punctuation (`，`, `。`, `？`, `！`, `：`, `；`, `（）`,
///   `【】`, `《》`, `、`, `——`, `￥`, `～`), post `WM_CHAR` directly to `hwndFocus` so the
///   characters bypass `VK_PACKET` and any active underlying Chinese IME (which otherwise swallows
///   fullwidth punctuation in normal dialogs & editors while letting them pass in URL bars).
/// - Falls back to `SendInput(KEYEVENTF_UNICODE)` for Immersive Shell overlays, non-Unicode
///   windows, or if `PostMessageW` is blocked (e.g. UIPI).
unsafe fn deliver_committed_text(fg: HWND, text: &str) {
    if text.is_empty() {
        return;
    }
    if contains_ime_swallowed_punct(text) && !fg.0.is_null() && !is_immersive_shell_overlay(fg) {
        let target = resolve_focus_hwnd(fg);
        if !target.0.is_null() && IsWindowUnicode(target).as_bool() {
            let mut all_ok = true;
            for unit in text.encode_utf16() {
                if PostMessageW(target, WM_CHAR, WPARAM(unit as usize), LPARAM(1)).is_err() {
                    all_ok = false;
                    break;
                }
            }
            if all_ok {
                return;
            }
        }
    }
    send_unicode_text(text);
}

fn matches_solo_modifier(hotkey: ToggleHotkey, vk: u16) -> bool {
    match hotkey {
        ToggleHotkey::Shift => vk == VK_SHIFT.0 || vk == VK_LSHIFT.0 || vk == VK_RSHIFT.0,
        ToggleHotkey::LeftShift => vk == VK_LSHIFT.0,
        ToggleHotkey::RightShift => vk == VK_RSHIFT.0,
        ToggleHotkey::Ctrl => vk == VK_CONTROL.0 || vk == VK_LCONTROL.0 || vk == VK_RCONTROL.0,
        ToggleHotkey::LeftCtrl => vk == VK_LCONTROL.0,
        ToggleHotkey::RightCtrl => vk == VK_RCONTROL.0,
        ToggleHotkey::CtrlSpace | ToggleHotkey::Disabled => false,
    }
}

unsafe fn has_other_modifier_for_solo(hotkey: ToggleHotkey, mods: Modifiers) -> bool {
    match hotkey {
        ToggleHotkey::Shift | ToggleHotkey::LeftShift | ToggleHotkey::RightShift => {
            mods.ctrl || mods.alt || is_win_down()
        }
        ToggleHotkey::Ctrl | ToggleHotkey::LeftCtrl | ToggleHotkey::RightCtrl => {
            mods.shift || mods.alt || is_win_down()
        }
        ToggleHotkey::CtrlSpace | ToggleHotkey::Disabled => true,
    }
}

unsafe fn current_modifiers() -> Modifiers {
    Modifiers {
        shift: (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0,
        ctrl: (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0,
        alt: (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0,
    }
}

unsafe fn is_win_down() -> bool {
    (GetAsyncKeyState(VK_LWIN.0 as i32) as u16 & 0x8000) != 0
        || (GetAsyncKeyState(VK_RWIN.0 as i32) as u16 & 0x8000) != 0
}

unsafe fn vk_to_ascii(vk_code: u16, scan_code: u32) -> Option<char> {
    let mut key_state = [0u8; 256];
    if (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 {
        key_state[VK_SHIFT.0 as usize] = 0x80;
    }
    if (GetKeyState(VK_CAPITAL.0 as i32) as u16 & 0x0001) != 0 {
        key_state[VK_CAPITAL.0 as usize] = 0x01;
    }
    if (GetKeyState(VK_NUMLOCK.0 as i32) as u16 & 0x0001) != 0 {
        key_state[VK_NUMLOCK.0 as usize] = 0x01;
    }
    let mut out_utf16 = [0u16; 4];
    let written = ToUnicode(vk_code as u32, scan_code, Some(&key_state), &mut out_utf16, 0);
    if written == 1 {
        char::from_u32(out_utf16[0] as u32).filter(|c| c.is_ascii())
    } else {
        None
    }
}

/// Detect Windows 10/11 UWP immersive shell overlays (Start Menu / Windows Search)
/// which run in a protected Z-order band (`ZBID_IMMERSIVE_INACTIVEMOBODY`) above
/// regular unsigned `HWND_TOPMOST` desktop windows.
unsafe fn is_immersive_shell_overlay(fg: HWND) -> bool {
    let mut pid = 0u32;
    GetWindowThreadProcessId(fg, Some(&mut pid));
    if pid != 0 {
        if let Ok(proc_handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                proc_handle,
                PROCESS_NAME_FORMAT(0),
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(proc_handle);
            if ok && len > 0 {
                let path = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
                if let Some(exe) = path.rsplit('\\').next() {
                    if matches!(
                        exe,
                        "startmenuexperiencehost.exe"
                            | "searchui.exe"
                            | "searchapp.exe"
                            | "searchhost.exe"
                            | "shellexperiencehost.exe"
                    ) {
                        return true;
                    }
                }
            }
        }
    }
    let mut cls = [0u16; 128];
    let n = GetClassNameW(fg, &mut cls);
    if n > 0 {
        let name = String::from_utf16_lossy(&cls[..n as usize]);
        if name == "Shell_TrayWnd" {
            return true;
        }
    }
    false
}

unsafe fn query_foreground_caret(fg: HWND) -> Option<CaretRect> {
    if fg.0.is_null() {
        return None;
    }

    // For Windows 10/11 Start Menu & Search overlays, regular desktop TOPMOST windows
    // cannot paint over the UWP Shell Z-band without signed uiAccess; dock the popup
    // cleanly right beside the Start Menu edge so candidates stay 100% visible!
    if is_immersive_shell_overlay(fg) {
        let mut win_rc = RECT::default();
        if GetWindowRect(fg, &mut win_rc).is_ok() {
            let monitor = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let wa = if GetMonitorInfoW(monitor, &mut mi).as_bool() {
                mi.rcWork
            } else {
                RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1040,
                }
            };
            let right_space = wa.right - win_rc.right;
            let left_space = win_rc.left - wa.left;
            let top_space = win_rc.top - wa.top;
            let (cx, cy) = if right_space >= 240 {
                (win_rc.right + 12, (win_rc.bottom - 110).clamp(wa.top + 16, wa.bottom - 90))
            } else if left_space >= 240 {
                ((win_rc.left - 320).max(wa.left + 12), (win_rc.bottom - 110).clamp(wa.top + 16, wa.bottom - 90))
            } else if top_space >= 90 {
                ((win_rc.left + 20).clamp(wa.left + 12, wa.right - 260), (win_rc.top - 80).max(wa.top + 8))
            } else {
                (wa.right - 360, wa.bottom - 110)
            };
            return Some(CaretRect {
                left: cx,
                top: cy,
                right: cx + 2,
                bottom: cy + 20,
            });
        }
    }

    let tid = GetWindowThreadProcessId(fg, None);
    if tid != 0 {
        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(tid, &mut gti).is_ok() && !gti.hwndCaret.0.is_null() {
            let mut tl = POINT {
                x: gti.rcCaret.left,
                y: gti.rcCaret.top,
            };
            let mut br = POINT {
                x: gti.rcCaret.right,
                y: gti.rcCaret.bottom,
            };
            if ClientToScreen(gti.hwndCaret, &mut tl).as_bool()
                && ClientToScreen(gti.hwndCaret, &mut br).as_bool()
            {
                let rect = CaretRect {
                    left: tl.x,
                    top: tl.y,
                    right: br.x.max(tl.x + 2),
                    bottom: br.y.max(tl.y + 18),
                };
                if rect.is_valid() {
                    return Some(rect);
                }
            }
        }
    }

    let mut win_rc = RECT::default();
    if GetWindowRect(fg, &mut win_rc).is_ok() {
        let cx = (win_rc.left + win_rc.right) / 2 - 140;
        let cy = (win_rc.bottom - 120).max(win_rc.top + 80);
        return Some(CaretRect {
            left: cx,
            top: cy,
            right: cx + 2,
            bottom: cy + 20,
        });
    }

    None
}

unsafe fn send_unicode_text(text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.is_empty() {
        return;
    }

    let mut inputs = Vec::with_capacity(units.len() * 2);
    for unit in units {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: LUTRA_INJECTED_TAG,
                },
            },
        });
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: LUTRA_INJECTED_TAG,
                },
            },
        });
    }

    let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
}
