//! Windows Named Pipe server accepting connections from `lutra-tsf.dll`
//! running inside arbitrary host processes (including UWP/AppContainer sandboxes).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::thread;

use lutra_core::{LutraConfig, LutraEngine, ToggleHotkey};
use lutra_protocol::{read_frame, write_frame, Request, Response, PIPE_NAME};
use windows::core::{PCWSTR, PSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    FlushFileBuffers, ReadFile, WriteFile, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

use crate::candidate_window::{load_floating_bar_pref, CandidateWindowHandle, UiAction};
use crate::settings_window::open_settings_window;

/// Shared daemon state protected by a mutex (single-instance engine + session table).
struct DaemonState {
    engine: LutraEngine,
    toggle_hotkey: ToggleHotkey,
    active_session: Option<u64>,
    sensitive_sessions: HashMap<u64, bool>,
}

impl DaemonState {
    fn new() -> Self {
        let engine = load_daemon_engine();
        let cfg = LutraConfig::load_or_default(&LutraConfig::default_config_path());
        tracing::info!(
            "Engine ready with {} dictionary entries (hotkey={})",
            engine.dict_entry_count(),
            cfg.toggle_hotkey.as_id()
        );
        Self {
            engine,
            toggle_hotkey: cfg.toggle_hotkey,
            active_session: None,
            sensitive_sessions: HashMap::new(),
        }
    }

    fn reload_config(&mut self) {
        let cfg = LutraConfig::load_or_default(&LutraConfig::default_config_path());
        let dicts_dir = LutraConfig::default_dicts_dir();
        for warn in self.engine.reload_overlays(&cfg, &dicts_dir) {
            tracing::warn!("{warn}");
        }
        self.toggle_hotkey = cfg.toggle_hotkey;
    }
}

pub fn default_user_dict_path() -> Option<std::path::PathBuf> {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            return Some(std::path::PathBuf::from(appdata).join("Lutra").join("user_dict.ltru"));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return Some(dir.join("user_dict.ltru"));
        }
    }
    None
}

pub fn load_daemon_engine() -> LutraEngine {
    let mut engine = load_base_engine();
    if let Some(ud_path) = default_user_dict_path() {
        match engine.attach_user_dict(ud_path.clone()) {
            Ok(n) => {
                tracing::info!("Attached user dictionary {} ({} learned entries)", ud_path.display(), n);
            }
            Err(err) => {
                tracing::warn!("Could not load user dictionary {}: {err}", ud_path.display());
            }
        }
    }
    let cfg = LutraConfig::load_or_default(&LutraConfig::default_config_path());
    let dicts_dir = LutraConfig::default_dicts_dir();
    for warn in engine.reload_overlays(&cfg, &dicts_dir) {
        tracing::warn!("{warn}");
    }
    engine
}

fn load_base_engine() -> LutraEngine {
    let mut candidates = Vec::new();
    if let Ok(env_path) = std::env::var("LUTRA_DICT_PATH") {
        candidates.push(std::path::PathBuf::from(env_path));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("lutra.ltrd"));
            candidates.push(dir.join("data").join("lutra.ltrd"));
        }
    }
    candidates.push(std::path::PathBuf::from("data/lutra.ltrd"));

    for path in candidates {
        if path.exists() {
            match LutraEngine::from_binary_dict(&path) {
                Ok(engine) => {
                    tracing::info!("Loaded external binary dictionary: {}", path.display());
                    return engine;
                }
                Err(err) => {
                    tracing::warn!("Failed to load {}: {err}", path.display());
                }
            }
        }
    }

    tracing::info!("No external lutra.ltrd found; falling back to built-in starter dictionary.");
    LutraEngine::new()
}

struct PipeHandle(HANDLE);

// Safety: Ownership of the Windows Named Pipe kernel HANDLE is transferred exclusively
// to a single worker thread and closed on Drop.
unsafe impl Send for PipeHandle {}

impl Drop for PipeHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = FlushFileBuffers(self.0);
            let _ = DisconnectNamedPipe(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

impl Read for PipeHandle {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut read_bytes = 0u32;
        unsafe {
            ReadFile(self.0, Some(buf), Some(&mut read_bytes), None)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::BrokenPipe, e.to_string()))?;
        }
        Ok(read_bytes as usize)
    }
}

impl Write for PipeHandle {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut written = 0u32;
        unsafe {
            WriteFile(self.0, Some(buf), Some(&mut written), None)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::BrokenPipe, e.to_string()))?;
        }
        Ok(written as usize)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Start the blocking Named Pipe accept loop.
pub fn run_server(ui: CandidateWindowHandle) -> std::io::Result<()> {
    let state = Arc::new(Mutex::new(DaemonState::new()));
    let (base_entries, char_pinyin) = {
        let guard = state.lock().unwrap();
        (
            guard.engine.base_dict_entry_count(),
            Arc::new(guard.engine.dictionary().char_to_primary_pinyin()),
        )
    };

    // Enable taskbar tray icon so TSF mode users can also open Settings & toggle dictionaries.
    let state_for_ui = Arc::clone(&state);
    let ui_for_actions = ui.clone();
    let on_action = Arc::new(move |action: UiAction| match action {
        UiAction::ToggleMode => {
            if let Ok(mut g) = state_for_ui.lock() {
                let next = !g.engine.is_chinese_mode();
                g.engine.set_chinese_mode(next);
                ui_for_actions.set_chinese_mode(next);
                if !next {
                    ui_for_actions.hide();
                }
            }
        }
        UiAction::OpenSettings => {
            let st_reload = Arc::clone(&state_for_ui);
            open_settings_window(
                base_entries,
                Arc::clone(&char_pinyin),
                Arc::new(move || {
                    if let Ok(mut g) = st_reload.lock() {
                        g.reload_config();
                    }
                }),
            );
        }
        UiAction::ConfigUpdated => {
            if let Ok(mut g) = state_for_ui.lock() {
                g.reload_config();
            }
        }
        UiAction::Quit => {
            if let Ok(mut g) = state_for_ui.lock() {
                g.engine.flush_user_dict();
            }
            ui_for_actions.shutdown();
            std::process::exit(0);
        }
        _ => {}
    });
    ui.set_chinese_mode(true);
    ui.enable_status_bar(on_action, load_floating_bar_pref());

    let pipe_wide: Vec<u16> = PIPE_NAME.encode_utf16().chain(std::iter::once(0)).collect();

    // SDDL granting full access to Authenticated Users (AU) and ALL APPLICATION PACKAGES (AC),
    // which is required so UWP / Edge / Chrome AppContainer processes can connect (Weasel lesson).
    let sddl_wide: Vec<u16> = "D:(A;;GA;;;AU)(A;;GA;;;AC)"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    tracing::info!("Listening on Named Pipe: {PIPE_NAME}");

    loop {
        let handle = unsafe { create_pipe_instance(&pipe_wide, &sddl_wide)? };

        let connected = unsafe {
            match ConnectNamedPipe(handle, None) {
                Ok(()) => true,
                Err(_) => GetLastError() == ERROR_PIPE_CONNECTED,
            }
        };

        if !connected {
            unsafe {
                let _ = CloseHandle(handle);
            }
            continue;
        }

        let state_ref = Arc::clone(&state);
        let ui_ref = ui.clone();
        let mut pipe = PipeHandle(handle);
        thread::spawn(move || {
            handle_client(&mut pipe, &state_ref, &ui_ref);
        });
    }
}

unsafe fn create_pipe_instance(pipe_wide: &[u16], sddl_wide: &[u16]) -> std::io::Result<HANDLE> {
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let ok = ConvertStringSecurityDescriptorToSecurityDescriptorW(
        PCWSTR(sddl_wide.as_ptr()),
        SDDL_REVISION_1,
        &mut sd,
        None,
    );

    let sa = if ok.is_ok() {
        Some(SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        })
    } else {
        None
    };

    let handle = CreateNamedPipeW(
        PCWSTR(pipe_wide.as_ptr()),
        PIPE_ACCESS_DUPLEX,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
        PIPE_UNLIMITED_INSTANCES,
        64 * 1024,
        64 * 1024,
        0,
        sa.as_ref().map(|s| s as *const SECURITY_ATTRIBUTES),
    );

    if !sd.0.is_null() {
        let _ = LocalFree(HLOCAL(sd.0));
    }

    if handle == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }
    let _ = PSTR::null();
    Ok(handle)
}

fn handle_client(
    pipe: &mut PipeHandle,
    state: &Arc<Mutex<DaemonState>>,
    ui: &CandidateWindowHandle,
) {
    loop {
        let req: Request = match read_frame(pipe) {
            Ok(r) => r,
            Err(_) => break,
        };

        let resp = dispatch_request(req, state, ui);
        if write_frame(pipe, &resp).is_err() {
            break;
        }
    }
}

fn dispatch_request(
    req: Request,
    state: &Arc<Mutex<DaemonState>>,
    ui: &CandidateWindowHandle,
) -> Response {
    let Ok(mut guard) = state.lock() else {
        return Response::Ack;
    };

    match req {
        Request::Ping => Response::Pong,

        Request::TestKey {
            vk_code,
            ascii_char,
            modifiers,
            ..
        } => {
            if guard.toggle_hotkey == ToggleHotkey::CtrlSpace
                && vk_code == lutra_core::engine::vk::SPACE
                && modifiers.ctrl
                && !modifiers.alt
                && !modifiers.shift
            {
                return Response::WillHandle(true);
            }
            let will_handle = guard.engine.test_key(vk_code, ascii_char, modifiers);
            Response::WillHandle(will_handle)
        }

        Request::ProcessKey {
            session_id,
            vk_code,
            ascii_char,
            modifiers,
        } => {
            if guard.active_session != Some(session_id) {
                guard.engine.reset();
                guard.active_session = Some(session_id);
                let sensitive = guard
                    .sensitive_sessions
                    .get(&session_id)
                    .copied()
                    .unwrap_or(false);
                guard.engine.set_sensitive_mode(sensitive);
            }

            if guard.toggle_hotkey == ToggleHotkey::CtrlSpace
                && vk_code == lutra_core::engine::vk::SPACE
                && modifiers.ctrl
                && !modifiers.alt
                && !modifiers.shift
            {
                let out = guard.engine.handle_shift_tap();
                ui.set_chinese_mode(guard.engine.is_chinese_mode());
                ui.update_candidates(out.candidate_state.clone());
                return Response::KeyOutcome {
                    handled: out.handled,
                    commit: out.commit,
                    preedit: out.preedit,
                    candidate_state: out.candidate_state,
                };
            }

            let out = guard.engine.process_key(vk_code, ascii_char, modifiers);
            ui.update_candidates(out.candidate_state.clone());

            Response::KeyOutcome {
                handled: out.handled,
                commit: out.commit,
                preedit: out.preedit,
                candidate_state: out.candidate_state,
            }
        }

        Request::UpdateCaret { rect, .. } => {
            if rect.is_valid() {
                ui.update_caret(rect);
            }
            Response::Ack
        }

        Request::FocusChanged {
            session_id,
            focused,
            sensitive,
        } => {
            guard.sensitive_sessions.insert(session_id, sensitive);
            if focused {
                guard.active_session = Some(session_id);
                guard.engine.set_sensitive_mode(sensitive);
            } else if guard.active_session == Some(session_id) {
                guard.engine.reset();
                guard.engine.clear_context();
                ui.hide();
            }
            Response::Ack
        }

        Request::Reset { session_id } => {
            if guard.active_session == Some(session_id) {
                guard.engine.reset();
                ui.hide();
            }
            Response::Ack
        }
    }
}
