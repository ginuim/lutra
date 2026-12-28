//! Shared IPC protocol between `lutra-tsf` (in-process TSF COM DLL) and
//! `lutra-daemon` (single-instance local engine & candidate window host).
//!
//! Framing: 4-byte little-endian payload length followed by bincode payload.
//! Max frame size is capped to prevent runaway allocation inside host processes.

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use thiserror::Error;

/// Named pipe path used on Windows (`\\.\pipe\lutra-ime-v1`).
pub const PIPE_NAME: &str = r"\\.\pipe\lutra-ime-v1";

/// Maximum IPC frame size (256 KiB is more than enough for candidate lists).
pub const MAX_FRAME_BYTES: usize = 256 * 1024;

/// Pipe I/O timeout for TSF client so a stalled daemon never freezes typing.
pub const CLIENT_TIMEOUT_MS: u32 = 80;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Codec(#[from] bincode::Error),
    #[error("frame too large: {0} bytes (limit {MAX_FRAME_BYTES})")]
    FrameTooLarge(usize),
}

/// Modifier key bitmask.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

/// Caret rectangle in physical screen pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaretRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl CaretRect {
    pub fn is_valid(&self) -> bool {
        self.right > self.left || self.bottom > self.top
    }
}

/// A single candidate item displayed to the user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateItem {
    /// Display text (e.g., "你好").
    pub text: String,
    /// Optional annotation / pinyin hint.
    pub comment: Option<String>,
    /// Combined ranking score (higher is better).
    pub score: f32,
}

/// Full visual state of the candidate window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CandidateState {
    pub preedit: String,
    pub candidates: Vec<CandidateItem>,
    pub highlighted_index: usize,
    pub page: usize,
    pub has_next_page: bool,
    /// True when candidate popup is expanded into a multi-row grid.
    #[serde(default)]
    pub expanded: bool,
    /// Total candidates available for the current query.
    #[serde(default)]
    pub total_candidates: usize,
}

/// Requests sent from `lutra-tsf` to `lutra-daemon`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    /// Lightweight health check.
    Ping,
    /// Query whether the daemon wants to handle this key WITHOUT mutating state.
    /// (Matches TSF `OnTestKeyDown` semantics learned from Weasel.)
    TestKey {
        session_id: u64,
        vk_code: u16,
        ascii_char: Option<char>,
        modifiers: Modifiers,
    },
    /// Actually process a key down event (`OnKeyDown`).
    ProcessKey {
        session_id: u64,
        vk_code: u16,
        ascii_char: Option<char>,
        modifiers: Modifiers,
    },
    /// Notify daemon of updated caret position in physical screen coordinates.
    UpdateCaret {
        session_id: u64,
        rect: CaretRect,
    },
    /// Notify daemon of focus gain/loss or sensitive window state.
    FocusChanged {
        session_id: u64,
        focused: bool,
        /// True for password fields or configured sensitive applications.
        sensitive: bool,
    },
    /// Commit or discard current composition (e.g., on focus loss).
    Reset {
        session_id: u64,
    },
}

/// Responses returned from `lutra-daemon` to `lutra-tsf`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Response {
    Pong,
    /// Result for `TestKey`.
    WillHandle(bool),
    /// Result for `ProcessKey`.
    KeyOutcome {
        /// Whether TSF should swallow the key (`*pfEaten = TRUE`).
        handled: bool,
        /// Optional text to commit directly into the host application.
        commit: Option<String>,
        /// Updated preedit text (empty means close composition).
        preedit: String,
        /// Updated candidate list snapshot.
        candidate_state: CandidateState,
    },
    /// Simple acknowledgement for state notifications.
    Ack,
}

/// Write a length-prefixed bincode frame.
pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, msg: &T) -> Result<(), ProtocolError> {
    let bytes = bincode::serialize(msg)?;
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge(bytes.len()));
    }
    let len = bytes.len() as u32;
    writer.write_all(&len.to_le_bytes())?;
    writer.write_all(&bytes)?;
    writer.flush()?;
    Ok(())
}

/// Read a length-prefixed bincode frame.
pub fn read_frame<R: Read, T: for<'de> Deserialize<'de>>(reader: &mut R) -> Result<T, ProtocolError> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge(len));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    let msg = bincode::deserialize(&payload)?;
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn roundtrip_process_key_and_outcome() {
        let req = Request::ProcessKey {
            session_id: 42,
            vk_code: 0x41,
            ascii_char: Some('a'),
            modifiers: Modifiers::default(),
        };
        let mut buf = Vec::new();
        write_frame(&mut buf, &req).unwrap();

        let mut cursor = Cursor::new(buf);
        let decoded: Request = read_frame(&mut cursor).unwrap();
        assert_eq!(req, decoded);

        let resp = Response::KeyOutcome {
            handled: true,
            commit: None,
            preedit: "ni'hao".into(),
            candidate_state: CandidateState {
                preedit: "ni'hao".into(),
                candidates: vec![CandidateItem {
                    text: "你好".into(),
                    comment: Some("ni hao".into()),
                    score: -1.25,
                }],
                highlighted_index: 0,
                page: 0,
                has_next_page: false,
                expanded: false,
                total_candidates: 1,
            },
        };
        let mut rbuf = Vec::new();
        write_frame(&mut rbuf, &resp).unwrap();
        let mut rcursor = Cursor::new(rbuf);
        let decoded_resp: Response = read_frame(&mut rcursor).unwrap();
        assert_eq!(resp, decoded_resp);
    }
}
