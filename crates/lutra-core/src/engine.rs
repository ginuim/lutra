//! Core Lutra IME decoding & editing state machine.
//!
//! Strictly separates read-only key testing (`test_key`, matching TSF `OnTestKeyDown`)
//! from mutating key execution (`process_key`, matching TSF `OnKeyDown`).

use std::collections::HashSet;
use std::path::Path;

use lutra_protocol::{CandidateItem, CandidateState, Modifiers};

use crate::config::LutraConfig;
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
    /// Number of leading tokens in `paths[0]` consumed by a partial prefix candidate
    /// (0 when `covers_all` is true).
    consumed_tokens: usize,
    base_score: f32,
    final_score: f32,
}

/// A loaded, active overlay dictionary pack (e.g. 泰康词库, 部门词库).
#[derive(Debug)]
pub struct LoadedOverlay {
    pub id: String,
    pub weight: f32,
    pub dict: Dictionary,
}

pub struct LutraEngine {
    dict: Dictionary,
    overlays: Vec<LoadedOverlay>,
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
    /// Accumulated `(pinyin_key, text)` pieces during a progressive multi-step commit
    /// (e.g. `chendong` -> pick `陈`, then `董` => auto-learn `("chen dong", "陈董")`).
    pending_phrase_pinyin: Vec<String>,
    pending_phrase_text: String,
    /// Last completed Chinese commit in the current unbroken typing flow, so adjacent
    /// manual selections (e.g. `chen`->`陈` immediately followed by `dong`->`董`) also learn.
    last_commit: Option<(String, String)>,
    /// Smart quote pairing states for Chinese punctuation (`“`/`”` and `‘`/`’`).
    open_double_quote: bool,
    open_single_quote: bool,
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
            + self
                .overlays
                .iter()
                .map(|o| o.dict.entry_count())
                .sum::<usize>()
    }

    pub fn base_dict_entry_count(&self) -> usize {
        self.dict.entry_count()
    }

    pub fn active_overlay_count(&self) -> usize {
        self.overlays.len()
    }

    pub fn dictionary(&self) -> &Dictionary {
        &self.dict
    }

    /// Replace active overlay dictionaries immediately (hot-reload).
    pub fn set_overlays(&mut self, overlays: Vec<LoadedOverlay>) {
        self.overlays = overlays;
        if self.is_composing() {
            self.recompute_candidates();
        }
    }

    /// Reload all enabled overlay dictionary packs listed in `config` from `dicts_dir`.
    /// Returns warning strings for any pack that failed to load (without aborting other packs).
    pub fn reload_overlays(&mut self, config: &LutraConfig, dicts_dir: &Path) -> Vec<String> {
        let mut loaded = Vec::new();
        let mut warnings = Vec::new();
        for pack in &config.dictionaries {
            if !pack.enabled {
                continue;
            }
            let path = pack.resolve_path(dicts_dir);
            match Dictionary::load_binary_file(&path) {
                Ok(dict) => loaded.push(LoadedOverlay {
                    id: pack.id.clone(),
                    weight: pack.weight,
                    dict,
                }),
                Err(err) => warnings.push(format!(
                    "failed to load overlay dict '{}' ({}): {err}",
                    pack.name,
                    path.display()
                )),
            }
        }
        self.set_overlays(loaded);
        warnings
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
            overlays: Vec::new(),
            user_dict: UserDictionary::new(),
            reranker,
            chinese_mode: true,
            raw_input: String::new(),
            candidates: Vec::new(),
            preedit: String::new(),
            page: 0,
            highlighted_in_page: 0,
            expanded: false,
            pending_phrase_pinyin: Vec::new(),
            pending_phrase_text: String::new(),
            last_commit: None,
            open_double_quote: true,
            open_single_quote: true,
        }
    }

    pub fn dictionary_mut(&mut self) -> &mut Dictionary {
        &mut self.dict
    }

    pub fn set_chinese_mode(&mut self, enabled: bool) {
        self.chinese_mode = enabled;
        if !enabled {
            self.reset();
            self.last_commit = None;
            self.open_double_quote = true;
            self.open_single_quote = true;
        }
    }

    pub fn is_chinese_mode(&self) -> bool {
        self.chinese_mode
    }

    pub fn set_sensitive_mode(&mut self, sensitive: bool) {
        self.user_dict.set_sensitive_mode(sensitive);
        if sensitive {
            self.pending_phrase_pinyin.clear();
            self.pending_phrase_text.clear();
            self.last_commit = None;
        }
    }

    pub fn is_composing(&self) -> bool {
        !self.raw_input.is_empty()
    }

    pub fn clear_context(&mut self) {
        self.user_dict.clear_context();
        self.last_commit = None;
        self.open_double_quote = true;
        self.open_single_quote = true;
    }

    /// Break consecutive commit phrase-pairing (call on non-Chinese navigation/punctuation keys).
    pub fn break_phrase_chain(&mut self) {
        self.last_commit = None;
    }

    pub fn reset(&mut self) {
        self.raw_input.clear();
        self.candidates.clear();
        self.preedit.clear();
        self.page = 0;
        self.highlighted_in_page = 0;
        self.expanded = false;
        self.pending_phrase_pinyin.clear();
        self.pending_phrase_text.clear();
    }

    /// Handle a solo `Shift` key tap (pressed and released without any chorded key):
    /// - While composing: commit the raw ASCII input verbatim and switch to English mode.
    /// - While idle: toggle between Chinese (`中`) and English (`En`) mode.
    pub fn handle_shift_tap(&mut self) -> KeyOutcome {
        if self.is_composing() {
            let raw = std::mem::take(&mut self.raw_input);
            self.reset();
            self.last_commit = None;
            self.chinese_mode = false;
            self.outcome(true, Some(raw))
        } else {
            let next = !self.chinese_mode;
            self.set_chinese_mode(next);
            self.outcome(true, None)
        }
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
            if self.is_composing()
                && !modifiers.shift
                && (ch == '\'' || ('1'..='5').contains(&ch) || ch == '-' || ch == '=')
            {
                return true;
            }
            if is_chinese_punct(ch) {
                return true;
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

            if self.is_composing() && !modifiers.shift && ('1'..='5').contains(&ch) {
                let col = (ch as usize) - ('1' as usize);
                let row_start = if self.expanded {
                    (self.highlighted_in_page / PAGE_SIZE) * PAGE_SIZE
                } else {
                    0
                };
                let idx = row_start + col;
                if idx < self.current_page_len() {
                    let commit = self.select_in_page(idx);
                    return self.outcome(true, commit);
                }
                return self.outcome(true, None);
            }

            if self.is_composing() && !modifiers.shift && ch == '-' {
                self.prev_page();
                return self.outcome(true, None);
            }
            if self.is_composing() && !modifiers.shift && ch == '=' {
                self.next_page();
                return self.outcome(true, None);
            }

            // Convert ASCII punctuation to full-width Chinese punctuation in Chinese mode.
            // If composing, commit the highlighted candidate first, then append the symbol.
            if is_chinese_punct(ch) {
                let mut combined = if self.is_composing() {
                    self.select_in_page(self.highlighted_in_page)
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                if let Some(punct) =
                    consume_chinese_punct(ch, &mut self.open_double_quote, &mut self.open_single_quote)
                {
                    combined.push_str(punct);
                }
                self.last_commit = None;
                return self.outcome(true, Some(combined));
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
                    self.last_commit = None;
                    self.outcome(true, None)
                }
            }
            vk::RETURN => {
                let raw = std::mem::take(&mut self.raw_input);
                self.reset();
                self.last_commit = None;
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
            vk::LEFT => {
                let ps = self.active_page_size();
                if self.highlighted_in_page > 0 {
                    self.highlighted_in_page -= 1;
                } else if self.page > 0 {
                    self.page -= 1;
                    self.highlighted_in_page = ps - 1;
                }
                self.outcome(true, None)
            }
            vk::RIGHT => {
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
            vk::UP => {
                if self.expanded {
                    if self.highlighted_in_page >= PAGE_SIZE {
                        self.highlighted_in_page -= PAGE_SIZE;
                    } else if self.page > 0 {
                        let col = self.highlighted_in_page % PAGE_SIZE;
                        self.page -= 1;
                        self.highlighted_in_page = (EXPANDED_PAGE_SIZE - PAGE_SIZE) + col;
                    } else {
                        let col = self.highlighted_in_page % PAGE_SIZE;
                        self.expanded = false;
                        self.page = 0;
                        let page_len = self.current_page_len();
                        self.highlighted_in_page = col.min(page_len.saturating_sub(1));
                    }
                } else if self.page > 0 {
                    let col = self.highlighted_in_page;
                    self.page -= 1;
                    let page_len = self.current_page_len();
                    self.highlighted_in_page = col.min(page_len.saturating_sub(1));
                }
                self.outcome(true, None)
            }
            vk::DOWN => {
                if !self.expanded {
                    if self.candidates.len() > PAGE_SIZE {
                        let abs_idx = self.page * PAGE_SIZE + self.highlighted_in_page;
                        self.expanded = true;
                        self.page = abs_idx / EXPANDED_PAGE_SIZE;
                        self.highlighted_in_page = abs_idx % EXPANDED_PAGE_SIZE;
                    }
                } else {
                    let page_len = self.current_page_len();
                    let col = self.highlighted_in_page % PAGE_SIZE;
                    let cur_row = self.highlighted_in_page / PAGE_SIZE;
                    let last_row = page_len.saturating_sub(1) / PAGE_SIZE;
                    if self.highlighted_in_page + PAGE_SIZE < page_len {
                        self.highlighted_in_page += PAGE_SIZE;
                    } else if cur_row < last_row {
                        self.highlighted_in_page = page_len - 1;
                    } else if (self.page + 1) * EXPANDED_PAGE_SIZE < self.candidates.len() {
                        self.page += 1;
                        let next_len = self.current_page_len();
                        self.highlighted_in_page = col.min(next_len.saturating_sub(1));
                    }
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
            if !cand.covers_all && cand.consumed_tokens > 0 {
                let paths = segment_pinyin(&self.raw_input, 1);
                if let Some(primary) = paths.first() {
                    let remaining =
                        consume_raw_prefix(&self.raw_input, primary, cand.consumed_tokens);
                    if !remaining.is_empty() {
                        if !cand.pinyin_key.is_empty() && is_cjk_word(&cand.text) {
                            self.pending_phrase_pinyin.push(cand.pinyin_key.clone());
                            self.pending_phrase_text.push_str(&cand.text);
                        }
                        self.last_commit = None;
                        let _ = self.user_dict.flush();
                        self.raw_input = remaining;
                        self.expanded = false;
                        self.recompute_candidates();
                        return Some(cand.text);
                    }
                }
            }

            // Finish composition: learn newly assembled user phrases!
            if !self.pending_phrase_pinyin.is_empty() {
                if !cand.pinyin_key.is_empty() && is_cjk_word(&cand.text) {
                    self.pending_phrase_pinyin.push(cand.pinyin_key.clone());
                    self.pending_phrase_text.push_str(&cand.text);
                    let combined_py = self.pending_phrase_pinyin.join(" ");
                    let combined_txt = self.pending_phrase_text.clone();
                    let char_len = combined_txt.chars().count();
                    if (2..=12).contains(&char_len) {
                        // Explicitly composed multi-step phrase (e.g. `chendong` -> 陈 + 董):
                        // give immediate strong weight so it surfaces at top next time.
                        self.user_dict
                            .record_user_phrase(&combined_py, &combined_txt, 2);
                    }
                }
                self.last_commit = None;
            } else if !cand.pinyin_key.is_empty() && is_cjk_word(&cand.text) {
                // Consecutive manual selections without interrupting keys
                // (e.g. `chen`->陈 immediately followed by `dong`->董 => `("chen dong", "陈董")`).
                if let Some((prev_py, prev_txt)) = self.last_commit.take() {
                    let combined_chars = prev_txt.chars().count() + cand.text.chars().count();
                    if (2..=4).contains(&combined_chars) {
                        let bi_py = format!("{prev_py} {}", cand.pinyin_key);
                        let bi_txt = format!("{prev_txt}{}", cand.text);
                        self.user_dict.record_user_phrase(&bi_py, &bi_txt, 1);
                    }
                }
                if cand.text.chars().count() <= 3 {
                    self.last_commit = Some((cand.pinyin_key.clone(), cand.text.clone()));
                } else {
                    self.last_commit = None;
                }
            } else {
                self.last_commit = None;
            }

            let _ = self.user_dict.flush();
            self.reset();
            Some(cand.text)
        } else {
            let raw = std::mem::take(&mut self.raw_input);
            self.reset();
            self.last_commit = None;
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
            let path_penalty = -(path_idx as f32) * 0.7;
            let full_key = tokens
                .iter()
                .map(|t| t.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let all_full = tokens.iter().all(|t| t.is_full_syllable);

            let exact_entries = self.dict.lookup_exact(tokens);
            let top_dict_log_prob = exact_entries
                .first()
                .map(|e| e.log_prob)
                .unwrap_or(-10.0);

            // 0) User-learned exact phrase recall (ensures custom phrases like "陈董"
            // that are absent from or deep in the base dictionary always surface!).
            for (word, _hits) in self.user_dict.lookup_exact(&full_key).into_iter().take(12) {
                if seen.insert(word.clone()) {
                    let boost = self.user_dict.boost_score(&full_key, &word);
                    let dict_log_prob = exact_entries
                        .iter()
                        .find(|e| e.word == word)
                        .map(|e| e.log_prob)
                        .unwrap_or(top_dict_log_prob - 0.25);
                    pool.push(RankedCandidate {
                        text: word,
                        pinyin_key: full_key.clone(),
                        covers_all: true,
                        consumed_tokens: 0,
                        base_score: dict_log_prob + boost + 1.5 + path_penalty,
                        final_score: 0.0,
                    });
                }
            }

            // 1) Whole-span exact match: active overlay packs first (so enterprise/domain
            // dicts like 泰康词库 rank reliably), then base dictionary.
            let base_log_total = (self.dict.total_freq().max(1.0) as f32).ln();
            for overlay in &self.overlays {
                let w = overlay.weight.clamp(0.2, 20.0);
                let domain_bonus = 1.2 + w.ln() * 1.4;
                for entry in overlay.dict.lookup_exact(tokens).iter().take(24) {
                    if seen.insert(entry.word.clone()) {
                        let boost = self.user_dict.boost_score(&entry.pinyin, &entry.word);
                        let norm_log_prob = (entry.freq * w).max(1.0).ln() - base_log_total;
                        pool.push(RankedCandidate {
                            text: entry.word.clone(),
                            pinyin_key: entry.pinyin.clone(),
                            covers_all: true,
                            consumed_tokens: 0,
                            base_score: norm_log_prob
                                + domain_bonus
                                + boost
                                + 1.5
                                + path_penalty,
                            final_score: 0.0,
                        });
                    }
                }
            }

            for entry in exact_entries.iter().take(36) {
                if seen.insert(entry.word.clone()) {
                    let boost = self.user_dict.boost_score(&entry.pinyin, &entry.word);
                    pool.push(RankedCandidate {
                        text: entry.word.clone(),
                        pinyin_key: entry.pinyin.clone(),
                        covers_all: true,
                        consumed_tokens: 0,
                        base_score: entry.log_prob + boost + 1.5 + path_penalty,
                        final_score: 0.0,
                    });
                }
            }

            // 2) Initial-only abbreviation match (e.g., "nh" -> "你好", "cd" -> "陈董").
            // Only activate when the primary segmentation is NOT already a full-syllable
            // sequence, so valid inputs like `shui` or `woshishui` are never hijacked by
            // accidental abbreviations like `sh` -> `时候` or `wssh` -> `网上生活`.
            if !primary_is_full && tokens.len() >= 2 && tokens.iter().any(|t| !t.is_full_syllable) {
                let abbr_key = tokens
                    .iter()
                    .filter_map(|t| t.text.chars().next())
                    .map(|c| c.to_ascii_lowercase().to_string())
                    .collect::<Vec<_>>()
                    .join(" ");
                for (py_key, word, _hits) in
                    self.user_dict.lookup_abbr(&abbr_key).into_iter().take(4)
                {
                    if seen.insert(word.clone()) {
                        let boost = self.user_dict.boost_score(&py_key, &word);
                        pool.push(RankedCandidate {
                            text: word,
                            pinyin_key: py_key,
                            covers_all: true,
                            consumed_tokens: 0,
                            base_score: -5.2 + boost + 0.8 + path_penalty,
                            final_score: 0.0,
                        });
                    }
                }
                for overlay in &self.overlays {
                    let w = overlay.weight.clamp(0.2, 20.0);
                    let domain_bonus = 1.0 + w.ln() * 1.2;
                    for entry in overlay.dict.lookup_abbr(tokens).iter().take(8) {
                        if seen.insert(entry.word.clone()) {
                            let boost = self.user_dict.boost_score(&entry.pinyin, &entry.word);
                            let norm_log_prob = (entry.freq * w).max(1.0).ln() - base_log_total;
                            pool.push(RankedCandidate {
                                text: entry.word.clone(),
                                pinyin_key: entry.pinyin.clone(),
                                covers_all: true,
                                consumed_tokens: 0,
                                base_score: norm_log_prob
                                    + domain_bonus
                                    + boost
                                    + 0.6
                                    + path_penalty,
                                final_score: 0.0,
                            });
                        }
                    }
                }
                for entry in self.dict.lookup_abbr(tokens).iter().take(8) {
                    if seen.insert(entry.word.clone()) {
                        let boost = self.user_dict.boost_score(&entry.pinyin, &entry.word);
                        pool.push(RankedCandidate {
                            text: entry.word.clone(),
                            pinyin_key: entry.pinyin.clone(),
                            covers_all: true,
                            consumed_tokens: 0,
                            base_score: entry.log_prob + boost + 0.6 + path_penalty,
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
                            consumed_tokens: 0,
                            base_score: lattice_score + boost + path_penalty,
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
                            consumed_tokens: 0,
                            base_score: entry.log_prob - 0.5 + path_penalty,
                            final_score: 0.0,
                        });
                    }
                }
            }
        }

        // Keep top 40 full-span candidates so the expanded candidate grid has rich choices.
        pool.sort_by(|a, b| b.base_score.total_cmp(&a.base_score));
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

        pool.sort_by(|a, b| b.final_score.total_cmp(&a.final_score));

        // Prefix partial-word fallback kept separately so full-span combinations never
        // crowd out progressive word/character commits (e.g., selecting 健 then 保通).
        let primary = &paths[0];
        if primary.len() > 1 {
            let mut prefix_pool: Vec<RankedCandidate> = Vec::new();
            if primary.len() > 2 {
                let p2_key = format!("{} {}", primary[0].text, primary[1].text);
                for (word, _hits) in self.user_dict.lookup_exact(&p2_key).into_iter().take(4) {
                    if seen.insert(word.clone()) {
                        let boost = self.user_dict.boost_score(&p2_key, &word);
                        prefix_pool.push(RankedCandidate {
                            text: word,
                            pinyin_key: p2_key.clone(),
                            covers_all: false,
                            consumed_tokens: 2,
                            base_score: -5.0 + boost - 1.5,
                            final_score: -5.0 + boost - 1.5,
                        });
                    }
                }
                for entry in self.dict.lookup_exact(&primary[..2]).iter().take(6) {
                    if seen.insert(entry.word.clone()) {
                        let boost = self.user_dict.boost_score(&entry.pinyin, &entry.word);
                        prefix_pool.push(RankedCandidate {
                            text: entry.word.clone(),
                            pinyin_key: entry.pinyin.clone(),
                            covers_all: false,
                            consumed_tokens: 2,
                            base_score: entry.log_prob + boost - 2.0,
                            final_score: entry.log_prob + boost - 2.0,
                        });
                    }
                }
            }
            for (word, _hits) in self
                .user_dict
                .lookup_exact(&primary[0].text)
                .into_iter()
                .take(6)
            {
                if seen.insert(word.clone()) {
                    let boost = self.user_dict.boost_score(&primary[0].text, &word);
                    prefix_pool.push(RankedCandidate {
                        text: word,
                        pinyin_key: primary[0].text.clone(),
                        covers_all: false,
                        consumed_tokens: 1,
                        base_score: -5.0 + boost - 2.5,
                        final_score: -5.0 + boost - 2.5,
                    });
                }
            }
            for entry in self
                .dict
                .lookup_exact(std::slice::from_ref(&primary[0]))
                .iter()
                .take(24)
            {
                if seen.insert(entry.word.clone()) {
                    let boost = self.user_dict.boost_score(&entry.pinyin, &entry.word);
                    prefix_pool.push(RankedCandidate {
                        text: entry.word.clone(),
                        pinyin_key: entry.pinyin.clone(),
                        covers_all: false,
                        consumed_tokens: 1,
                        base_score: entry.log_prob + boost - 3.0,
                        final_score: entry.log_prob + boost - 3.0,
                    });
                }
            }
            prefix_pool.sort_by(|a, b| {
                b.consumed_tokens
                    .cmp(&a.consumed_tokens)
                    .then_with(|| b.final_score.total_cmp(&a.final_score))
            });
            pool.extend(prefix_pool);
        }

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
                let mut span_hits: Vec<(String, f32)> = exact
                    .iter()
                    .take(4)
                    .map(|e| {
                        // Prefer multi-character words over character-by-character splits.
                        let word_bonus = ((j - i) as f32 - 1.0) * 1.1;
                        let boost = self.user_dict.boost_score(&e.pinyin, &e.word);
                        (e.word.clone(), e.log_prob + boost + word_bonus)
                    })
                    .collect();

                // Inject enabled overlay dictionary spans so enterprise terms (e.g. 泰康之家)
                // participate natively in full-sentence beam decoding.
                if !self.overlays.is_empty() {
                    let base_log_total = (self.dict.total_freq().max(1.0) as f32).ln();
                    let word_bonus = ((j - i) as f32 - 1.0) * 1.1;
                    for overlay in &self.overlays {
                        let w = overlay.weight.clamp(0.2, 20.0);
                        let domain_bonus = 1.2 + w.ln() * 1.4;
                        for e in overlay.dict.lookup_exact(span).iter().take(3) {
                            let norm_log_prob = (e.freq * w).max(1.0).ln() - base_log_total;
                            let boost = self.user_dict.boost_score(&e.pinyin, &e.word);
                            let score = norm_log_prob + domain_bonus + boost + word_bonus;
                            if let Some(existing) =
                                span_hits.iter_mut().find(|(word, _)| word == &e.word)
                            {
                                if score > existing.1 {
                                    existing.1 = score;
                                }
                            } else {
                                span_hits.push((e.word.clone(), score));
                            }
                        }
                    }
                }

                // Inject user-learned phrases for this span so custom words (e.g. 陈董)
                // also participate seamlessly inside full-sentence beam decoding.
                if span.len() >= 2 {
                    let span_key = span
                        .iter()
                        .map(|t| t.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let base_ref = exact.first().map(|e| e.log_prob).unwrap_or(-8.0);
                    let word_bonus = ((j - i) as f32 - 1.0) * 1.1;
                    for (uword, _hits) in self.user_dict.lookup_exact(&span_key).into_iter().take(2)
                    {
                        if !span_hits.iter().any(|(w, _)| w == &uword) {
                            let boost = self.user_dict.boost_score(&span_key, &uword);
                            span_hits.push((uword, base_ref + boost + word_bonus));
                        }
                    }
                }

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
                    span_hits.push((span[0].text.clone(), -12.0));
                }

                for (word, score) in &span_hits {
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

/// True when `word` contains at least one non-ASCII (CJK) character and no pure digits.
fn is_cjk_word(word: &str) -> bool {
    !word.is_empty() && word.chars().any(|c| !c.is_ascii())
}

/// Returns true for ASCII punctuation characters that map to full-width Chinese punctuation.
fn is_chinese_punct(ch: char) -> bool {
    matches!(
        ch,
        ',' | '.'
            | '?'
            | '!'
            | ':'
            | ';'
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '<'
            | '>'
            | '\\'
            | '^'
            | '_'
            | '$'
            | '`'
            | '~'
            | '"'
            | '\''
    )
}

/// Converts an ASCII punctuation character to its full-width Chinese equivalent,
/// advancing paired quote toggle states for `"` and `'`.
fn consume_chinese_punct(
    ch: char,
    open_dq: &mut bool,
    open_sq: &mut bool,
) -> Option<&'static str> {
    let out = match ch {
        ',' => "，",
        '.' => "。",
        '?' => "？",
        '!' => "！",
        ':' => "：",
        ';' => "；",
        '(' => "（",
        ')' => "）",
        '[' => "【",
        ']' => "】",
        '{' => "｛",
        '}' => "｝",
        '<' => "《",
        '>' => "》",
        '\\' => "、",
        '^' => "……",
        '_' => "——",
        '$' => "￥",
        '`' => "·",
        '~' => "～",
        '"' => {
            let q = if *open_dq { "“" } else { "”" };
            *open_dq = !*open_dq;
            q
        }
        '\'' => {
            let q = if *open_sq { "‘" } else { "’" };
            *open_sq = !*open_sq;
            q
        }
        _ => return None,
    };
    Some(out)
}

/// Strip the leading `count` tokens (and any adjacent apostrophe separators) from `raw`.
fn consume_raw_prefix(raw: &str, tokens: &[PinyinToken], count: usize) -> String {
    let mut pos = 0usize;
    let bytes = raw.as_bytes();
    for tok in tokens.iter().take(count) {
        while pos < bytes.len() && bytes[pos] == b'\'' {
            pos += 1;
        }
        let tbytes = tok.text.as_bytes();
        let mut ti = 0usize;
        while pos < bytes.len() && ti < tbytes.len() {
            if bytes[pos] == b'\'' {
                pos += 1;
                continue;
            }
            if bytes[pos].to_ascii_lowercase() == tbytes[ti] {
                pos += 1;
                ti += 1;
            } else {
                break;
            }
        }
    }
    while pos < bytes.len() && bytes[pos] == b'\'' {
        pos += 1;
    }
    raw[pos..].to_string()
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

    #[test]
    fn up_down_expand_collapse_and_grid_navigation() {
        let mut engine = LutraEngine::new();
        let mods = Modifiers::default();

        // Build a query with > PAGE_SIZE (5) candidates.
        for ch in "zhongguorenmin".chars() {
            engine.process_key(0, Some(ch), mods);
        }
        assert!(engine.candidates.len() > PAGE_SIZE);
        assert!(!engine.expanded);

        // Right moves horizontally by 1; Left moves back by 1.
        let r1 = engine.process_key(vk::RIGHT, None, mods);
        assert_eq!(r1.candidate_state.highlighted_index, 1);
        assert!(!r1.candidate_state.expanded);

        let l1 = engine.process_key(vk::LEFT, None, mods);
        assert_eq!(l1.candidate_state.highlighted_index, 0);

        // Down in compact mode expands the grid (preserving column 0).
        let d_expand = engine.process_key(vk::DOWN, None, mods);
        assert!(d_expand.candidate_state.expanded);
        assert_eq!(d_expand.candidate_state.highlighted_index, 0);

        // Right moves to column 1; Down moves down 1 row (+5 -> index 6).
        let r2 = engine.process_key(vk::RIGHT, None, mods);
        assert_eq!(r2.candidate_state.highlighted_index, 1);
        let d_row = engine.process_key(vk::DOWN, None, mods);
        assert_eq!(d_row.candidate_state.highlighted_index, 1 + PAGE_SIZE);

        // Up moves back up 1 row (-5 -> index 1).
        let u_row = engine.process_key(vk::UP, None, mods);
        assert_eq!(u_row.candidate_state.highlighted_index, 1);

        // Up on row 0, page 0 collapses back to compact mode (preserving column 1).
        let u_collapse = engine.process_key(vk::UP, None, mods);
        assert!(!u_collapse.candidate_state.expanded);
        assert_eq!(u_collapse.candidate_state.highlighted_index, 1);
    }

    #[test]
    fn progressive_commit_preserves_remaining_pinyin() {
        let paths = segment_pinyin("jian'bao'tong", 2);
        assert_eq!(consume_raw_prefix("jian'bao'tong", &paths[0], 1), "bao'tong");
        assert_eq!(consume_raw_prefix("jian'bao'tong", &paths[0], 2), "tong");
        assert_eq!(consume_raw_prefix("jianbaotong", &paths[0], 1), "baotong");

        let mut engine = LutraEngine::new();
        let mods = Modifiers::default();
        for ch in "bao'xian".chars() {
            engine.process_key(0, Some(ch), mods);
        }
        // Inject a synthetic partial-prefix candidate for the first syllable `bao` -> `保`.
        let partial_idx = engine
            .candidates
            .iter()
            .position(|c| !c.covers_all && c.consumed_tokens == 1);
        assert!(partial_idx.is_some(), "expected single-syllable prefix fallback");

        let idx = partial_idx.unwrap();
        let expected_word = engine.candidates[idx].text.clone();
        engine.page = idx / PAGE_SIZE;
        engine.highlighted_in_page = idx % PAGE_SIZE;

        let out = engine.process_key(vk::SPACE, Some(' '), mods);
        assert_eq!(out.commit.as_deref(), Some(expected_word.as_str()));
        assert!(engine.is_composing(), "remaining pinyin should stay active");
        assert_eq!(engine.raw_input, "xian");
    }

    #[test]
    fn expanded_digit_selection_follows_highlighted_row() {
        let mut engine = LutraEngine::new();
        let mods = Modifiers::default();

        for ch in "zhongguorenmin".chars() {
            engine.process_key(0, Some(ch), mods);
        }
        assert!(engine.candidates.len() >= PAGE_SIZE + 3);

        // Expand into 4x5 grid and move highlight down to row 1 (index 5).
        engine.process_key(vk::DOWN, None, mods);
        assert!(engine.expanded);
        engine.process_key(vk::DOWN, None, mods);
        assert_eq!(engine.highlighted_in_page, PAGE_SIZE);

        let expected = engine.candidates[PAGE_SIZE + 2].text.clone();
        // Pressing '3' on row 1 must select row 1 col 2 (index 7), not row 0 col 2 (index 2).
        let out = engine.process_key(0, Some('3'), mods);
        assert!(out.handled);
        assert_eq!(out.commit.as_deref(), Some(expected.as_str()));
    }

    #[test]
    fn shift_tap_commits_raw_while_composing_and_toggles_when_idle() {
        let mut engine = LutraEngine::new();
        let mods = Modifiers::default();

        assert!(engine.is_chinese_mode());
        for ch in "hello".chars() {
            engine.process_key(0, Some(ch), mods);
        }
        assert!(engine.is_composing());

        // Solo Shift while composing commits raw ASCII verbatim and switches to English mode.
        let out = engine.handle_shift_tap();
        assert!(out.handled);
        assert_eq!(out.commit.as_deref(), Some("hello"));
        assert!(!engine.is_composing());
        assert!(!engine.is_chinese_mode());

        // Solo Shift while idle toggles English -> Chinese -> English.
        let back_cn = engine.handle_shift_tap();
        assert!(back_cn.commit.is_none());
        assert!(engine.is_chinese_mode());

        let to_en = engine.handle_shift_tap();
        assert!(to_en.commit.is_none());
        assert!(!engine.is_chinese_mode());
    }

    #[test]
    fn learns_and_recalls_user_coined_phrase_progressive_and_adjacent() {
        let mut engine = LutraEngine::new();
        // Mirror real rime-ice: "董" ranks below top-4 single chars for "dong",
        // so beam search won't synthesize "陈董" until the user teaches it.
        engine.dictionary_mut().load_tsv_str(
            "chen\t陈\t5000\n\
             dong\t东\t9000\n\
             dong\t动\t8500\n\
             dong\t懂\t8000\n\
             dong\t冬\t7500\n\
             dong\t洞\t7000\n\
             dong\t董\t2000\n\
             chen dong\t陈东\t8000\n\
             wang\t王\t5000\n\
             zong\t总\t9000\n\
             zong\t综\t8500\n\
             zong\t纵\t8000\n\
             zong\t宗\t7500\n\
             zong\t棕\t2000\n",
            1.0,
        );
        engine.dictionary_mut().finalize();
        let mods = Modifiers::default();

        // Initially "陈董" is NOT in dictionary or beam candidates for "chendong".
        let before = engine.query("chendong");
        assert!(!before.iter().any(|c| c.text == "陈董"));
        engine.reset();

        // 1) User manually composes "陈董" progressively from "chendong":
        // pick "陈" (partial prefix), then pick "董" (completes phrase).
        for ch in "chendong".chars() {
            engine.process_key(0, Some(ch), mods);
        }
        let chen_idx = engine
            .candidates
            .iter()
            .position(|c| c.text == "陈")
            .expect("expected 陈 in prefix fallback");
        engine.page = chen_idx / PAGE_SIZE;
        engine.highlighted_in_page = chen_idx % PAGE_SIZE;
        let out1 = engine.process_key(vk::SPACE, Some(' '), mods);
        assert_eq!(out1.commit.as_deref(), Some("陈"));
        assert_eq!(engine.raw_input, "dong");

        let dong_idx = engine
            .candidates
            .iter()
            .position(|c| c.text == "董")
            .expect("expected 董 for remaining pinyin");
        engine.page = dong_idx / PAGE_SIZE;
        engine.highlighted_in_page = dong_idx % PAGE_SIZE;
        let out2 = engine.process_key(vk::SPACE, Some(' '), mods);
        assert_eq!(out2.commit.as_deref(), Some("董"));
        assert!(!engine.is_composing());

        // Immediately after progressive composition, "chendong" MUST recall "陈董" at #1!
        let after = engine.query("chendong");
        assert_eq!(after.first().map(|c| c.text.as_str()), Some("陈董"));

        // And full sentence "chendongnihao" should also leverage learned "陈董"!
        let sentence = engine.query("chendongnihao");
        assert!(
            sentence.iter().any(|c| c.text == "陈董你好"),
            "expected 陈董你好 in {:?}",
            sentence.iter().map(|c| &c.text).collect::<Vec<_>>()
        );
        engine.reset();

        // 2) Also verify adjacent separate commits ("wang"->王 then "zong"->棕 => "王棕").
        let wz_before = engine.query("wangzong");
        assert!(!wz_before.iter().any(|c| c.text == "王棕"));
        engine.reset();

        for ch in "wang".chars() {
            engine.process_key(0, Some(ch), mods);
        }
        let w_idx = engine.candidates.iter().position(|c| c.text == "王").unwrap();
        engine.page = w_idx / PAGE_SIZE;
        engine.highlighted_in_page = w_idx % PAGE_SIZE;
        engine.process_key(vk::SPACE, Some(' '), mods);

        for ch in "zong".chars() {
            engine.process_key(0, Some(ch), mods);
        }
        let z_idx = engine.candidates.iter().position(|c| c.text == "棕").unwrap();
        engine.page = z_idx / PAGE_SIZE;
        engine.highlighted_in_page = z_idx % PAGE_SIZE;
        engine.process_key(vk::SPACE, Some(' '), mods);

        let wz = engine.query("wangzong");
        assert!(
            wz.iter().any(|c| c.text == "王棕"),
            "expected 王棕 after consecutive picks, got {:?}",
            wz.iter().map(|c| &c.text).collect::<Vec<_>>()
        );
    }

    #[test]
    fn imports_and_hot_toggles_enterprise_overlay_dictionary() {
        let tmp_dir = std::env::temp_dir().join(format!("lutra_overlay_test_{}", std::process::id()));
        let dicts_dir = tmp_dir.join("dicts");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let mut engine = LutraEngine::new();
        // Seed single chars needed to auto-derive pinyin for a plain-text Chinese word list.
        engine.dictionary_mut().load_tsv_str(
            "tai\t泰\t8000\n\
             kang\t康\t8000\n\
             zhi\t之\t8000\n\
             jia\t家\t8000\n\
             jian\t健\t8000\n\
             bao\t保\t8000\n\
             tong\t通\t8000\n",
            1.0,
        );
        engine.dictionary_mut().finalize();

        // Plain UTF-8 word list + TSV mixed format (mimicking enterprise Taikang lexicon).
        let src_path = tmp_dir.join("taikang.txt");
        std::fs::write(
            &src_path,
            "\u{FEFF}# 泰康企业词库\n\
             泰康之家\n\
             健保通\t9000\n\
             xing fu you yue\t幸福有约\t8500\n",
        )
        .unwrap();

        let mut cfg = LutraConfig::default();
        let meta = cfg
            .import_dict_pack(
                &src_path,
                &dicts_dir,
                engine.dictionary(),
                Some("泰康词库"),
                Some("企业词库"),
                2.5,
            )
            .unwrap();
        assert_eq!(meta.name, "泰康词库");
        assert_eq!(meta.entry_count, 3);
        assert_eq!(meta.sha256.len(), 64);

        // Reload with pack enabled -> all 3 terms should rank #1 & work via initials and sentences.
        let warns = engine.reload_overlays(&cfg, &dicts_dir);
        assert!(warns.is_empty());
        assert_eq!(engine.active_overlay_count(), 1);
        assert_eq!(
            engine.query("taikangzhijia").first().map(|c| c.text.as_str()),
            Some("泰康之家")
        );
        assert_eq!(
            engine.query("jianbaotong").first().map(|c| c.text.as_str()),
            Some("健保通")
        );
        assert_eq!(
            engine.query("xingfuyouyue").first().map(|c| c.text.as_str()),
            Some("幸福有约")
        );
        assert!(engine
            .query("tkzj")
            .iter()
            .any(|c| c.text == "泰康之家"));
        assert!(engine
            .query("womentaikangzhijia")
            .iter()
            .any(|c| c.text.contains("泰康之家")));

        // Disable pack -> hot reload removes overlay candidates immediately.
        assert!(cfg.set_dict_enabled(&meta.id, false));
        let warns2 = engine.reload_overlays(&cfg, &dicts_dir);
        assert!(warns2.is_empty());
        assert_eq!(engine.active_overlay_count(), 0);
        assert!(!engine
            .query("xingfuyouyue")
            .iter()
            .any(|c| c.text == "幸福有约"));

        // Delete pack -> file removed cleanly.
        let pack_file = meta.resolve_path(&dicts_dir);
        assert!(pack_file.exists());
        assert!(cfg.remove_dict_pack(&meta.id, &dicts_dir));
        assert!(!pack_file.exists());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn converts_chinese_punctuation_and_preserves_english_mode() {
        let mut engine = LutraEngine::new();
        let mods = Modifiers::default();
        let shift = Modifiers {
            shift: true,
            ctrl: false,
            alt: false,
        };

        // Idle Chinese mode converts ASCII punctuation to full-width symbols.
        assert_eq!(engine.process_key(0, Some(','), mods).commit.as_deref(), Some("，"));
        assert_eq!(engine.process_key(0, Some('.'), mods).commit.as_deref(), Some("。"));
        assert_eq!(engine.process_key(0, Some('?'), shift).commit.as_deref(), Some("？"));
        assert_eq!(engine.process_key(0, Some('!'), shift).commit.as_deref(), Some("！"));
        assert_eq!(engine.process_key(0, Some(':'), shift).commit.as_deref(), Some("："));
        assert_eq!(engine.process_key(0, Some(';'), mods).commit.as_deref(), Some("；"));
        assert_eq!(engine.process_key(0, Some('('), shift).commit.as_deref(), Some("（"));
        assert_eq!(engine.process_key(0, Some(')'), shift).commit.as_deref(), Some("）"));
        assert_eq!(engine.process_key(0, Some('['), mods).commit.as_deref(), Some("【"));
        assert_eq!(engine.process_key(0, Some(']'), mods).commit.as_deref(), Some("】"));
        assert_eq!(engine.process_key(0, Some('<'), shift).commit.as_deref(), Some("《"));
        assert_eq!(engine.process_key(0, Some('>'), shift).commit.as_deref(), Some("》"));
        assert_eq!(engine.process_key(0, Some('\\'), mods).commit.as_deref(), Some("、"));
        assert_eq!(engine.process_key(0, Some('^'), shift).commit.as_deref(), Some("……"));
        assert_eq!(engine.process_key(0, Some('_'), shift).commit.as_deref(), Some("——"));
        assert_eq!(engine.process_key(0, Some('$'), shift).commit.as_deref(), Some("￥"));
        assert_eq!(engine.process_key(0, Some('`'), mods).commit.as_deref(), Some("·"));
        assert_eq!(engine.process_key(0, Some('~'), shift).commit.as_deref(), Some("～"));

        // Paired quotes alternate open/close and test_key stays pure.
        assert!(engine.test_key(0, Some('"'), shift));
        assert_eq!(engine.process_key(0, Some('"'), shift).commit.as_deref(), Some("“"));
        assert_eq!(engine.process_key(0, Some('"'), shift).commit.as_deref(), Some("”"));
        assert_eq!(engine.process_key(0, Some('\''), mods).commit.as_deref(), Some("‘"));
        assert_eq!(engine.process_key(0, Some('\''), mods).commit.as_deref(), Some("’"));

        // While composing, punctuation commits highlighted candidate + full-width symbol.
        for ch in "nihao".chars() {
            engine.process_key(0, Some(ch), mods);
        }
        let out = engine.process_key(0, Some(','), mods);
        assert!(out.handled);
        assert_eq!(out.commit.as_deref(), Some("你好，"));
        assert!(!engine.is_composing());

        // Shift + '-' ('_') while composing commits candidate + "——" instead of paginating.
        for ch in "nihao".chars() {
            engine.process_key(0, Some(ch), mods);
        }
        let dash_out = engine.process_key(vk::OEM_MINUS, Some('_'), shift);
        assert_eq!(dash_out.commit.as_deref(), Some("你好——"));

        // Apostrophe while composing remains syllable separator.
        for ch in "xi'an".chars() {
            let o = engine.process_key(0, Some(ch), mods);
            assert!(o.handled);
            assert!(o.commit.is_none());
        }
        assert!(engine.is_composing());
        assert_eq!(engine.raw_input, "xi'an");
        engine.reset();

        // English mode leaves punctuation unhandled (half-width passthrough).
        engine.set_chinese_mode(false);
        assert!(!engine.test_key(0, Some(','), mods));
        assert!(!engine.test_key(0, Some('.'), mods));
        assert!(!engine.test_key(0, Some('"'), shift));
    }

    #[test]
    fn single_syllable_outranks_split_two_char_word_and_beam_combo() {
        let mut engine = LutraEngine::new();
        engine.dictionary_mut().load_tsv_str(
            "xian\t先\t1662684\n\
             xian\t现\t1161139\n\
             xi\t西\t500000\n\
             an\t安\t400000\n\
             xi an\t西安\t55003\n\
             tao\t套\t478641\n\
             ta\t他\t17596473\n\
             o\t哦\t3563330\n",
            1.0,
        );
        engine.dictionary_mut().finalize();

        let xian = engine.query("xian");
        assert_eq!(xian.first().map(|c| c.text.as_str()), Some("先"));
        assert!(xian.iter().any(|c| c.text == "西安"));

        let xi_an = engine.query("xi'an");
        assert_eq!(xi_an.first().map(|c| c.text.as_str()), Some("西安"));

        let tao = engine.query("tao");
        assert_eq!(tao.first().map(|c| c.text.as_str()), Some("套"));
    }

    #[test]
    fn example_dict_templates_import_cleanly() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/dict");
        let mut base = Dictionary::with_builtin();
        base.load_tsv_str(
            "tai\t泰\t100\nkang\t康\t100\nzhi\t之\t100\njia\t家\t100\n\
             jian\t健\t100\nbao\t保\t100\ntong\t通\t100\nxing\t幸\t100\n\
             fu\t福\t100\nyou\t有\t100\nyue\t约\t100\nchang\t长\t100\n\
             shou\t寿\t100\nshi\t时\t100\ndai\t代\t100\nda\t大\t100\n\
             xiao\t小\t100\nshui\t水\t100\nta\t獭\t100\nshu\t输\t100\n\
             ru\t入\t100\nfa\t法\t100\nke\t客\t100\nhu\t户\t100\n\
             jing\t经\t100\nli\t理\t100\nfeng\t风\t100\nkong\t控\t100\n\
             ping\t评\t100\nshen\t审\t100\nhe\t合\t100\ngui\t规\t100\n\
             cha\t查\t100\n",
            1.0,
        );
        base.finalize();
        let char_map = base.char_to_primary_pinyin();

        let tsv = Dictionary::import_from_file_with_char_map(
            &root.join("lutra_dict_template.tsv"),
            &char_map,
            5000.0,
        )
        .unwrap();
        assert_eq!(tsv.entry_count(), 13);

        let txt = Dictionary::import_from_file_with_char_map(
            &root.join("lutra_dict_template.txt"),
            &char_map,
            5000.0,
        )
        .unwrap();
        assert_eq!(txt.entry_count(), 9);

        let yaml = Dictionary::import_from_file_with_char_map(
            &root.join("lutra_dict_template.dict.yaml"),
            &char_map,
            5000.0,
        )
        .unwrap();
        assert_eq!(yaml.entry_count(), 8);
    }
}
