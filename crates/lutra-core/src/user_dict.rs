//! Local adaptive user dictionary with built-in privacy/incognito guard.
//!
//! When `sensitive_mode` is enabled (e.g., password fields or blacklisted
//! financial terminals), all learning and context memory are strictly suppressed.

use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct UserDictionary {
    /// `(pinyin_key, word)` -> user selection count.
    counts: HashMap<(String, String), u32>,
    /// Recent committed characters kept strictly in volatile RAM for reranking.
    context: String,
    /// When true, do not record any words and keep context empty.
    sensitive_mode: bool,
}

impl UserDictionary {
    pub fn new() -> Self {
        Self::default()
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
        if !pinyin_key.is_empty() && !word.is_empty() {
            let entry = self
                .counts
                .entry((pinyin_key.to_string(), word.to_string()))
                .or_insert(0);
            *entry = entry.saturating_add(1);
        }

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
}
