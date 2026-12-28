//! Local adaptive user dictionary with atomic disk persistence and built-in
//! privacy/incognito guard.
//!
//! Security guarantees:
//! - Only stores `(pinyin_key, word, count)` — volatile sentence `context` is
//!   NEVER written to disk.
//! - Pure numeric strings (account numbers, IDs, card numbers) are never learned.
//! - When `sensitive_mode` is enabled (password fields / blacklisted terminals),
//!   all learning, persistence, and context memory are strictly suppressed.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

const USER_DICT_MAGIC: &[u8; 4] = b"LTRU";
const USER_DICT_VERSION: u32 = 1;
/// Hard cap on stored entries to keep file size tiny (< 100 KB typical) and load instant.
const MAX_STORED_ENTRIES: usize = 20_000;

#[derive(Debug, Error)]
pub enum UserDictError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("binary codec error: {0}")]
    Codec(#[from] bincode::Error),
    #[error("invalid user dictionary file: {0}")]
    InvalidFormat(&'static str),
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedUserDict {
    entries: Vec<(String, String, u32)>,
}

#[derive(Debug, Default)]
pub struct UserDictionary {
    /// `(pinyin_key, word)` -> user selection count.
    counts: HashMap<(String, String), u32>,
    /// Secondary index: normalized `pinyin_key` -> distinct learned words.
    by_pinyin: HashMap<String, Vec<String>>,
    /// Secondary index: space-separated initials (e.g. `"c d"`) -> `(pinyin_key, word)`.
    by_abbr: HashMap<String, Vec<(String, String)>>,
    /// Recent committed characters kept strictly in volatile RAM for reranking.
    context: String,
    /// When true, do not record any words and keep context empty.
    sensitive_mode: bool,
    /// Optional local file path for automatic persistence.
    storage_path: Option<PathBuf>,
    /// True when in-memory counts have unpersisted changes.
    dirty: bool,
}

fn normalize_pinyin_key(pinyin_key: &str) -> String {
    pinyin_key
        .split_whitespace()
        .map(|s| s.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ")
}

fn abbr_key_for_pinyin(norm_pinyin: &str) -> Option<String> {
    let mut parts = Vec::new();
    for syl in norm_pinyin.split(' ') {
        if let Some(ch) = syl.chars().next() {
            if ch.is_ascii_alphabetic() {
                parts.push(ch.to_ascii_lowercase());
            }
        }
    }
    if parts.len() >= 2 {
        Some(
            parts
                .into_iter()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(" "),
        )
    } else {
        None
    }
}

impl UserDictionary {
    pub fn new() -> Self {
        Self::default()
    }

    /// Attach a local file path, loading existing learned counts if the file exists.
    pub fn attach_storage(&mut self, path: PathBuf) -> Result<usize, UserDictError> {
        let mut loaded = 0usize;
        if path.exists() {
            loaded = self.load_from_file(&path)?;
        }
        self.storage_path = Some(path);
        self.dirty = false;
        Ok(loaded)
    }

    pub fn entry_count(&self) -> usize {
        self.counts.len()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn load_from_file(&mut self, path: &Path) -> Result<usize, UserDictError> {
        let bytes = fs::read(path)?;
        if bytes.len() < 8 || &bytes[0..4] != USER_DICT_MAGIC {
            return Err(UserDictError::InvalidFormat("missing LTRU header"));
        }
        let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        if version != USER_DICT_VERSION {
            return Err(UserDictError::InvalidFormat("unsupported LTRU version"));
        }
        let payload: PersistedUserDict = bincode::deserialize(&bytes[8..])?;
        let mut count = 0usize;
        for (pinyin, word, hits) in payload.entries {
            let norm = normalize_pinyin_key(&pinyin);
            if norm.is_empty() || word.is_empty() || hits == 0 {
                continue;
            }
            if word.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let entry = self.counts.entry((norm.clone(), word.clone())).or_insert(0);
            *entry = (*entry).max(hits);
            self.index_entry(&norm, &word);
            count += 1;
        }
        Ok(count)
    }

    fn index_entry(&mut self, norm_pinyin: &str, word: &str) {
        let list = self.by_pinyin.entry(norm_pinyin.to_string()).or_default();
        if !list.iter().any(|w| w == word) {
            list.push(word.to_string());
        }
        if let Some(abbr) = abbr_key_for_pinyin(norm_pinyin) {
            let abbr_list = self.by_abbr.entry(abbr).or_default();
            if !abbr_list
                .iter()
                .any(|(p, w)| p == norm_pinyin && w == word)
            {
                abbr_list.push((norm_pinyin.to_string(), word.to_string()));
            }
        }
    }

    /// Atomically persist learned word counts to `path` via temp file + rename.
    pub fn save_to_file(&mut self, path: &Path) -> Result<(), UserDictError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        let mut entries: Vec<(String, String, u32)> = self
            .counts
            .iter()
            .filter(|((_, word), &hits)| hits > 0 && !word.chars().all(|c| c.is_ascii_digit()))
            .map(|((pinyin, word), &hits)| (pinyin.clone(), word.clone(), hits))
            .collect();

        // Keep highest-frequency learned words if over cap.
        if entries.len() > MAX_STORED_ENTRIES {
            entries.sort_by(|a, b| b.2.cmp(&a.2));
            entries.truncate(MAX_STORED_ENTRIES);
        }

        let payload = PersistedUserDict { entries };
        let encoded = bincode::serialize(&payload)?;
        let mut out = Vec::with_capacity(8 + encoded.len());
        out.extend_from_slice(USER_DICT_MAGIC);
        out.extend_from_slice(&USER_DICT_VERSION.to_le_bytes());
        out.extend_from_slice(&encoded);

        let tmp_path = path.with_extension("ltru.tmp");
        fs::write(&tmp_path, out)?;
        // Windows `rename` fails if destination exists on some versions, so remove first safely.
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp_path, path)?;
        self.dirty = false;
        Ok(())
    }

    /// Flush changes to the attached storage path if dirty.
    pub fn flush(&mut self) -> Result<(), UserDictError> {
        if !self.dirty {
            return Ok(());
        }
        if let Some(path) = self.storage_path.clone() {
            self.save_to_file(&path)?;
        }
        Ok(())
    }

    pub fn set_sensitive_mode(&mut self, sensitive: bool) {
        self.sensitive_mode = sensitive;
        if sensitive {
            self.context.clear();
        }
    }

    pub fn is_sensitive_mode(&self) -> bool {
        self.sensitive_mode
    }

    pub fn clear_context(&mut self) {
        self.context.clear();
    }

    pub fn context(&self) -> &str {
        if self.sensitive_mode {
            ""
        } else {
            &self.context
        }
    }

    /// Record a committed phrase and update volatile context window (max 32 chars).
    pub fn record_commit(&mut self, pinyin_key: &str, word: &str) {
        if self.sensitive_mode {
            return;
        }
        // Never learn pure numeric strings (prevents memorizing account/card numbers).
        if word.chars().all(|c| c.is_ascii_digit()) {
            return;
        }
        self.record_user_phrase(pinyin_key, word, 1);

        self.context.push_str(word);
        let char_count = self.context.chars().count();
        if char_count > 32 {
            let drop_count = char_count - 32;
            let byte_idx = self
                .context
                .char_indices()
                .nth(drop_count)
                .map(|(i, _)| i)
                .unwrap_or(0);
            self.context.drain(..byte_idx);
        }
    }

    /// Record or reinforce a user phrase `(pinyin_key, word)` without altering `context`.
    pub fn record_user_phrase(&mut self, pinyin_key: &str, word: &str, weight: u32) {
        if self.sensitive_mode || weight == 0 {
            return;
        }
        if word.is_empty() || word.chars().all(|c| c.is_ascii_digit()) {
            return;
        }
        let norm = normalize_pinyin_key(pinyin_key);
        if norm.is_empty() {
            return;
        }
        let entry = self
            .counts
            .entry((norm.clone(), word.to_string()))
            .or_insert(0);
        *entry = entry.saturating_add(weight);
        self.index_entry(&norm, word);
        self.dirty = true;
    }

    /// Recall user-learned words matching the exact space-separated pinyin key,
    /// sorted by frequency descending.
    pub fn lookup_exact(&self, pinyin_key: &str) -> Vec<(String, u32)> {
        if self.sensitive_mode || pinyin_key.is_empty() {
            return Vec::new();
        }
        let Some(words) = self.by_pinyin.get(pinyin_key) else {
            return Vec::new();
        };
        let mut out: Vec<(String, u32)> = words
            .iter()
            .filter_map(|w| {
                self.counts
                    .get(&(pinyin_key.to_string(), w.clone()))
                    .copied()
                    .filter(|&c| c > 0)
                    .map(|c| (w.clone(), c))
            })
            .collect();
        out.sort_by(|a, b| b.1.cmp(&a.1));
        out
    }

    /// Recall user-learned multi-syllable words matching an initial-only abbreviation key
    /// (e.g. `"c d"` -> `("chen dong", "陈董", hits)`).
    pub fn lookup_abbr(&self, abbr_key: &str) -> Vec<(String, String, u32)> {
        if self.sensitive_mode || abbr_key.is_empty() {
            return Vec::new();
        }
        let Some(items) = self.by_abbr.get(abbr_key) else {
            return Vec::new();
        };
        let mut out: Vec<(String, String, u32)> = items
            .iter()
            .filter_map(|(p, w)| {
                self.counts
                    .get(&(p.clone(), w.clone()))
                    .copied()
                    .filter(|&c| c > 0)
                    .map(|c| (p.clone(), w.clone(), c))
            })
            .collect();
        out.sort_by(|a, b| b.2.cmp(&a.2));
        out
    }

    /// Frequency boost in log-score space for previously chosen user words.
    pub fn boost_score(&self, pinyin_key: &str, word: &str) -> f32 {
        if self.sensitive_mode {
            return 0.0;
        }
        self.counts
            .get(&(pinyin_key.to_string(), word.to_string()))
            .map(|&c| (1.0 + c as f32).ln() * 1.4)
            .unwrap_or(0.0)
    }
}

impl Drop for UserDictionary {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_mode_suppresses_learning_and_context() {
        let mut ud = UserDictionary::new();
        ud.record_commit("ni hao", "你好");
        assert!(ud.boost_score("ni hao", "你好") > 0.0);
        assert_eq!(ud.context(), "你好");

        ud.set_sensitive_mode(true);
        assert_eq!(ud.context(), "");
        ud.record_commit("mi ma", "密码");
        assert_eq!(ud.boost_score("mi ma", "密码"), 0.0);
    }

    #[test]
    fn persists_learned_words_and_skips_numbers_and_context() {
        let tmp_dir = std::env::temp_dir().join(format!("lutra_ud_test_{}", std::process::id()));
        let path = tmp_dir.join("user_dict.ltru");
        let _ = fs::remove_dir_all(&tmp_dir);

        {
            let mut ud = UserDictionary::new();
            assert_eq!(ud.attach_storage(path.clone()).unwrap(), 0);
            ud.record_commit("tai kang", "泰康");
            ud.record_commit("tai kang", "泰康");
            ud.record_commit("123456", "123456");
            ud.flush().unwrap();
        }

        let mut restored = UserDictionary::new();
        let loaded = restored.attach_storage(path.clone()).unwrap();
        assert_eq!(loaded, 1);
        assert!(restored.boost_score("tai kang", "泰康") > 1.0);
        assert_eq!(restored.boost_score("123456", "123456"), 0.0);
        assert_eq!(restored.context(), "");

        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
