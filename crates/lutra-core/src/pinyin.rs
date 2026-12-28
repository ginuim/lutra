//! Mandarin pinyin syllable table and DAG-based multi-path segmentation.
//!
//! Handles full pinyin (`nihao` -> `["ni", "hao"]`), ambiguous splits (`xian` ->
//! `["xian"]` and `["xi", "an"]`), explicit apostrophe separators (`xi'an`),
//! and initial-only abbreviations (`nh` -> `["n", "h"]`).

use std::collections::HashSet;
use std::sync::OnceLock;

/// A single token produced by pinyin segmentation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PinyinToken {
    pub text: String,
    /// True if this token is a complete valid Mandarin syllable; false if it is
    /// an initial/prefix (e.g., `zh`, `n`, `sh`) used for abbreviated matching.
    pub is_full_syllable: bool,
}

/// All standard Mandarin pinyin syllables (without tones, using `v` for `ü` where needed).
const VALID_SYLLABLES: &[&str] = &[
    "a", "ai", "an", "ang", "ao",
    "ba", "bai", "ban", "bang", "bao", "bei", "ben", "beng", "bi", "bian", "biao", "bie", "bin", "bing", "bo", "bu",
    "ca", "cai", "can", "cang", "cao", "ce", "cen", "ceng", "cha", "chai", "chan", "chang", "chao", "che", "chen", "cheng", "chi", "chong", "chou", "chu", "chua", "chuai", "chuan", "chuang", "chui", "chun", "chuo", "ci", "cong", "cou", "cu", "cuan", "cui", "cun", "cuo",
    "da", "dai", "dan", "dang", "dao", "de", "dei", "den", "deng", "di", "dia", "dian", "diao", "die", "ding", "diu", "dong", "dou", "du", "duan", "dui", "dun", "duo",
    "e", "ei", "en", "eng", "er",
    "fa", "fan", "fang", "fei", "fen", "feng", "fiao", "fo", "fou", "fu",
    "ga", "gai", "gan", "gang", "gao", "ge", "gei", "gen", "geng", "gong", "gou", "gu", "gua", "guai", "guan", "guang", "gui", "gun", "guo",
    "ha", "hai", "han", "hang", "hao", "he", "hei", "hen", "heng", "hong", "hou", "hu", "hua", "huai", "huan", "huang", "hui", "hun", "huo",
    "ji", "jia", "jian", "jiang", "jiao", "jie", "jin", "jing", "jiong", "jiu", "ju", "juan", "jue", "jun",
    "ka", "kai", "kan", "kang", "kao", "ke", "kei", "ken", "keng", "kong", "kou", "ku", "kua", "kuai", "kuan", "kuang", "kui", "kun", "kuo",
    "la", "lai", "lan", "lang", "lao", "le", "lei", "leng", "li", "lia", "lian", "liang", "liao", "lie", "lin", "ling", "liu", "lo", "long", "lou", "lu", "luan", "lue", "lun", "luo", "lv", "lve",
    "ma", "mai", "man", "mang", "mao", "me", "mei", "men", "meng", "mi", "mian", "miao", "mie", "min", "ming", "miu", "mo", "mou", "mu",
    "na", "nai", "nan", "nang", "nao", "ne", "nei", "nen", "neng", "ni", "nian", "niang", "niao", "nie", "nin", "ning", "niu", "nong", "nou", "nu", "nuan", "nue", "nun", "nuo", "nv", "nve",
    "o", "ou",
    "pa", "pai", "pan", "pang", "pao", "pei", "pen", "peng", "pi", "pian", "piao", "pie", "pin", "ping", "po", "pou", "pu",
    "qi", "qia", "qian", "qiang", "qiao", "qie", "qin", "qing", "qiong", "qiu", "qu", "quan", "que", "qun",
    "ran", "rang", "rao", "re", "ren", "reng", "ri", "rong", "rou", "ru", "rua", "ruan", "rui", "run", "ruo",
    "sa", "sai", "san", "sang", "sao", "se", "sen", "seng", "sha", "shai", "shan", "shang", "shao", "she", "shei", "shen", "sheng", "shi", "shou", "shu", "shua", "shuai", "shuan", "shuang", "shui", "shun", "shuo", "si", "song", "sou", "su", "suan", "sui", "sun", "suo",
    "ta", "tai", "tan", "tang", "tao", "te", "tei", "teng", "ti", "tian", "tiao", "tie", "ting", "tong", "tou", "tu", "tuan", "tui", "tun", "tuo",
    "wa", "wai", "wan", "wang", "wei", "wen", "weng", "wo", "wu",
    "xi", "xia", "xian", "xiang", "xiao", "xie", "xin", "xing", "xiong", "xiu", "xu", "xuan", "xue", "xun",
    "ya", "yan", "yang", "yao", "ye", "yi", "yin", "ying", "yo", "yong", "you", "yu", "yuan", "yue", "yun",
    "za", "zai", "zan", "zang", "zao", "ze", "zei", "zen", "zeng", "zha", "zhai", "zhan", "zhang", "zhao", "zhe", "zhei", "zhen", "zheng", "zhi", "zhong", "zhou", "zhu", "zhua", "zhuai", "zhuan", "zhuang", "zhui", "zhun", "zhuo", "zi", "zong", "zou", "zu", "zuan", "zui", "zun", "zuo",
];

fn syllable_set() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| VALID_SYLLABLES.iter().copied().collect())
}

fn prefix_set() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| {
        let mut set = HashSet::new();
        for &syl in VALID_SYLLABLES {
            for end in 1..syl.len() {
                set.insert(&syl[..end]);
            }
        }
        set
    })
}

pub fn is_valid_syllable(s: &str) -> bool {
    syllable_set().contains(s)
}

pub fn is_valid_prefix(s: &str) -> bool {
    prefix_set().contains(s) || is_valid_syllable(s)
}

/// Segment an ASCII pinyin string into up to `max_paths` ranked token sequences.
///
/// Paths with fewer tokens and more complete syllables are ranked first.
pub fn segment_pinyin(raw: &str, max_paths: usize) -> Vec<Vec<PinyinToken>> {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphabetic() || *c == '\'')
        .map(|c| c.to_ascii_lowercase())
        .collect();

    if cleaned.is_empty() {
        return Vec::new();
    }

    // Split on explicit apostrophe delimiters first and combine path products.
    let chunks: Vec<&str> = cleaned.split('\'').filter(|s| !s.is_empty()).collect();
    if chunks.is_empty() {
        return Vec::new();
    }

    let mut combined: Vec<(i32, Vec<PinyinToken>)> = vec![(0, Vec::new())];
    for chunk in chunks {
        let chunk_paths = segment_chunk(chunk, max_paths.max(4));
        if chunk_paths.is_empty() {
            continue;
        }
        let mut next_combined = Vec::new();
        for (base_cost, base_tokens) in &combined {
            for (c_cost, c_tokens) in &chunk_paths {
                let mut merged = base_tokens.clone();
                merged.extend(c_tokens.iter().cloned());
                next_combined.push((base_cost + c_cost, merged));
            }
        }
        next_combined.sort_by_key(|(cost, _)| *cost);
        next_combined.truncate(max_paths.max(4));
        combined = next_combined;
    }

    combined
        .into_iter()
        .take(max_paths)
        .map(|(_, tokens)| tokens)
        .collect()
}

/// Segment a contiguous alphabetic chunk using DP + beam pruning.
fn segment_chunk(chunk: &str, max_paths: usize) -> Vec<(i32, Vec<PinyinToken>)> {
    let bytes = chunk.as_bytes();
    let n = bytes.len();
    let max_syl_len = 6usize;

    // dp[i] holds top (cost, path) reaching byte offset i.
    let mut dp: Vec<Vec<(i32, Vec<PinyinToken>)>> = vec![Vec::new(); n + 1];
    dp[0].push((0, Vec::new()));

    for i in 0..n {
        if dp[i].is_empty() {
            continue;
        }
        let existing = dp[i].clone();
        let max_end = (i + max_syl_len).min(n);

        for end in (i + 1)..=max_end {
            let slice = &chunk[i..end];
            let (is_full, step_cost) = if is_valid_syllable(slice) {
                // Strongly prefer longer full syllables.
                (true, 10 - (slice.len() as i32))
            } else if slice.len() == 1 || (slice.len() == 2 && matches!(slice, "zh" | "ch" | "sh"))
            {
                // Allow initial-only abbreviation token (with penalty vs full syllables).
                if is_valid_prefix(slice) {
                    (false, 22)
                } else {
                    continue;
                }
            } else if end == n && is_valid_prefix(slice) {
                // Allow trailing incomplete syllable while user is mid-word.
                (false, 16 - (slice.len() as i32))
            } else {
                continue;
            };

            let token = PinyinToken {
                text: slice.to_string(),
                is_full_syllable: is_full,
            };

            for (prev_cost, prev_path) in &existing {
                let mut next_path = prev_path.clone();
                next_path.push(token.clone());
                dp[end].push((prev_cost + step_cost, next_path));
            }
        }

        // Beam prune ahead positions to keep segmentation O(N * beam).
        for end in (i + 1)..=max_end {
            if dp[end].len() > max_paths * 2 {
                dp[end].sort_by_key(|(c, _)| *c);
                dp[end].truncate(max_paths * 2);
            }
        }
    }

    let mut result = dp[n].clone();
    result.sort_by_key(|(c, _)| *c);
    result.truncate(max_paths);
    result
}

/// Format tokens into a readable preedit string like `ni'hao`.
pub fn format_preedit(tokens: &[PinyinToken]) -> String {
    tokens
        .iter()
        .map(|t| t.text.as_str())
        .collect::<Vec<_>>()
        .join("'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_full_sentence() {
        let paths = segment_pinyin("shenjingwangluo", 4);
        assert!(!paths.is_empty());
        let top: Vec<&str> = paths[0].iter().map(|t| t.text.as_str()).collect();
        assert_eq!(top, vec!["shen", "jing", "wang", "luo"]);
    }

    #[test]
    fn preserves_ambiguous_xian_and_respects_apostrophe() {
        let paths = segment_pinyin("xian", 4);
        let texts: Vec<Vec<&str>> = paths
            .iter()
            .map(|p| p.iter().map(|t| t.text.as_str()).collect())
            .collect();
        assert!(texts.contains(&vec!["xian"]));
        assert!(texts.contains(&vec!["xi", "an"]));

        let forced = segment_pinyin("xi'an", 4);
        let top: Vec<&str> = forced[0].iter().map(|t| t.text.as_str()).collect();
        assert_eq!(top, vec!["xi", "an"]);
    }

    #[test]
    fn supports_abbreviated_initials() {
        let paths = segment_pinyin("nh", 4);
        assert!(!paths.is_empty());
        let top: Vec<&str> = paths[0].iter().map(|t| t.text.as_str()).collect();
        assert_eq!(top, vec!["n", "h"]);
    }
}
