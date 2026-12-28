//! Core Lutra IME decoding & editing state machine.
//!
//! Strictly separates read-only key testing (`test_key`, matching TSF `OnTestKeyDown`)
//! from mutating key execution (`process_key`, matching TSF `OnKeyDown`).

use std::collections::HashSet;

use lutra_protocol::{CandidateItem, CandidateState, Modifiers};

use crate::dict::Dictionary;
use crate::lm::{CompositeReranker, Reranker};
use crate::pinyin::{format_preedit, segment_pinyin, PinyinToken};
use crate::user_dict::UserDictionary;

/// Standard Windows virtual key codes used across both CLI and Windows TSF.
pub mod vk {
    pub const BACK: u16 = 0x08;
    pub const TAB: u16 = 0x09;
    pub const RETURN: u16 = 0x0D;
    pub const SHIFT: u16 = 0x10;
    pub const ESCAPE: u16 = 0x1B;
    pub const SPACE: u16 = 0x20;
    pub const PRIOR: u16 = 0x21; // PageUp
    pub const NEXT: u16 = 0x22; // PageDown
    pub const LEFT: u16 = 0x25;
    pub const UP: u16 = 0x26;
    pub const RIGHT: u16 = 0x27;
    pub const DOWN: u16 = 0x28;
    pub const OEM_MINUS: u16 = 0xBD; // '-'
    pub const OEM_PLUS: u16 = 0xBB; // '='
}

/// Number of candidates displayed per page in compact single-row mode.
pub const PAGE_SIZE: usize = 5;
/// Number of candidates displayed per page in expanded multi-row grid mode (4 rows × 5 cols).
pub const EXPANDED_PAGE_SIZE: usize = 20;

#[derive(Debug, Clone)]
pub struct KeyOutcome {
    pub handled: bool,
    pub commit: Option<String>,
    pub preedit: String,
    pub candidate_state: CandidateState,
}

#[derive(Debug, Clone)]
struct RankedCandidate {
    text: String,
    pinyin_key: String,
    covers_all: bool,
    base_score: f32,
    final_score: f32,
}

pub struct LutraEngine {
    dict: Dictionary,
    user_dict: UserDictionary,
    reranker: Box<dyn Reranker>,
    /// True = Chinese pinyin mode; False = direct English passthrough.
    chinese_mode: bool,
    /// Raw ASCII pinyin buffer currently being composed.
    raw_input: String,
    /// Current ranked candidates for `raw_input`.
    candidates: Vec<RankedCandidate>,
    /// Current formatted preedit string.
    preedit: String,
    /// Zero-based page index.
    page: usize,
    /// Highlighted index within the current page.
    highlighted_in_page: usize,
    /// True when candidate list is expanded into a multi-row grid.
    expanded: bool,
}

impl LutraEngine {
    pub fn new() -> Self {
        Self::with_components(
            Dictionary::with_builtin(),
            Box::new(CompositeReranker::default_offline()),
        )
    }

    /// Create an engine backed by a compiled binary `.ltrd` dictionary file.
    pub fn from_binary_dict(path: &std::path::Path) -> Result<Self, crate::dict::DictError> {
        let dict = Dictionary::load_binary_file(path)?;
        Ok(Self::with_components(
            dict,
            Box::new(CompositeReranker::default_offline()),
        ))
    }

    pub fn dict_entry_count(&self) -> usize {
        self.dict.entry_count()
    }

    /// Attach a persistent user dictionary file (loads existing counts immediately).
    pub fn attach_user_dict(
        &mut self,
        path: std::path::PathBuf,
    ) -> Result<usize, crate::user_dict::UserDictError> {
        self.user_dict.attach_storage(path)
    }

    pub fn flush_user_dict(&mut self) {
        let _ = self.user_dict.flush();
    }

    pub fn user_dict_entry_count(&self) -> usize {
        self.user_dict.entry_count()
    }

    pub fn with_components(dict: Dictionary, reranker: Box<dyn Reranker>) -> Self {
        Self {
            dict,
            user_dict: UserDictionary::new(),
            reranker,
            chinese_mode: true,
            raw_input: String::new(),
            candidates: Vec::new(),
            preedit: String::new(),
            page: 0,
            highlighted_in_page: 0,
            expanded: false,
        }
    }

    pub fn dictionary_mut(&mut self) -> &mut Dictionary {
        &mut self.dict
    }

    pub fn set_chinese_mode(&mut self, enabled: bool) {
        self.chinese_mode = enabled;
        if !enabled {
            self.reset();
        }
    }

    pub fn is_chinese_mode(&self) -> bool {
        self.chinese_mode
    }

    pub fn set_sensitive_mode(&mut self, sensitive: bool) {
        self.user_dict.set_sensitive_mode(sensitive);
    }

    pub fn is_composing(&self) -> bool {
        !self.raw_input.is_empty()
    }

    pub fn clear_context(&mut self) {
        self.user_dict.clear_context();
    }

    pub fn reset(&mut self) {
        self.raw_input.clear();
        self.candidates.clear();
        self.preedit.clear();
        self.page = 0;
        self.highlighted_in_page = 0;
        self.expanded = false;
    }

    /// Toggle expanded multi-row candidate grid while composing.
    pub fn toggle_expanded(&mut self) -> KeyOutcome {
        if self.is_composing() && !self.candidates.is_empty() {
            let abs_idx = self.page * self.active_page_size() + self.highlighted_in_page;
            self.expanded = !self.expanded;
            let new_ps = self.active_page_size();
            self.page = abs_idx / new_ps;
            self.highlighted_in_page = abs_idx % new_ps;
        }
        self.outcome(true, None)
    }

    pub fn prev_page_outcome(&mut self) -> KeyOutcome {
        self.prev_page();
        self.outcome(true, None)
    }

    pub fn next_page_outcome(&mut self) -> KeyOutcome {
        self.next_page();
        self.outcome(true, None)
    }

    pub fn select_in_page_outcome(&mut self, index_in_page: usize) -> KeyOutcome {
        let commit = self.select_in_page(index_in_page);
        self.outcome(true, commit)
    }

    fn active_page_size(&self) -> usize {
        if self.expanded {
            EXPANDED_PAGE_SIZE
        } else {
            PAGE_SIZE
        }
    }

    /// Read-only key test matching TSF `OnTestKeyDown`.
    /// MUST NOT mutate any internal state!
    pub fn test_key(&self, vk_code: u16, ascii_char: Option<char>, modifiers: Modifiers) -> bool {
        if modifiers.ctrl || modifiers.alt {
            return false;
        }
        if !self.chinese_mode {
            return false;
        }

        if let Some(ch) = ascii_char {
            if ch.is_ascii_lowercase() && !modifiers.shift {
                return true;
            }
            if self.is_composing() {
                if ch == '\'' || ('1'..='5').contains(&ch) || ch == '-' || ch == '=' {
                    return true;
                }
            }
        }

        if self.is_composing() {
            return matches!(
                vk_code,
                vk::BACK
                    | vk::TAB
                    | vk::RETURN
                    | vk::ESCAPE
                    | vk::SPACE
                    | vk::PRIOR
                    | vk::NEXT
                    | vk::LEFT
                    | vk::RIGHT
                    | vk::UP
                    | vk::DOWN
                    | vk::OEM_MINUS
                    | vk::OEM_PLUS
            );
        }

        false
    }

    /// Process a key event and return the resulting edit/commit/candidate snapshot.
    pub fn process_key(
        &mut self,
        vk_code: u16,
        ascii_char: Option<char>,
        modifiers: Modifiers,
    ) -> KeyOutcome {
        if !self.test_key(vk_code, ascii_char, modifiers) {
            return self.outcome(false, None);
        }

        // Handle alphabetic composition characters and apostrophe separator.
        if let Some(ch) = ascii_char {
            if (ch.is_ascii_lowercase() && !modifiers.shift) || (ch == '\'' && self.is_composing()) {
                if self.raw_input.len() < 64 {
                    self.raw_input.push(ch);
                    self.recompute_candidates();
                }
                return self.outcome(true, None);
            }

            if self.is_composing() && ('1'..='5').contains(&ch) {
                let idx = (ch as usize) - ('1' as usize);
                let commit = self.select_in_page(idx);
                return self.outcome(true, commit);
            }

            if self.is_composing() && ch == '-' {
                self.prev_page();
                return self.outcome(true, None);
            }
            if self.is_composing() && ch == '=' {
                self.next_page();
                return self.outcome(true, None);
            }
        }

        // Control keys while composing.
        match vk_code {
            vk::BACK => {
                self.raw_input.pop();
                if self.raw_input.is_empty() {
                    self.reset();
                } else {
                    self.recompute_candidates();
                }
                self.outcome(true, None)
            }
            vk::TAB => self.toggle_expanded(),
            vk::ESCAPE => {
                if self.expanded {
                    self.expanded = false;
                    self.page = 0;
                    self.highlighted_in_page = 0;
                    self.outcome(true, None)
                } else {
                    self.reset();
                    self.outcome(true, None)
                }
            }
            vk::RETURN => {
                let raw = std::mem::take(&mut self.raw_input);
                self.reset();
                self.outcome(true, Some(raw))
            }
            vk::SPACE => {
                let commit = self.select_in_page(self.highlighted_in_page);
                self.outcome(true, commit)
            }
            vk::PRIOR | vk::OEM_MINUS => {
                self.prev_page();
                self.outcome(true, None)
            }
            vk::NEXT | vk::OEM_PLUS => {
                self.next_page();
                self.outcome(true, None)
            }
            vk::UP | vk::LEFT => {
                let ps = self.active_page_size();
                if self.highlighted_in_page > 0 {
                    self.highlighted_in_page -= 1;
                } else if self.page > 0 {
                    self.page -= 1;
                    self.highlighted_in_page = ps - 1;
                }
                self.outcome(true, None)
            }
            vk::DOWN | vk::RIGHT => {
                let ps = self.active_page_size();
                let page_len = self.current_page_len();
                if self.highlighted_in_page + 1 < page_len {
                    self.highlighted_in_page += 1;
                } else if (self.page + 1) * ps < self.candidates.len() {
                    self.page += 1;
                    self.highlighted_in_page = 0;
                }
                self.outcome(true, None)
            }
            _ => self.outcome(false, None),
        }
    }

    /// Direct query helper useful for CLI testing and benchmarks.
    pub fn query(&mut self, pinyin: &str) -> Vec<CandidateItem> {
        self.raw_input = pinyin.to_string();
        self.recompute_candidates();
        self.candidates
            .iter()
            .map(|c| CandidateItem {
                text: c.text.clone(),
                comment: Some(c.pinyin_key.clone()),
                score: c.final_score,
            })
            .collect()
    }

    fn select_in_page(&mut self, index_in_page: usize) -> Option<String> {
        let abs_idx = self.page * self.active_page_size() + index_in_page;
        let chosen = self.candidates.get(abs_idx).cloned();
        if let Some(cand) = chosen {
            self.user_dict.record_commit(&cand.pinyin_key, &cand.text);
            let _ = self.user_dict.flush();
            self.reset();
            Some(cand.text)
        } else {
            let raw = std::mem::take(&mut self.raw_input);
            self.reset();
            if raw.is_empty() {
                None
            } else {
                Some(raw)
            }
        }
    }

    fn prev_page(&mut self) {
        if self.page > 0 {
            self.page -= 1;
            self.highlighted_in_page = 0;
        }
    }

    fn next_page(&mut self) {
        let ps = self.active_page_size();
        if (self.page + 1) * ps < self.candidates.len() {
            self.page += 1;
            self.highlighted_in_page = 0;
        }
    }

    fn current_page_len(&self) -> usize {
        let ps = self.active_page_size();
        let start = self.page * ps;
        self.candidates.len().saturating_sub(start).min(ps)
    }

    fn outcome(&self, handled: bool, commit: Option<String>) -> KeyOutcome {
        let ps = self.active_page_size();
        let start = self.page * ps;
        let end = (start + ps).min(self.candidates.len());
        let page_items = if start < end {
            self.candidates[start..end]
                .iter()
                .map(|c| CandidateItem {
                    text: c.text.clone(),
                    comment: None,
                    score: c.final_score,
                })
                .collect()
        } else {
            Vec::new()
        };

        KeyOutcome {
            handled,
            commit,
            preedit: self.preedit.clone(),
            candidate_state: CandidateState {
                preedit: self.preedit.clone(),
                candidates: page_items,
                highlighted_index: self.highlighted_in_page,
                page: self.page,
                has_next_page: end < self.candidates.len(),
                expanded: self.expanded,
                total_candidates: self.candidates.len(),
            },
        }
    }

    /// Two-stage pipeline:
    /// 1. L1 Lattice/Beam recall from `Dictionary` (< 1ms)
    /// 2. L2 Neural + N-gram reranking over Top-K sentences
    fn recompute_candidates(&mut self) {
        self.page = 0;
        self.highlighted_in_page = 0;

        let paths = segment_pinyin(&self.raw_input, 4);
        if paths.is_empty() {
            self.preedit = self.raw_input.clone();
            self.candidates.clear();
            return;
        }

        self.preedit = format_preedit(&paths[0]);

        let mut pool: Vec<RankedCandidate> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        let primary_is_full = paths[0].iter().all(|t| t.is_full_syllable);

        for (path_idx, tokens) in paths.iter().enumerate() {
            let path_penalty = -(path_idx as f32) * 0.4;
            let full_key = tokens
                .iter()
                .map(|t| t.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let norm = (tokens.len().max(1)) as f32;
            let all_full = tokens.iter().all(|t| t.is_full_syllable);

            // 1) Whole-span exact match (normalized to per-syllable scale + whole-word bonus).
            for entry in self.dict.lookup_exact(tokens).iter().take(36) {
                if seen.insert(entry.word.clone()) {
                    let boost = self.user_dict.boost_score(&entry.pinyin, &entry.word);
                    pool.push(RankedCandidate {
                        text: entry.word.clone(),
                        pinyin_key: entry.pinyin.clone(),
                        covers_all: true,
                        base_score: (entry.log_prob / norm) + boost + 1.5 + path_penalty,
                        final_score: 0.0,
                    });
                }
            }

            // 2) Initial-only abbreviation match (e.g., "nh" -> "你好").
            // Only activate when the primary segmentation is NOT already a full-syllable
            // sequence, so valid inputs like `shui` or `woshishui` are never hijacked by
            // accidental abbreviations like `sh` -> `时候` or `wssh` -> `网上生活`.
            if !primary_is_full && tokens.len() >= 2 && tokens.iter().any(|t| !t.is_full_syllable) {
                for entry in self.dict.lookup_abbr(tokens).iter().take(8) {
                    if seen.insert(entry.word.clone()) {
                        let boost = self.user_dict.boost_score(&entry.pinyin, &entry.word);
                        pool.push(RankedCandidate {
                            text: entry.word.clone(),
                            pinyin_key: entry.pinyin.clone(),
                            covers_all: true,
                            base_score: (entry.log_prob / norm) + boost + 0.6 + path_penalty,
                            final_score: 0.0,
                        });
                    }
                }
            }

            // 3) Full-sentence lattice beam search for multi-syllable input.
            // Skip degraded abbreviation paths when a clean full-syllable parse exists.
            if tokens.len() >= 2 && (!primary_is_full || all_full) {
                for (sentence, lattice_score) in self.decode_sentence_beam(tokens, 10) {
                    if seen.insert(sentence.clone()) {
                        let boost = self.user_dict.boost_score(&full_key, &sentence);
                        pool.push(RankedCandidate {
                            text: sentence,
                            pinyin_key: full_key.clone(),
                            covers_all: true,
                            base_score: (lattice_score / norm) + boost + path_penalty,
                            final_score: 0.0,
                        });
                    }
                }
            }

            // 4) Single-syllable prefix candidates while mid-syllable.
            if tokens.len() == 1 && !tokens[0].is_full_syllable {
                for entry in self.dict.lookup_prefix_single(&tokens[0].text, 10) {
                    if seen.insert(entry.word.clone()) {
                        pool.push(RankedCandidate {
                            text: entry.word,
                            pinyin_key: entry.pinyin,
                            covers_all: true,
                            base_score: entry.log_prob - 0.5 + path_penalty,
                            final_score: 0.0,
                        });
                    }
                }
            }
        }

        // Prefix partial-word fallback (first token matches) so user can commit progressively.
        if let Some(first_token) = paths[0].first() {
            if paths[0].len() > 1 {
                for entry in self.dict.lookup_exact(std::slice::from_ref(first_token)).iter().take(5) {
                    if seen.insert(entry.word.clone()) {
                        pool.push(RankedCandidate {
                            text: entry.word.clone(),
                            pinyin_key: entry.pinyin.clone(),
                            covers_all: false,
                            base_score: entry.log_prob - 3.0,
                            final_score: 0.0,
                        });
                    }
                }
            }
        }

        // Keep top 40 so the expanded candidate grid has rich choices.
        pool.sort_by(|a, b| {
            b.covers_all
                .cmp(&a.covers_all)
                .then_with(|| b.base_score.total_cmp(&a.base_score))
        });
        pool.truncate(40);

        // L2: Neural + N-gram reranking for multi-character candidates or when context exists.
        let context = self.user_dict.context();
        let should_rerank = paths[0].len() >= 2 || !context.is_empty();
        if should_rerank && !pool.is_empty() {
            let texts: Vec<&str> = pool.iter().map(|c| c.text.as_str()).collect();
            let lm_scores = self.reranker.score_batch(context, &texts);
            for (cand, lm_s) in pool.iter_mut().zip(lm_scores) {
                cand.final_score = cand.base_score + lm_s * 1.2;
            }
        } else {
            for cand in &mut pool {
                cand.final_score = cand.base_score;
            }
        }

        pool.sort_by(|a, b| {
            b.covers_all
                .cmp(&a.covers_all)
                .then_with(|| b.final_score.total_cmp(&a.final_score))
        });
        self.candidates = pool;
    }

    /// Fast Viterbi-style beam decoder over token spans [i..j].
    fn decode_sentence_beam(&self, tokens: &[PinyinToken], beam_width: usize) -> Vec<(String, f32)> {
        let n = tokens.len();
        let mut dp: Vec<Vec<(String, f32)>> = vec![Vec::new(); n + 1];
        dp[0].push((String::new(), 0.0));

        for i in 0..n {
            if dp[i].is_empty() {
                continue;
            }
            let prev_states = dp[i].clone();
            let max_span = (i + 4).min(n);

            for j in (i + 1)..=max_span {
                let span = &tokens[i..j];
                let exact = self.dict.lookup_exact(span);
                let mut span_hits: Vec<(&str, f32)> = exact
                    .iter()
                    .take(4)
                    .map(|e| {
                        // Prefer multi-character words over character-by-character splits.
                        let word_bonus = ((j - i) as f32 - 1.0) * 1.1;
                        (e.word.as_str(), e.log_prob + word_bonus)
                    })
                    .collect();

                if span_hits.is_empty() && span.len() == 1 && !span[0].is_full_syllable {
                    // Graceful handling for trailing incomplete syllable.
                    let pref = self.dict.lookup_prefix_single(&span[0].text, 2);
                    for e in pref {
                        for (prev_s, prev_score) in &prev_states {
                            let mut next_s = prev_s.clone();
                            next_s.push_str(&e.word);
                            dp[j].push((next_s, prev_score + e.log_prob - 1.5));
                        }
                    }
                    continue;
                }

                if span_hits.is_empty() && span.len() == 1 {
                    span_hits.push((span[0].text.as_str(), -12.0));
                }

                for (word, score) in span_hits {
                    for (prev_s, prev_score) in &prev_states {
                        let mut next_s = prev_s.clone();
                        next_s.push_str(word);
                        dp[j].push((next_s, prev_score + score));
                    }
                }
            }

            for j in (i + 1)..=max_span {
                if dp[j].len() > beam_width * 2 {
                    dp[j].sort_by(|a, b| b.1.total_cmp(&a.1));
                    dp[j].truncate(beam_width);
                }
            }
        }

        let mut finished = dp[n].clone();
        finished.sort_by(|a, b| b.1.total_cmp(&a.1));
        finished.truncate(beam_width);
        finished
    }
}

impl Default for LutraEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_phrases_and_full_sentences() {
        let mut engine = LutraEngine::new();

        let cands = engine.query("xiaoshuita");
        assert!(!cands.is_empty());
        assert_eq!(cands[0].text, "小水獭");

        let cands = engine.query("shenjingwangluo");
        assert_eq!(cands[0].text, "神经网络");

        let cands = engine.query("womenxuyaoanquandeshurufa");
        assert!(!cands.is_empty());
        assert_eq!(cands[0].text, "我们需要安全的输入法");
    }

    #[test]
    fn test_key_is_pure_and_selection_commits() {
        let mut engine = LutraEngine::new();
        let mods = Modifiers::default();

        assert!(engine.test_key(0x4E, Some('n'), mods));
        assert!(!engine.is_composing()); // test_key must NOT mutate state!

        for ch in ['n', 'i', 'h', 'a', 'o'] {
            let out = engine.process_key(0, Some(ch), mods);
            assert!(out.handled);
            assert!(out.commit.is_none());
        }
        assert!(engine.is_composing());

        let committed = engine.process_key(vk::SPACE, Some(' '), mods);
        assert!(committed.handled);
        assert_eq!(committed.commit.as_deref(), Some("你好"));
        assert!(!engine.is_composing());
    }
}
