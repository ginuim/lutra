//! `lutra-daemon`: single-instance local process hosting `lutra-core`,
//! the Named Pipe IPC server (AppContainer/UWP compatible), the non-activating
//! candidate popup window, and the zero-admin `--portable` preview mode.

#[cfg(windows)]
mod candidate_window;
#[cfg(windows)]
mod pipe_server;
#[cfg(windows)]
mod portable;
#[cfg(windows)]
mod settings_window;
#[cfg(target_os = "macos")]
mod mac_bridge;
#[cfg_attr(not(windows), allow(dead_code))]
mod ui_render;

#[cfg(windows)]
fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // Declare Per-Monitor DPI Aware V2 so caret coordinates match physical pixels
    // across mixed-DPI multi-monitor setups (Weasel best practice).
    unsafe {
        use windows::Win32::UI::HiDpi::{
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        };
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    // Ensure only a single daemon instance runs per desktop session.
    let _singleton_guard = match acquire_singleton_mutex() {
        Some(h) => h,
        None => {
            tracing::warn!("lutra-daemon is already running; exiting duplicate instance.");
            return;
        }
    };

    let portable_mode = std::env::args().any(|a| a == "--portable" || a == "-p");
    let ui = candidate_window::CandidateWindowHandle::spawn();

    if portable_mode {
        if let Err(err) = portable::run_portable(ui) {
            eprintln!("Portable mode exited with error: {err}");
        }
        return;
    }

    tracing::info!("Starting Lutra IME daemon (64-bit TSF backend, 100% offline)");
    if let Err(err) = pipe_server::run_server(ui) {
        tracing::error!("Pipe server exited with error: {err}");
    }
}

#[cfg(windows)]
struct MutexGuard(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for MutexGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
fn acquire_singleton_mutex() -> Option<MutexGuard> {
    use windows::core::w;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;

    unsafe {
        let handle = CreateMutexW(None, false, w!("Local\\LutraImeDaemonSingleton")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = windows::Win32::Foundation::CloseHandle(handle);
            return None;
        }
        Some(MutexGuard(handle))
    }
}

#[cfg(target_os = "macos")]
fn main() {
    if std::env::args().any(|a| a == "--stdio") {
        if let Err(err) = mac_bridge::run_stdio_bridge() {
            eprintln!("mac stdio bridge exited with error: {err}");
            std::process::exit(1);
        }
        return;
    }
    eprintln!(
        "Run `./scripts/start-mac.sh` to launch the macOS Lutra window, \
         or pass `--stdio` for the engine bridge."
    );
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn main() {
    eprintln!(
        "lutra-daemon targets Windows x64 (TSF Named Pipe server & --portable zero-admin hook mode). \
         Use `cargo run -p lutra-cli` on macOS/Linux to test and benchmark lutra-core."
    );
}
