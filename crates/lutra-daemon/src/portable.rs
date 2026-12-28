//! Zero-admin, registry-free portable preview mode (`lutra-daemon --portable`).
//!
//! Uses a user-mode low-level keyboard hook (`WH_KEYBOARD_LL`) combined with
//! `SendInput(KEYEVENTF_UNICODE)` and the existing non-activating candidate window.
//!
//! Why this exists:
//! - Windows TSF registration writes to `HKLM\SOFTWARE\Microsoft\CTF\TIP` and
//!   requires Administrator privileges.
//! - In locked-down financial environments where users have no admin rights,
//!   `--portable` allows immediate hands-on feasibility testing in Notepad,
//!   browsers, and standard office apps with zero installation.
//!
//! Controls:
//! - Tap Left/Right Shift (without pressing other keys): toggle Chinese / English
//! - Standard typing (`a-z`, `1-5`, Space, `-`/`=`, Backspace, Enter, Esc)
//! - `Ctrl+C` in console (or close console window): cleanly unhook & exit

use std::cell::RefCell;

use lutra_core::LutraEngine;
use lutra_protocol::{CaretRect, Modifiers};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardState, SendInput, ToUnicode, INPUT, INPUT_0, INPUT_KEYBOARD,
    KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CONTROL, VK_LSHIFT, VK_MENU,
    VK_RSHIFT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetGUIThreadInfo, GetMessageW,
    GetWindowRect, GetWindowThreadProcessId, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, GUITHREADINFO, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
    WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::candidate_window::CandidateWindowHandle;
use crate::pipe_server::load_daemon_engine;

/// Signature tag placed in `dwExtraInfo` on every `SendInput` call so our own
/// injected Unicode characters are never re-intercepted by the hook.
const LUTRA_INJECTED_TAG: usize = 0x4C54_5241; // "LTRA"

struct PortableState {
    engine: LutraEngine,
    ui: CandidateWindowHandle,
    /// Tracks whether Shift was pressed alone (for Shift-tap CN/EN toggle).
    shift_solo_pending: bool,
    last_foreground: isize,
}

thread_local! {
    static PORTABLE_STATE: RefCell<Option<PortableState>> = const { RefCell::new(None) };
    static HOOK_HANDLE: RefCell<Option<HHOOK>> = const { RefCell::new(None) };
}

pub fn run_portable(ui: CandidateWindowHandle) -> Result<(), String> {
    let engine = load_daemon_engine();
    println!("============================================================");
    println!("  小水獭输入法 (Lutra) — 免管理员绿色体验模式 (--portable)");
    println!("  已加载离线词库: {} 条", engine.dict_entry_count());
    println!("  当前模式: 中文拼音  |  轻按 Shift 切换中/英文");
    println!("  直接切到记事本 / 浏览器 / 聊天框打字即可体验；关闭本窗口退出。");
    println!("============================================================");

    PORTABLE_STATE.with(|cell| {
        *cell.borrow_mut() = Some(PortableState {
            engine,
            ui,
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
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnhookWindowsHookEx(hook);
    }

    Ok(())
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

        // Track tap-Shift for CN/EN mode toggle.
        if is_shift {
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
                        st.ui.hide();
                        println!(
                            "[Lutra] 切换为: {}",
                            if next_mode { "中文拼音" } else { "英文直通" }
                        );
                    }
                }
                _ => {}
            }
            return false;
        }

        // Any other key cancels pending solo Shift tap.
        st.shift_solo_pending = false;

        if msg != WM_KEYDOWN && msg != WM_SYSKEYDOWN {
            return false;
        }

        let modifiers = current_modifiers();
        let ascii_char = vk_to_ascii(vk, kb.scanCode);

        if !st.engine.test_key(vk, ascii_char, modifiers) {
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

unsafe fn vk_to_ascii(vk_code: u16, scan_code: u32) -> Option<char> {
    let mut key_state = [0u8; 256];
    if GetKeyboardState(&mut key_state).is_err() {
        return None;
    }
    // Reflect live async Shift state because GetKeyboardState inside LL hooks can lag.
    if (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 {
        key_state[VK_SHIFT.0 as usize] = 0x80;
    } else {
        key_state[VK_SHIFT.0 as usize] = 0x00;
    }
    let mut out_utf16 = [0u16; 4];
    let written = ToUnicode(vk_code as u32, scan_code, Some(&key_state), &mut out_utf16, 0);
    if written == 1 {
        char::from_u32(out_utf16[0] as u32).filter(|c| c.is_ascii())
    } else {
        None
    }
}

/// Best-effort caret lookup for the foreground window without TSF injection.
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

    // Fallback for apps (Chrome / Electron) that do not expose Win32 carets:
    // anchor near the lower-center of the active foreground window.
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

/// Inject UTF-16 Unicode text directly into the focused window.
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
