//! Lightweight line-based stdio bridge for the native macOS AppKit preview app.
//!
//! Zero extra dependencies and zero network usage: communicates over stdin/stdout
//! using tab-separated lines with simple backslash escaping.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use lutra_core::{export_dict_templates, LutraConfig, LutraEngine, ToggleHotkey};
use lutra_protocol::{CandidateState, Modifiers};

use crate::ui_render::Canvas;

pub fn run_stdio_bridge() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let explicit_dict = args
        .windows(2)
        .find(|w| w[0] == "--dict")
        .map(|w| PathBuf::from(&w[1]));

    let config_path = LutraConfig::default_config_path();
    let dicts_dir = LutraConfig::default_dicts_dir();
    let mut config = LutraConfig::load_or_default(&config_path);

    let mut engine = load_engine(explicit_dict.as_deref());
    for warn in engine.reload_overlays(&config, &dicts_dir) {
        eprintln!("[Lutra] {warn}");
    }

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
        let cmd = trimmed
            .split(|c| c == ' ' || c == '\t')
            .next()
            .unwrap_or("");
        match cmd {
            "QUIT" => break,
            "GET_CONFIG" => {
                write_config(&mut out, &engine, &config, &dicts_dir)?;
            }
            "SET_HOTKEY" => {
                let parts: Vec<&str> = trimmed.split('\t').collect();
                let hk_id = parts
                    .get(1)
                    .copied()
                    .or_else(|| trimmed.split_whitespace().nth(1))
                    .unwrap_or("");
                if let Some(hk) = ToggleHotkey::from_id(hk_id) {
                    config.toggle_hotkey = hk;
                    match config.save_to_file(&config_path) {
                        Ok(()) => write_config(&mut out, &engine, &config, &dicts_dir)?,
                        Err(err) => {
                            writeln!(out, "ERR\t{}", escape_field(&err.to_string()))?;
                            out.flush()?;
                        }
                    }
                } else {
                    writeln!(out, "ERR\tinvalid_hotkey")?;
                    out.flush()?;
                }
            }
            "IMPORT_DICT" => {
                // IMPORT_DICT\t<escaped_path>\t<escaped_name>\t<escaped_category>\t<weight>
                let parts: Vec<&str> = trimmed.split('\t').collect();
                let raw_path = parts.get(1).map(|s| unescape_field(s)).unwrap_or_default();
                let raw_name = parts.get(2).map(|s| unescape_field(s)).unwrap_or_default();
                let raw_cat = parts.get(3).map(|s| unescape_field(s)).unwrap_or_default();
                let weight: f32 = parts
                    .get(4)
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(2.5);
                let src_path = PathBuf::from(&raw_path);
                let name_opt = if raw_name.trim().is_empty() {
                    None
                } else {
                    Some(raw_name.as_str())
                };
                let cat_opt = if raw_cat.trim().is_empty() {
                    None
                } else {
                    Some(raw_cat.as_str())
                };
                match config.import_dict_pack(
                    &src_path,
                    &dicts_dir,
                    engine.dictionary(),
                    name_opt,
                    cat_opt,
                    weight,
                ) {
                    Ok(_meta) => {
                        if let Err(err) = config.save_to_file(&config_path) {
                            writeln!(out, "ERR\t{}", escape_field(&err.to_string()))?;
                            out.flush()?;
                        } else {
                            let _ = engine.reload_overlays(&config, &dicts_dir);
                            write_config(&mut out, &engine, &config, &dicts_dir)?;
                        }
                    }
                    Err(err) => {
                        writeln!(out, "ERR\t{}", escape_field(&err.to_string()))?;
                        out.flush()?;
                    }
                }
            }
            "TOGGLE_DICT" => {
                // TOGGLE_DICT\t<id>\t<0|1>
                let parts: Vec<&str> = trimmed.split('\t').collect();
                let id = parts.get(1).map(|s| unescape_field(s)).unwrap_or_default();
                let enabled = parts.get(2).map(|s| *s == "1" || *s == "true").unwrap_or(true);
                if config.set_dict_enabled(&id, enabled) {
                    if let Err(err) = config.save_to_file(&config_path) {
                        writeln!(out, "ERR\t{}", escape_field(&err.to_string()))?;
                        out.flush()?;
                    } else {
                        let _ = engine.reload_overlays(&config, &dicts_dir);
                        write_config(&mut out, &engine, &config, &dicts_dir)?;
                    }
                } else {
                    writeln!(out, "ERR\tdict_not_found")?;
                    out.flush()?;
                }
            }
            "REMOVE_DICT" => {
                // REMOVE_DICT\t<id>
                let parts: Vec<&str> = trimmed.split('\t').collect();
                let id = parts.get(1).map(|s| unescape_field(s)).unwrap_or_default();
                if config.remove_dict_pack(&id, &dicts_dir) {
                    if let Err(err) = config.save_to_file(&config_path) {
                        writeln!(out, "ERR\t{}", escape_field(&err.to_string()))?;
                        out.flush()?;
                    } else {
                        let _ = engine.reload_overlays(&config, &dicts_dir);
                        write_config(&mut out, &engine, &config, &dicts_dir)?;
                    }
                } else {
                    writeln!(out, "ERR\tdict_not_found")?;
                    out.flush()?;
                }
            }
            "EXPORT_TEMPLATES" => {
                let tpl_dir = dicts_dir.join("templates");
                match export_dict_templates(&tpl_dir) {
                    Ok(dir) => {
                        writeln!(out, "EXPORTED\t{}", escape_field(&dir.to_string_lossy()))?;
                        out.flush()?;
                    }
                    Err(err) => {
                        writeln!(out, "ERR\t{}", escape_field(&err.to_string()))?;
                        out.flush()?;
                    }
                }
            }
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
                let parts: Vec<&str> = trimmed.split(' ').collect();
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
                let parts: Vec<&str> = trimmed.split(' ').collect();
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

fn write_config(
    out: &mut impl Write,
    engine: &LutraEngine,
    config: &LutraConfig,
    dicts_dir: &std::path::Path,
) -> io::Result<()> {
    let _ = std::fs::create_dir_all(dicts_dir);
    let json = config.to_json_compact();
    writeln!(
        out,
        "CONFIG\t{}\t{}\t{}\t{}\t{}",
        engine.base_dict_entry_count(),
        engine.active_overlay_count(),
        engine.dict_entry_count(),
        escape_field(&dicts_dir.to_string_lossy()),
        escape_field(&json),
    )?;
    out.flush()
}

fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut esc = false;
    for ch in s.chars() {
        if esc {
            match ch {
                't' => out.push('\t'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                '\\' => out.push('\\'),
                other => out.push(other),
            }
            esc = false;
        } else if ch == '\\' {
            esc = true;
        } else {
            out.push(ch);
        }
    }
    out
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
