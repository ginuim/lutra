//! Zero-admin, registry-free portable preview mode (`lutra-daemon --portable`).
//!
//! Uses a user-mode low-level keyboard hook (`WH_KEYBOARD_LL`) combined with
//! `SendInput(KEYEVENTF_UNICODE)`, the compact/expandable candidate popup,
//! persistent user frequency learning (`%APPDATA%\Lutra\user_dict.ltru`), and
//! the floating draggable brand status bar (`[otter] 小水獭 | 中/En | ×`).
//!
//! Controls:
//! - Click `中`/`En` pill on status bar or candidate popup to toggle CN/EN
//! - Click `▾`/`▴` (or press `Tab`) while composing to expand/collapse 4×5 grid
//! - Click any candidate directly (or press `1-5` / `Space`) to commit
//! - Click `‹`/`›` (or press `-`/`=`) to paginate
//! - Solo `Shift` tap toggle is OFF by default (pass `--shift-toggle` to enable)

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use lutra_core::LutraEngine;
use lutra_protocol::{CaretRect, Modifiers};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, SendInput, ToUnicode, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CAPITAL, VK_CONTROL, VK_LSHIFT, VK_LWIN,
    VK_MENU, VK_NUMLOCK, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetGUIThreadInfo, GetMessageW,
    GetWindowRect, GetWindowThreadProcessId, PostThreadMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, GUITHREADINFO, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    MSG, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::candidate_window::{load_floating_bar_pref, CandidateWindowHandle, UiAction};
use crate::pipe_server::load_daemon_engine;

/// Signature tag placed in `dwExtraInfo` on every `SendInput` call so our own
/// injected Unicode characters are never re-intercepted by the hook.
const LUTRA_INJECTED_TAG: usize = 0x4C54_5241; // "LTRA"

const WM_PORTABLE_ACTION: u32 = WM_APP + 10;

struct PortableState {
    engine: LutraEngine,
    ui: CandidateWindowHandle,
    shift_toggle_enabled: bool,
    shift_solo_pending: bool,
    last_foreground: isize,
}

thread_local! {
    static PORTABLE_STATE: RefCell<Option<PortableState>> = const { RefCell::new(None) };
    static HOOK_HANDLE: RefCell<Option<HHOOK>> = const { RefCell::new(None) };
}

pub fn run_portable(ui: CandidateWindowHandle) -> Result<(), String> {
    let shift_toggle_enabled = std::env::args().any(|a| a == "--shift-toggle");
    let show_floating_bar = if std::env::args().any(|a| a == "--float-bar") {
        true
    } else if std::env::args().any(|a| a == "--tray" || a == "--minimized") {
        false
    } else {
        load_floating_bar_pref()
    };
    let engine = load_daemon_engine();

    println!("============================================================");
    println!("  小水獭输入法 (Lutra) — 免管理员绿色体验模式 (--portable)");
    println!(
        "  已加载离线词库: {} 条  |  已学习用户词: {} 条",
        engine.dict_entry_count(),
        engine.user_dict_entry_count()
    );
    println!("  任务栏托盘: 左键切换中/英 · 双击或右键可显示/收起悬浮状态条");
    println!("  展开选词: 点击候选栏上的 [▾/▴] 或按 Tab；支持直接鼠标点击选词");
    if shift_toggle_enabled {
        println!("  已启用 --shift-toggle (轻按 Shift 也可切换)");
    } else {
        println!("  默认不拦截 Shift 键，避免与微信输入法等其它输入法冲突");
    }
    println!("  在托盘右键「退出小水獭」或关闭本控制台窗口即可干净退出。");
    println!("============================================================");

    let hook_thread_id = unsafe { GetCurrentThreadId() };
    let action_queue: Arc<Mutex<VecDeque<UiAction>>> = Arc::new(Mutex::new(VecDeque::new()));
    let q_tx = Arc::clone(&action_queue);

    let on_action = Arc::new(move |action: UiAction| {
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
    ui.enable_status_bar(on_action, show_floating_bar);

    PORTABLE_STATE.with(|cell| {
        *cell.borrow_mut() = Some(PortableState {
            engine,
            ui,
            shift_toggle_enabled,
            shift_solo_pending: false,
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
                        send_unicode_text(&commit);
                    }
                }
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
    let is_shift = vk == VK_SHIFT.0 || vk == VK_LSHIFT.0 || vk == VK_RSHIFT.0;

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
        }

        // Only handle solo-Shift tap if explicitly opted in via --shift-toggle.
        if is_shift {
            if st.shift_toggle_enabled {
                match msg {
                    WM_KEYDOWN | WM_SYSKEYDOWN => {
                        if !st.engine.is_composing() {
                            st.shift_solo_pending = true;
                        }
                    }
                    WM_KEYUP | WM_SYSKEYUP => {
                        if st.shift_solo_pending {
                            st.shift_solo_pending = false;
                            let next_mode = !st.engine.is_chinese_mode();
                            st.engine.set_chinese_mode(next_mode);
                            st.ui.set_chinese_mode(next_mode);
                            if !next_mode {
                                st.ui.hide();
                            }
                        }
                    }
                    _ => {}
                }
            }
            return false;
        }

        st.shift_solo_pending = false;

        if msg != WM_KEYDOWN && msg != WM_SYSKEYDOWN {
            return false;
        }

        let modifiers = current_modifiers();
        if modifiers.ctrl || modifiers.alt || is_win_down() {
            return false;
        }

        let ascii_char = vk_to_ascii(vk, kb.scanCode);

        // Stay inside Lutra in English mode: swallow printable ASCII keys and inject
        // them directly via KEYEVENTF_UNICODE so whichever Windows IME is active
        // underneath (e.g. WeType / Microsoft Pinyin) never intercepts them.
        if !st.engine.is_chinese_mode() {
            if let Some(ch) = ascii_char.filter(|c| c.is_ascii_graphic()) {
                let mut utf8 = [0u8; 4];
                send_unicode_text(ch.encode_utf8(&mut utf8));
                return true;
            }
            return false;
        }

        if !st.engine.test_key(vk, ascii_char, modifiers) {
            // Also keep uppercase English letters (Shift / Caps Lock) inside Lutra
            // when not composing so the underlying IME cannot hijack them.
            if !st.engine.is_composing() {
                if let Some(ch) = ascii_char.filter(|c| c.is_ascii_alphabetic()) {
                    let mut utf8 = [0u8; 4];
                    send_unicode_text(ch.encode_utf8(&mut utf8));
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
            send_unicode_text(&commit);
        }

        true
    });

    if swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(None, code, wparam, lparam)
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

unsafe fn query_foreground_caret(fg: HWND) -> Option<CaretRect> {
    if fg.0.is_null() {
        return None;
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
