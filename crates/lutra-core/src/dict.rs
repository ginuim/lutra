//! Compact in-memory pinyin lexicon supporting full pinyin, initial-only
//! abbreviations, and pluggable domain dictionaries (e.g., finance/internal terms).

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::pinyin::PinyinToken;

const BUILTIN_DICT_TSV: &str = include_str!("../data/base_dict.tsv");

#[derive(Debug, Clone)]
pub struct DictEntry {
    pub word: String,
    pub pinyin: String,
    pub freq: f32,
    /// Log-probability prior derived from frequency.
    pub log_prob: f32,
}

#[derive(Debug, Default)]
pub struct Dictionary {
    /// Exact space-separated pinyin -> sorted entries (highest freq first).
    exact: HashMap<String, Vec<DictEntry>>,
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

    /// Load an external TSV dictionary file (`pinyin\tword\tfreq`), optionally
    /// multiplying frequencies by `weight` (useful for boosting domain lexicons).
    pub fn load_tsv_file(&mut self, path: &Path, weight: f32) -> std::io::Result<usize> {
        let content = fs::read_to_string(path)?;
        let count = self.load_tsv_str(&content, weight);
        self.finalize();
        Ok(count)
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

            let pinyin = normalize_pinyin_key(raw_pinyin);
            if pinyin.is_empty() || word.is_empty() {
                continue;
            }
            let freq = (raw_freq * weight).max(1.0);
            self.total_freq += freq as f64;

            let entry = DictEntry {
                word: word.to_string(),
                pinyin: pinyin.clone(),
                freq,
                log_prob: 0.0,
            };

            self.exact.entry(pinyin.clone()).or_default().push(entry.clone());

            // Index multi-syllable words under initial-only abbreviations (e.g., "ni hao" -> "nh").
            if pinyin.contains(' ') {
                let abbr_key = make_abbr_key(&pinyin);
                if abbr_key.len() >= 2 {
                    self.abbr.entry(abbr_key).or_default().push(entry);
                }
            }
            loaded += 1;
        }
        loaded
    }

    /// Sort buckets by descending frequency and compute normalized log-probabilities.
    pub fn finalize(&mut self) {
        let norm = (self.total_freq.max(1.0) as f32).ln();
        for entries in self.exact.values_mut() {
            dedup_and_sort(entries, norm, 64);
        }
        for entries in self.abbr.values_mut() {
            dedup_and_sort(entries, norm, 24);
        }
    }

    /// Lookup exact full-pinyin entries for a slice of tokens.
    pub fn lookup_exact(&self, tokens: &[PinyinToken]) -> &[DictEntry] {
        if tokens.is_empty() {
            return &[];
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
        if tokens.len() < 2 {
            return &[];
        }
        let key: String = tokens
            .iter()
            .filter_map(|t| t.text.chars().next())
            .collect();
        self.abbr.get(&key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Lookup single-syllable prefix matches when the user is mid-syllable (e.g., `"sh"`).
    pub fn lookup_prefix_single(&self, prefix: &str, limit: usize) -> Vec<DictEntry> {
        if prefix.is_empty() {
            return Vec::new();
        }
        let mut matches: Vec<DictEntry> = self
            .exact
            .iter()
            .filter(|(k, _)| !k.contains(' ') && k.starts_with(prefix))
            .flat_map(|(_, v)| v.iter().take(3).cloned())
            .collect();
        matches.sort_by(|a, b| b.freq.total_cmp(&a.freq));
        matches.truncate(limit);
        matches
    }

    pub fn entry_count(&self) -> usize {
        self.exact.values().map(Vec::len).sum()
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
    // Keep highest frequency per word.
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
}
