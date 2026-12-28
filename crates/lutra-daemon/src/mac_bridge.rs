//! Lightweight line-based stdio bridge for the native macOS AppKit preview app.
//!
//! Zero extra dependencies and zero network usage: communicates over stdin/stdout
//! using tab-separated lines with simple backslash escaping.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use lutra_core::LutraEngine;
use lutra_protocol::{CandidateState, Modifiers};

use crate::ui_render::Canvas;

pub fn run_stdio_bridge() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let explicit_dict = args
        .windows(2)
        .find(|w| w[0] == "--dict")
        .map(|w| PathBuf::from(&w[1]));

    let mut engine = load_engine(explicit_dict.as_deref());
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    writeln!(out, "READY\t{}", engine.dict_entry_count())?;
    out.flush()?;

    let stdin = io::stdin();
    for line_res in stdin.lock().lines() {
        let line = line_res?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split(' ').collect();
        match parts[0] {
            "QUIT" => break,
            "OTTER_RGBA" => {
                // Output 64x64 straight-ish premultiplied BGRA bytes as hex for exact mascot parity.
                let size = 64i32;
                let mut buf = vec![0u8; (size * size * 4) as usize];
                let mut canvas = Canvas::new(size, size, &mut buf);
                canvas.draw_tada_otter_badge(32.0, 32.0, 30.0);
                // Convert premultiplied BGRA -> straight RGBA hex
                let mut hex = String::with_capacity(buf.len() * 2);
                const HEX: &[u8; 16] = b"0123456789abcdef";
                for px in buf.chunks_exact(4) {
                    let b = px[0];
                    let g = px[1];
                    let r = px[2];
                    let a = px[3];
                    for byte in [r, g, b, a] {
                        hex.push(HEX[(byte >> 4) as usize] as char);
                        hex.push(HEX[(byte & 0x0F) as usize] as char);
                    }
                }
                writeln!(out, "OTTER\t{size}\t{hex}")?;
                out.flush()?;
            }
            "KEY" => {
                // KEY <vk_code> <ascii_u8_or_0> <shift> <ctrl> <alt>
                let vk: u16 = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
                let ascii_u8: u8 = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
                let shift = parts.get(3).map(|s| *s == "1").unwrap_or(false);
                let ctrl = parts.get(4).map(|s| *s == "1").unwrap_or(false);
                let alt = parts.get(5).map(|s| *s == "1").unwrap_or(false);
                let ascii_char = if ascii_u8 != 0 && ascii_u8.is_ascii() {
                    Some(ascii_u8 as char)
                } else {
                    None
                };
                let mods = Modifiers { shift, ctrl, alt };
                if !engine.test_key(vk, ascii_char, mods) {
                    write_state(
                        &mut out,
                        false,
                        engine.is_chinese_mode(),
                        None,
                        &CandidateState::default(),
                    )?;
                } else {
                    let outcome = engine.process_key(vk, ascii_char, mods);
                    write_state(
                        &mut out,
                        outcome.handled,
                        engine.is_chinese_mode(),
                        outcome.commit.as_deref(),
                        &outcome.candidate_state,
                    )?;
                }
            }
            "TOGGLE_MODE" => {
                let next = !engine.is_chinese_mode();
                engine.set_chinese_mode(next);
                write_state(&mut out, true, next, None, &CandidateState::default())?;
            }
            "SHIFT_TAP" => {
                let outcome = engine.handle_shift_tap();
                write_state(
                    &mut out,
                    outcome.handled,
                    engine.is_chinese_mode(),
                    outcome.commit.as_deref(),
                    &outcome.candidate_state,
                )?;
            }
            "TOGGLE_EXPAND" => {
                let outcome = engine.toggle_expanded();
                write_state(
                    &mut out,
                    outcome.handled,
                    engine.is_chinese_mode(),
                    outcome.commit.as_deref(),
                    &outcome.candidate_state,
                )?;
            }
            "PREV_PAGE" => {
                let outcome = engine.prev_page_outcome();
                write_state(
                    &mut out,
                    outcome.handled,
                    engine.is_chinese_mode(),
                    outcome.commit.as_deref(),
                    &outcome.candidate_state,
                )?;
            }
            "NEXT_PAGE" => {
                let outcome = engine.next_page_outcome();
                write_state(
                    &mut out,
                    outcome.handled,
                    engine.is_chinese_mode(),
                    outcome.commit.as_deref(),
                    &outcome.candidate_state,
                )?;
            }
            "SELECT" => {
                let idx: usize = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
                let outcome = engine.select_in_page_outcome(idx);
                write_state(
                    &mut out,
                    outcome.handled,
                    engine.is_chinese_mode(),
                    outcome.commit.as_deref(),
                    &outcome.candidate_state,
                )?;
            }
            "RESET" => {
                engine.reset();
                write_state(
                    &mut out,
                    true,
                    engine.is_chinese_mode(),
                    None,
                    &CandidateState::default(),
                )?;
            }
            "BREAK_PHRASE" => {
                engine.break_phrase_chain();
                write_state(
                    &mut out,
                    true,
                    engine.is_chinese_mode(),
                    None,
                    &CandidateState::default(),
                )?;
            }
            _ => {
                writeln!(out, "ERR\tunknown_command")?;
                out.flush()?;
            }
        }
    }

    Ok(())
}

fn write_state(
    out: &mut impl Write,
    handled: bool,
    chinese_mode: bool,
    commit: Option<&str>,
    state: &CandidateState,
) -> io::Result<()> {
    write!(
        out,
        "STATE\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        if handled { 1 } else { 0 },
        if chinese_mode { 1 } else { 0 },
        if state.expanded { 1 } else { 0 },
        state.page,
        if state.has_next_page { 1 } else { 0 },
        state.highlighted_index,
        state.total_candidates,
        escape_field(&state.preedit),
        escape_field(commit.unwrap_or("")),
    )?;
    for item in &state.candidates {
        write!(out, "\t{}", escape_field(&item.text))?;
    }
    writeln!(out)?;
    out.flush()
}

fn escape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out
}

fn load_engine(explicit: Option<&std::path::Path>) -> LutraEngine {
    let mut candidates = Vec::new();
    if let Some(p) = explicit {
        candidates.push(p.to_path_buf());
    }
    if let Ok(env_path) = std::env::var("LUTRA_DICT_PATH") {
        if !env_path.is_empty() {
            candidates.push(PathBuf::from(env_path));
        }
    }
    candidates.push(PathBuf::from("data/lutra.ltrd"));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("lutra.ltrd"));
        }
    }

    let mut engine = None;
    for path in candidates {
        if path.exists() {
            if let Ok(eng) = LutraEngine::from_binary_dict(&path) {
                engine = Some(eng);
                break;
            }
        }
    }
    let mut engine = engine.unwrap_or_else(LutraEngine::new);

    if let Ok(home) = std::env::var("HOME") {
        let user_dict_path = PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Lutra")
            .join("user_dict.ltru");
        let _ = engine.attach_user_dict(user_dict_path);
    }
    engine
}
