//! Compact in-memory pinyin lexicon supporting:
//! - Full pinyin exact matches (`ni hao` -> `你好`)
//! - Initial-only abbreviations (`nh` -> `你好`)
//! - Fast single-syllable prefix lookups (O(syllables), independent of total lexicon size)
//! - Loading Rime `.dict.yaml` files (e.g., `rime-ice` 雾凇拼音) and TSV lexicons
//! - Fast binary `.ltrd` serialization/deserialization for instant startup

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::pinyin::PinyinToken;

const BUILTIN_DICT_TSV: &str = include_str!("../data/base_dict.tsv");
const BINARY_MAGIC: &[u8; 4] = b"LTRD";
const BINARY_VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum DictError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("binary codec error: {0}")]
    Codec(#[from] bincode::Error),
    #[error("invalid binary dictionary: {0}")]
    InvalidFormat(&'static str),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DictEntry {
    pub word: String,
    pub pinyin: String,
    pub freq: f32,
    /// Log-probability prior derived from frequency.
    pub log_prob: f32,
}

#[derive(Debug, Serialize, Deserialize)]
struct BinaryDictPayload {
    total_freq: f64,
    exact: HashMap<String, Vec<DictEntry>>,
    single_syllables: HashMap<String, Vec<DictEntry>>,
    abbr: HashMap<String, Vec<DictEntry>>,
}

#[derive(Debug, Default)]
pub struct Dictionary {
    /// Exact space-separated pinyin -> sorted entries (highest freq first).
    exact: HashMap<String, Vec<DictEntry>>,
    /// Dedicated single-syllable index (at most ~410 keys) so prefix lookup
    /// stays sub-microsecond even with 300,000+ multi-word entries.
    single_syllables: HashMap<String, Vec<DictEntry>>,
    /// Initial-only key (e.g., `"nh"` for `"ni hao"`) -> sorted entries.
    abbr: HashMap<String, Vec<DictEntry>>,
    /// Total frequency mass for log-prob normalization.
    total_freq: f64,
}

impl Dictionary {
    /// Create a dictionary preloaded with the built-in starter lexicon.
    pub fn with_builtin() -> Self {
        let mut dict = Self::default();
        dict.load_tsv_str(BUILTIN_DICT_TSV, 1.0);
        dict.finalize();
        dict
    }

    /// Load a compiled binary `.ltrd` dictionary file.
    pub fn load_binary_file(path: &Path) -> Result<Self, DictError> {
        let bytes = fs::read(path)?;
        Self::from_binary_bytes(&bytes)
    }

    /// Save the finalized dictionary to a compact binary `.ltrd` file.
    pub fn save_binary_file(&self, path: &Path) -> Result<(), DictError> {
        let bytes = self.to_binary_bytes()?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        fs::write(path, bytes)?;
        Ok(())
    }

    pub fn to_binary_bytes(&self) -> Result<Vec<u8>, DictError> {
        let payload = BinaryDictPayload {
            total_freq: self.total_freq,
            exact: self.exact.clone(),
            single_syllables: self.single_syllables.clone(),
            abbr: self.abbr.clone(),
        };
        let encoded = bincode::serialize(&payload)?;
        let mut out = Vec::with_capacity(8 + encoded.len());
        out.extend_from_slice(BINARY_MAGIC);
        out.extend_from_slice(&BINARY_VERSION.to_le_bytes());
        out.extend_from_slice(&encoded);
        Ok(out)
    }

    pub fn from_binary_bytes(bytes: &[u8]) -> Result<Self, DictError> {
        if bytes.len() < 8 || &bytes[0..4] != BINARY_MAGIC {
            return Err(DictError::InvalidFormat("missing LTRD magic header"));
        }
        let ver = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        if ver != BINARY_VERSION {
            return Err(DictError::InvalidFormat("unsupported LTRD version"));
        }
        let payload: BinaryDictPayload = bincode::deserialize(&bytes[8..])?;
        Ok(Self {
            exact: payload.exact,
            single_syllables: payload.single_syllables,
            abbr: payload.abbr,
            total_freq: payload.total_freq,
        })
    }

    /// Load an external TSV dictionary file (`pinyin\tword\tfreq`), optionally
    /// multiplying frequencies by `weight` (useful for boosting domain lexicons).
    pub fn load_tsv_file(&mut self, path: &Path, weight: f32) -> std::io::Result<usize> {
        let content = fs::read_to_string(path)?;
        let count = self.load_tsv_str(&content, weight);
        self.finalize();
        Ok(count)
    }

    /// Load a Rime `.dict.yaml` dictionary file (e.g., `rime-ice` 雾凇拼音).
    ///
    /// Format after the YAML `...` terminator: `word<TAB>pinyin[<TAB>weight]`.
    pub fn load_rime_yaml_file(
        &mut self,
        path: &Path,
        weight: f32,
        min_freq: f32,
    ) -> std::io::Result<usize> {
        let content = fs::read_to_string(path)?;
        let count = self.load_rime_yaml_str(&content, weight, min_freq);
        Ok(count)
    }

    /// Parse Rime `.dict.yaml` content without finalizing yet (call `finalize()` after batch loads).
    pub fn load_rime_yaml_str(&mut self, content: &str, weight: f32, min_freq: f32) -> usize {
        let mut loaded = 0usize;
        let mut in_body = !content.contains("\n...");

        for line in content.lines() {
            let trimmed = line.trim();
            if !in_body {
                if trimmed == "..." {
                    in_body = true;
                }
                continue;
            }
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }

            let mut parts = trimmed.split('\t');
            let Some(word) = parts.next() else {
                continue;
            };
            let Some(raw_pinyin) = parts.next() else {
                continue;
            };
            let raw_freq_str = parts.next().map(str::trim).unwrap_or("100");
            // Skip percentage weights like "10%" or non-numeric metadata gracefully.
            let raw_freq: f32 = raw_freq_str
                .trim_end_matches('%')
                .parse::<f32>()
                .unwrap_or(100.0);

            if raw_freq < min_freq {
                continue;
            }

            if self.insert_raw(raw_pinyin, word.trim(), raw_freq * weight) {
                loaded += 1;
            }
        }
        loaded
    }

    /// Parse TSV lines (`pinyin<TAB>word<TAB>freq`) into the dictionary.
    pub fn load_tsv_str(&mut self, content: &str, weight: f32) -> usize {
        let mut loaded = 0usize;
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let mut parts = trimmed.split('\t');
            let Some(raw_pinyin) = parts.next() else {
                continue;
            };
            let Some(word) = parts.next() else {
                continue;
            };
            let raw_freq: f32 = parts
                .next()
                .and_then(|s| s.trim().parse::<f32>().ok())
                .unwrap_or(1000.0);

            if self.insert_raw(raw_pinyin, word.trim(), raw_freq * weight) {
                loaded += 1;
            }
        }
        loaded
    }

    fn insert_raw(&mut self, raw_pinyin: &str, word: &str, weighted_freq: f32) -> bool {
        let pinyin = normalize_pinyin_key(raw_pinyin);
        if pinyin.is_empty() || word.is_empty() {
            return false;
        }
        // Keep only standard ASCII lowercase pinyin keys.
        if !pinyin
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b' ')
        {
            return false;
        }

        let freq = weighted_freq.max(1.0);
        self.total_freq += freq as f64;

        let entry = DictEntry {
            word: word.to_string(),
            pinyin: pinyin.clone(),
            freq,
            log_prob: 0.0,
        };

        self.exact.entry(pinyin.clone()).or_default().push(entry.clone());

        if !pinyin.contains(' ') {
            self.single_syllables
                .entry(pinyin)
                .or_default()
                .push(entry);
        } else {
            // Index multi-syllable words under initial-only abbreviations (e.g., "ni hao" -> "nh").
            let abbr_key = make_abbr_key(&pinyin);
            if abbr_key.len() >= 2 && abbr_key.len() <= 6 {
                self.abbr.entry(abbr_key).or_default().push(entry);
            }
        }
        true
    }

    /// Sort buckets by descending frequency and compute normalized log-probabilities.
    pub fn finalize(&mut self) {
        let norm = (self.total_freq.max(1.0) as f32).ln();
        for entries in self.exact.values_mut() {
            dedup_and_sort(entries, norm, 48);
        }
        for entries in self.single_syllables.values_mut() {
            dedup_and_sort(entries, norm, 32);
        }
        for entries in self.abbr.values_mut() {
            dedup_and_sort(entries, norm, 16);
        }
    }

    /// Lookup exact full-pinyin entries for a slice of tokens.
    pub fn lookup_exact(&self, tokens: &[PinyinToken]) -> &[DictEntry] {
        if tokens.is_empty() {
            return &[];
        }
        if tokens.len() == 1 {
            return self
                .single_syllables
                .get(&tokens[0].text)
                .or_else(|| self.exact.get(&tokens[0].text))
                .map(Vec::as_slice)
                .unwrap_or(&[]);
        }
        let key = tokens
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        self.exact.get(&key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Lookup by initial-only abbreviation when any token is incomplete or abbreviated.
    pub fn lookup_abbr(&self, tokens: &[PinyinToken]) -> &[DictEntry] {
        if tokens.len() < 2 || tokens.len() > 6 {
            return &[];
        }
        let key: String = tokens
            .iter()
            .filter_map(|t| t.text.chars().next())
            .collect();
        self.abbr.get(&key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Lookup single-syllable prefix matches when the user is mid-syllable (e.g., `"sh"`).
    /// Scans only `single_syllables` (<= ~410 keys), remaining O(1) regardless of lexicon size.
    pub fn lookup_prefix_single(&self, prefix: &str, limit: usize) -> Vec<DictEntry> {
        if prefix.is_empty() {
            return Vec::new();
        }
        let mut matches: Vec<DictEntry> = self
            .single_syllables
            .iter()
            .filter(|(k, _)| k.starts_with(prefix))
            .flat_map(|(_, v)| v.iter().take(3).cloned())
            .collect();
        matches.sort_by(|a, b| b.freq.total_cmp(&a.freq));
        matches.truncate(limit);
        matches
    }

    pub fn total_freq(&self) -> f64 {
        self.total_freq
    }

    /// Build a reverse lookup table mapping each CJK character to its highest-frequency
    /// single-syllable pinyin in this dictionary (used to auto-generate pinyin when
    /// importing plain Chinese word lists such as `泰康之家`).
    pub fn char_to_primary_pinyin(&self) -> HashMap<char, String> {
        let mut best: HashMap<char, (f32, String)> = HashMap::new();
        for (syl, entries) in &self.single_syllables {
            for e in entries {
                let mut chars = e.word.chars();
                if let (Some(ch), None) = (chars.next(), chars.next()) {
                    if !ch.is_ascii() {
                        best.entry(ch)
                            .and_modify(|(bf, bs)| {
                                if e.freq > *bf {
                                    *bf = e.freq;
                                    *bs = syl.clone();
                                }
                            })
                            .or_insert_with(|| (e.freq, syl.clone()));
                    }
                }
            }
        }
        best.into_iter().map(|(c, (_, py))| (c, py)).collect()
    }

    /// Universal dictionary importer supporting:
    /// - Compiled binary `.ltrd` packs
    /// - Rime `.dict.yaml` / `.yaml`
    /// - TSV files (`pinyin<TAB>word[<TAB>freq]` OR `word<TAB>pinyin[<TAB>freq]` OR `word[<TAB>freq]`)
    /// - Plain text word lists (one Chinese phrase per line; pinyin auto-derived from `base_dict`)
    pub fn import_from_file(
        path: &Path,
        base_dict: &Dictionary,
        default_freq: f32,
    ) -> Result<Self, DictError> {
        let char_map = base_dict.char_to_primary_pinyin();
        Self::import_from_file_with_char_map(path, &char_map, default_freq)
    }

    /// Same as `import_from_file`, reusing a precomputed single-char pinyin table
    /// (ideal for background settings threads without locking `LutraEngine`).
    pub fn import_from_file_with_char_map(
        path: &Path,
        char_map: &HashMap<char, String>,
        default_freq: f32,
    ) -> Result<Self, DictError> {
        let bytes = fs::read(path)?;
        if bytes.len() >= 8 && &bytes[0..4] == BINARY_MAGIC {
            return Self::from_binary_bytes(&bytes);
        }

        let raw_text = String::from_utf8(bytes)
            .map_err(|_| DictError::InvalidFormat("file must be valid UTF-8 text or .ltrd"))?;
        let text = raw_text.strip_prefix('\u{FEFF}').unwrap_or(&raw_text);

        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let mut dict = Self::default();
        if file_name.ends_with(".yaml") || file_name.ends_with(".yml") || text.contains("\n...") {
            dict.load_rime_yaml_str(text, 1.0, 0.0);
        } else {
            dict.load_flexible_text_str(text, char_map, default_freq);
        }
        dict.finalize();
        Ok(dict)
    }

    /// Parse flexible TSV / plain text word lists (supports `pinyin\tword[\tfreq]`,
    /// `word\tpinyin[\tfreq]`, `word\tfreq`, or plain `word` per line with auto-pinyin).
    pub fn load_flexible_text_str(
        &mut self,
        content: &str,
        char_pinyin: &HashMap<char, String>,
        default_freq: f32,
    ) -> usize {
        let mut loaded = 0usize;
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
                continue;
            }

            let cols: Vec<&str> = if trimmed.contains('\t') {
                trimmed.split('\t').map(str::trim).collect()
            } else {
                // Support space-separated `word pinyin [freq]` or single `word`.
                let mut parts = trimmed.splitn(2, char::is_whitespace);
                let first = parts.next().unwrap_or("").trim();
                match parts.next().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(rest) => vec![first, rest],
                    None => vec![first],
                }
            };

            if cols.is_empty() || cols[0].is_empty() {
                continue;
            }

            let (pinyin_opt, word_opt, freq) = match cols.len() {
                1 => {
                    // Plain word per line: derive pinyin from base char map.
                    let word = cols[0];
                    (derive_pinyin_for_word(word, char_pinyin), Some(word), default_freq)
                }
                2 => {
                    let c0 = cols[0];
                    let c1 = cols[1];
                    if is_ascii_pinyin_field(c0) && !is_ascii_pinyin_field(c1) {
                        // `pinyin<TAB>word`
                        (Some(c0.to_string()), Some(c1), default_freq)
                    } else if !is_ascii_pinyin_field(c0) && is_ascii_pinyin_field(c1) {
                        // `word<TAB>pinyin`
                        (Some(c1.to_string()), Some(c0), default_freq)
                    } else if !is_ascii_pinyin_field(c0) {
                        // `word<TAB>freq` (plain word with weight)
                        let f = c1.trim_end_matches('%').parse::<f32>().unwrap_or(default_freq);
                        (derive_pinyin_for_word(c0, char_pinyin), Some(c0), f)
                    } else {
                        (None, None, default_freq)
                    }
                }
                _ => {
                    let c0 = cols[0];
                    let c1 = cols[1];
                    let f = cols[2]
                        .trim_end_matches('%')
                        .parse::<f32>()
                        .unwrap_or(default_freq);
                    if is_ascii_pinyin_field(c0) && !is_ascii_pinyin_field(c1) {
                        (Some(c0.to_string()), Some(c1), f)
                    } else if !is_ascii_pinyin_field(c0) && is_ascii_pinyin_field(c1) {
                        (Some(c1.to_string()), Some(c0), f)
                    } else {
                        (None, None, f)
                    }
                }
            };

            if let (Some(py), Some(word)) = (pinyin_opt, word_opt) {
                let normalized = if py.contains(' ') {
                    py
                } else {
                    // If user wrote concatenated pinyin like `taikang` in TSV, segment it into syllables.
                    let segs = crate::pinyin::segment_pinyin(&py, 1);
                    if let Some(first) = segs.first() {
                        first
                            .iter()
                            .map(|t| t.text.as_str())
                            .collect::<Vec<_>>()
                            .join(" ")
                    } else {
                        py
                    }
                };
                if self.insert_raw(&normalized, word, freq) {
                    loaded += 1;
                }
            }
        }
        loaded
    }

    pub fn entry_count(&self) -> usize {
        self.exact.values().map(Vec::len).sum()
    }

    pub fn unique_key_count(&self) -> usize {
        self.exact.len()
    }
}

fn is_ascii_pinyin_field(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphabetic() || b == b' ' || b == b'\'')
        && s.bytes().any(|b| b.is_ascii_alphabetic())
}

fn derive_pinyin_for_word(word: &str, char_pinyin: &HashMap<char, String>) -> Option<String> {
    let mut syllables = Vec::new();
    for ch in word.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if let Some(syl) = char_pinyin.get(&ch) {
            syllables.push(syl.as_str());
        } else {
            return None;
        }
    }
    if syllables.is_empty() {
        None
    } else {
        Some(syllables.join(" "))
    }
}

fn normalize_pinyin_key(raw: &str) -> String {
    raw.split_whitespace()
        .map(|s| s.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ")
}

fn make_abbr_key(normalized_pinyin: &str) -> String {
    normalized_pinyin
        .split(' ')
        .filter_map(|s| s.chars().next())
        .collect()
}

fn dedup_and_sort(entries: &mut Vec<DictEntry>, log_total: f32, max_keep: usize) {
    let mut best: HashMap<String, DictEntry> = HashMap::with_capacity(entries.len());
    for mut e in entries.drain(..) {
        e.log_prob = e.freq.ln() - log_total;
        best.entry(e.word.clone())
            .and_modify(|cur| {
                if e.freq > cur.freq {
                    *cur = e.clone();
                }
            })
            .or_insert(e);
    }
    let mut merged: Vec<DictEntry> = best.into_values().collect();
    merged.sort_by(|a, b| b.freq.total_cmp(&a.freq));
    merged.truncate(max_keep);
    *entries = merged;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pinyin::segment_pinyin;

    #[test]
    fn loads_builtin_and_matches_exact_and_abbr() {
        let dict = Dictionary::with_builtin();
        assert!(dict.entry_count() > 200);

        let paths = segment_pinyin("nihao", 2);
        let hits = dict.lookup_exact(&paths[0]);
        assert_eq!(hits[0].word, "你好");

        let abbr_paths = segment_pinyin("nh", 2);
        let abbr_hits = dict.lookup_abbr(&abbr_paths[0]);
        assert!(abbr_hits.iter().any(|e| e.word == "你好"));
    }

    #[test]
    fn parses_rime_yaml_and_roundtrips_binary() {
        let sample_yaml = r#"
---
name: sample
version: "1.0"
sort: by_weight
...
# comment line
中国	zhong guo	99000
人工智能	ren gong zhi neng	52000
冷门词	leng men ci	2
"#;
        let mut dict = Dictionary::default();
        let loaded = dict.load_rime_yaml_str(sample_yaml, 1.0, 10.0);
        assert_eq!(loaded, 2);
        dict.finalize();

        let bytes = dict.to_binary_bytes().unwrap();
        let restored = Dictionary::from_binary_bytes(&bytes).unwrap();
        assert_eq!(restored.entry_count(), 2);

        let paths = segment_pinyin("rengongzhineng", 2);
        let hits = restored.lookup_exact(&paths[0]);
        assert_eq!(hits[0].word, "人工智能");
    }
}
