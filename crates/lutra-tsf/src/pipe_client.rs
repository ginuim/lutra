//! Timeout-bounded Named Pipe client used inside `lutra-tsf.dll`.
//!
//! If `lutra-daemon.exe` is offline, restarting, or stalled, calls fail fast
//! within `CLIENT_TIMEOUT_MS` so the user's keyboard NEVER freezes.

use std::io::{Read, Write};

use lutra_protocol::{read_frame, write_frame, Request, Response, CLIENT_TIMEOUT_MS, PIPE_NAME};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE, OPEN_EXISTING,
};
use windows::Win32::System::Pipes::WaitNamedPipeW;

struct ClientPipe(HANDLE);

impl Drop for ClientPipe {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl Read for ClientPipe {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut read_bytes = 0u32;
        unsafe {
            ReadFile(self.0, Some(buf), Some(&mut read_bytes), None)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::BrokenPipe, e.to_string()))?;
        }
        Ok(read_bytes as usize)
    }
}

impl Write for ClientPipe {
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

pub struct PipeClient {
    pipe: Option<ClientPipe>,
    pipe_wide: Vec<u16>,
}

impl PipeClient {
    pub fn new() -> Self {
        let pipe_wide = PIPE_NAME.encode_utf16().chain(std::iter::once(0)).collect();
        Self {
            pipe: None,
            pipe_wide,
        }
    }

    /// Send a request and receive the response, reconnecting once on broken pipe.
    pub fn call(&mut self, req: &Request) -> Option<Response> {
        for _attempt in 0..2 {
            if self.pipe.is_none() && !self.try_connect() {
                return None;
            }
            if let Some(ref mut pipe) = self.pipe {
                if write_frame(pipe, req).is_ok() {
                    if let Ok(resp) = read_frame::<_, Response>(pipe) {
                        return Some(resp);
                    }
                }
            }
            // Drop broken connection and retry once.
            self.pipe = None;
        }
        None
    }

    fn try_connect(&mut self) -> bool {
        unsafe {
            let ready = WaitNamedPipeW(PCWSTR(self.pipe_wide.as_ptr()), CLIENT_TIMEOUT_MS);
            if !ready.as_bool() {
                return false;
            }
            let handle = CreateFileW(
                PCWSTR(self.pipe_wide.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            );
            match handle {
                Ok(h) if h != INVALID_HANDLE_VALUE => {
                    self.pipe = Some(ClientPipe(h));
                    true
                }
                _ => false,
            }
        }
    }
}
