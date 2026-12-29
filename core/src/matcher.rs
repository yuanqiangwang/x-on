//! Retrieval & ranking deep module — faithful Rust port of `src/matcher.ts`.
//!
//! Exposes `index`, `set_usage`, `search` (sorted indices into the app snapshot)
//! and `frequent` (frecency-ranked slice). All 7 tiers, MIN_PREFIX=2 gate,
//! tier-7 coverage gate, denoise fallback, CJK literal suppression and the
//! family/len/weight/tier sort key are identical to the TS implementation.

use std::collections::HashMap;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::pinyin;
use crate::usage::UsageEntry;
use crate::AppInfo;

const MIN_PREFIX: usize = 2;
const MIN_SUBSEQ_LEN: usize = 3;
const MIN_SUBSEQ_COVERAGE: f64 = 1.0 / 3.0;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn is_cjk(ch: char) -> bool {
    matches!(ch, '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}' | '\u{f900}'..='\u{faff}')
}

pub(crate) fn contains_cjk(s: &str) -> bool {
    s.chars().any(is_cjk)
}

/// JS `\s` whitespace set (includes BOM U+FEFF).
fn is_js_ws(ch: char) -> bool {
    ch.is_whitespace() || ch == '\u{feff}'
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

fn u16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

#[derive(Clone, Debug, Default)]
pub struct PinyinFields {
    pub full: String,
    pub init: String,
    pub words: String,
}

pub type SyllabizeFn = dyn Fn(&str) -> Vec<String> + Send + Sync;

pub(crate) fn compute_pinyin(name: &str, syllabize: &SyllabizeFn) -> PinyinFields {
    let mut full = String::new();
    let mut init = String::new();

    let mut cur_cjk: Option<bool> = None;
    let mut seg = String::new();
    let flush = |seg: &mut String, is_cjk_seg: bool, full: &mut String, init: &mut String| {
        if seg.is_empty() {
            return;
        }
        if is_cjk_seg {
            for syl in syllabize(seg) {
                full.push_str(&syl);
                if let Some(c) = syl.chars().next() {
                    init.push(c);
                }
            }
        } else {
            for ch in seg.chars() {
                if is_js_ws(ch) {
                    continue;
                }
                for lc in ch.to_lowercase() {
                    full.push(lc);
                    init.push(lc);
                }
            }
        }
        seg.clear();
    };

    for ch in name.chars() {
        let c = is_cjk(ch);
        if cur_cjk != Some(c) {
            flush(&mut seg, cur_cjk.unwrap_or(c), &mut full, &mut init);
            cur_cjk = Some(c);
        }
        seg.push(ch);
    }
    flush(&mut seg, cur_cjk.unwrap_or(false), &mut full, &mut init);

    PinyinFields {
        full,
        init,
        words: word_initials(name, syllabize),
    }
}

fn word_initials(name: &str, syllabize: &SyllabizeFn) -> String {
    let tokens: Vec<&str> = name
        .split(|c: char| is_js_ws(c) || c == '　' || c == '-')
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.len() < 2 {
        return String::new();
    }
    let mut out = String::new();
    for w in tokens {
        let Some(first) = w.chars().next() else { continue };
        if is_cjk(first) {
            let syls = syllabize(&first.to_string());
            let ch = syls
                .first()
                .and_then(|s| s.chars().next())
                .unwrap_or(first);
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        } else {
            for lc in first.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

fn is_subsequence(q: &str, s: &str) -> bool {
    let qchars: Vec<char> = q.chars().collect();
    if qchars.is_empty() {
        return true;
    }
    let mut i = 0usize;
    for c in s.chars() {
        if c == qchars[i] {
            i += 1;
        }
        if i == qchars.len() {
            return true;
        }
    }
    i == qchars.len()
}

fn prefix_or_exact(hay: &str, needle: &str) -> bool {
    if u16_len(needle) < MIN_PREFIX {
        return hay == needle;
    }
    hay.starts_with(needle)
}

fn subseq_key(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| !is_js_ws(*c)).collect()
}

fn passes_subseq_gate(q: &str, key: &str) -> bool {
    let ql = u16_len(q);
    let kl = u16_len(key);
    ql >= MIN_SUBSEQ_LEN && (ql as f64) >= (kl as f64) * MIN_SUBSEQ_COVERAGE
}

fn denoise_query(t: &str) -> String {
    static PUNC_SYM: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    static WS: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let punc = PUNC_SYM.get_or_init(|| Regex::new(r"[\p{P}\p{S}]").unwrap());
    let ws = WS.get_or_init(|| Regex::new(r"\s+").unwrap());
    let nfkc: String = t.nfkc().collect();
    let stripped = punc.replace_all(&nfkc, "");
    let collapsed = ws.replace_all(&stripped, " ");
    js_trim(&collapsed).to_lowercase()
}

pub fn frecency_weight(u: &UsageEntry, now_ms: i64) -> f64 {
    let age = (now_ms - u.last_used).max(0);
    let score: f64 = if age <= DAY_MS {
        100.0
    } else if age <= 7 * DAY_MS {
        80.0
    } else if age <= 30 * DAY_MS {
        60.0
    } else {
        40.0
    };
    score * ((u.count as f64) + 1.0).log2()
}

/// Descending frecency comparison. Shared by `frequent()` and the tie-break in
/// `search()` so both expose the same personal-order key (ADR 0002).
fn weight_cmp(a: f64, b: f64) -> std::cmp::Ordering {
    b.partial_cmp(&a).unwrap_or(std::cmp::Ordering::Equal)
}

#[derive(Clone, Debug)]
pub(crate) struct ScoredFields {
    pub tier: u32,
    pub len: usize,
    pub literal: bool,
}

/// Score one text field using the shared pinyin three-way matcher.
pub(crate) fn pinyin_fields(text: &str) -> PinyinFields {
    compute_pinyin(text, &|run: &str| pinyin::syllabize(run))
}

pub struct AppMatcher {
    syllabize: Box<SyllabizeFn>,
    apps: Vec<AppInfo>,
    idx: HashMap<String, Vec<PinyinFields>>,
    weights: HashMap<String, f64>,
    ranked: Vec<usize>,
}

impl Default for AppMatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl AppMatcher {
    pub fn new() -> Self {
        Self {
            syllabize: Box::new(|run: &str| pinyin::syllabize(run)),
            apps: Vec::new(),
            idx: HashMap::new(),
            weights: HashMap::new(),
            ranked: Vec::new(),
        }
    }

    pub fn with_syllabize<F: Fn(&str) -> Vec<String> + Send + Sync + 'static>(f: F) -> Self {
        Self {
            syllabize: Box::new(f),
            ..Self::new()
        }
    }

    pub fn apps(&self) -> &[AppInfo] {
        &self.apps
    }

    pub fn index(&mut self, apps: Vec<AppInfo>) {
        self.idx.clear();
        for a in &apps {
            let mut fields = vec![compute_pinyin(&a.name, &*self.syllabize)];
            for alias in &a.aliases {
                fields.push(compute_pinyin(alias, &*self.syllabize));
            }
            self.idx.insert(a.launch_path.clone(), fields);
        }
        self.ranked = (0..apps.len()).collect();
        self.apps = apps;
        self.rank();
    }

    pub fn set_usage_map(&mut self, usage: &HashMap<String, UsageEntry>, now_ms: i64) {
        self.weights.clear();
        for (path, u) in usage {
            if u.count > 0 {
                self.weights.insert(path.clone(), frecency_weight(u, now_ms));
            }
        }
        self.rank();
    }

    fn rank(&mut self) {
        let weights = &self.weights;
        self.ranked.sort_by(|&i, &j| {
            let wa = weights.get(&self.apps[i].launch_path).copied().unwrap_or(0.0);
            let wb = weights.get(&self.apps[j].launch_path).copied().unwrap_or(0.0);
            weight_cmp(wa, wb)
        });
    }

    /// Returns sorted indices into `self.apps()`.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let t = js_trim(query).to_lowercase();
        if t.is_empty() {
            return (0..self.apps.len()).collect();
        }
        let raw = self.rank_matches(&t);
        if !raw.is_empty() {
            return raw;
        }
        let clean = denoise_query(&t);
        if !clean.is_empty() && clean != t {
            return self.rank_matches(&clean);
        }
        Vec::new()
    }

    fn rank_matches(&self, t: &str) -> Vec<usize> {
        self.ranked_rows(t).into_iter().map(|r| r.0).collect()
    }

    fn ranked_rows(&self, t: &str) -> Vec<(usize, u32, usize, f64, bool)> {
        let qp = compute_pinyin(t, &*self.syllabize);
        let mut literal: Vec<(usize, u32, usize, f64, bool)> = Vec::new();
        let mut pinyin_hits: Vec<(usize, u32, usize, f64, bool)> = Vec::new();

        for (i, a) in self.apps.iter().enumerate() {
            if let Some(s) = self.score(a, t, &qp.full, &qp.init) {
                let weight = self.weights.get(&a.launch_path).copied().unwrap_or(0.0);
                let row = (i, s.tier, s.len, weight, s.literal);
                if s.literal {
                    literal.push(row);
                } else {
                    pinyin_hits.push(row);
                }
            }
        }

        let mut pool: Vec<(usize, u32, usize, f64, bool)> = if contains_cjk(t) && !literal.is_empty() {
            literal
        } else {
            literal.into_iter().chain(pinyin_hits).collect()
        };
        let family = |tier: u32| if tier == 5 { 4 } else { tier };
        pool.sort_by(|x, y| {
            family(x.1)
                .cmp(&family(y.1))
                .then(x.2.cmp(&y.2))
                .then_with(|| weight_cmp(x.3, y.3))
                .then(x.1.cmp(&y.1))
        });
        pool
    }

    /// Same ordering as `search`, with the raw sort fields exposed for merging
    /// heterogeneous result pools (apps + snippets) in the view layer.
    pub fn search_scored(&self, query: &str) -> Vec<(usize, u32, usize, f64)> {
        let t = js_trim(query).to_lowercase();
        if t.is_empty() {
            return self
                .ranked
                .iter()
                .map(|&i| {
                    let w = self.weights.get(&self.apps[i].launch_path).copied().unwrap_or(0.0);
                    (i, 0, 0, w)
                })
                .collect();
        }
        let map = |rows: Vec<(usize, u32, usize, f64, bool)>| -> Vec<(usize, u32, usize, f64)> {
            rows.into_iter().map(|(i, tier, len, w, _)| (i, tier, len, w)).collect()
        };
        let raw = self.ranked_rows(&t);
        if !raw.is_empty() {
            return map(raw);
        }
        let clean = denoise_query(&t);
        if !clean.is_empty() && clean != t {
            return map(self.ranked_rows(&clean));
        }
        Vec::new()
    }

    pub fn frequent(&self, limit: usize) -> Vec<usize> {
        self.ranked.iter().take(limit).copied().collect()
    }

    fn score(&self, a: &AppInfo, t: &str, qfull: &str, qinit: &str) -> Option<ScoredFields> {
        let fields = self.idx.get(&a.launch_path)?;
        if fields.is_empty() {
            return None;
        }
        let mut raws = Vec::with_capacity(1 + a.aliases.len());
        raws.push(a.name.as_str());
        for al in &a.aliases {
            raws.push(al.as_str());
        }
        let mut best: Option<ScoredFields> = None;
        for (i, f) in fields.iter().enumerate() {
            let raw = raws.get(i).copied().unwrap_or(&a.name);
            if let Some(s) = score_entry(raw, f, t, qfull, qinit) {
                let better = match &best {
                    None => true,
                    Some(b) => s.tier < b.tier || (s.tier == b.tier && s.len < b.len),
                };
                if better {
                    best = Some(s);
                }
            }
        }
        best
    }
}

pub(crate) fn score_entry(raw: &str, f: &PinyinFields, t: &str, qfull: &str, qinit: &str) -> Option<ScoredFields> {
    let name = raw.to_lowercase();
    let full = if f.full.is_empty() { name.clone() } else { f.full.clone() };
    let init = f.init.as_str();
    let words = f.words.as_str();

    if name == t {
        return Some(ScoredFields { tier: 1, len: u16_len(&name), literal: true });
    }
    if name.starts_with(t) {
        return Some(ScoredFields { tier: 2, len: u16_len(&name), literal: true });
    }
    if prefix_or_exact(&full, qfull) {
        return Some(ScoredFields { tier: 3, len: u16_len(&full), literal: false });
    }
    if !words.is_empty() && prefix_or_exact(words, t) {
        return Some(ScoredFields { tier: 4, len: u16_len(words), literal: false });
    }
    if !init.is_empty() && prefix_or_exact(init, qinit) {
        return Some(ScoredFields { tier: 5, len: u16_len(init), literal: false });
    }

    let in_name = name.contains(t);
    let in_full = full.contains(t);
    let in_init = u16_len(qinit) >= 2 && init.contains(qinit);
    if in_name || in_full || in_init {
        let mut len = usize::MAX;
        if in_name {
            len = len.min(u16_len(&name));
        }
        if in_full {
            len = len.min(u16_len(&full));
        }
        if in_init {
            len = len.min(u16_len(init));
        }
        return Some(ScoredFields { tier: 6, len, literal: in_name });
    }

    let qkey = subseq_key(t);
    let name_key = subseq_key(raw);
    let mut seq_len: Option<usize> = None;
    let mut seq_literal = false;
    if passes_subseq_gate(&qkey, &name_key) && is_subsequence(&qkey, &name_key) {
        seq_len = Some(u16_len(&name_key));
        seq_literal = true;
    }
    if !init.is_empty() && passes_subseq_gate(&qkey, init) && is_subsequence(&qkey, init) {
        let il = u16_len(init);
        if seq_len.map_or(true, |sl| il < sl) {
            seq_len = Some(il);
            seq_literal = false;
        }
    }
    seq_len.map(|len| ScoredFields { tier: 7, len, literal: seq_literal })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> AppInfo {
        AppInfo {
            name: name.to_string(),
            comment: None,
            launch_path: name.to_string(),
            target_path: name.to_string(),
            icon: None,
            aliases: Vec::new(),
        }
    }

    fn names(m: &AppMatcher, query: &str) -> Vec<String> {
        m.search(query).into_iter().map(|i| m.apps()[i].name.clone()).collect()
    }

    #[test]
    fn tier7_min_length_qq_no_subseq() {
        let mut m = AppMatcher::new();
        m.index(vec![app("碎片整理和优化驱动器"), app("记事本")]);
        assert!(names(&m, "qq").is_empty());
        let mut m2 = AppMatcher::new();
        m2.index(vec![app("计算机管理")]);
        assert_eq!(names(&m2, "js"), vec!["计算机管理"]);
    }

    #[test]
    fn tier7_literal_subseq_vscode() {
        let mut m = AppMatcher::new();
        m.index(vec![app("Visual Studio Code")]);
        assert_eq!(names(&m, "vscode"), vec!["Visual Studio Code"]);
    }

    #[test]
    fn tier7_pinyin_init_subseq_jsgl() {
        let mut m = AppMatcher::new();
        m.index(vec![app("计算机管理")]);
        assert_eq!(names(&m, "jsgl"), vec!["计算机管理"]);
    }

    #[test]
    fn tier7_no_full_pinyin_subseq() {
        let m = AppMatcher::with_syllabize(|run| {
            run.chars()
                .map(|c| match c {
                    '测' => "ce".to_string(),
                    '试' => "shi".to_string(),
                    other => other.to_string(),
                })
                .collect()
        });
        let mut m = m;
        m.index(vec![app("测试")]);
        assert!(names(&m, "csh").is_empty());
    }

    #[test]
    fn tier7_coverage_gate() {
        let mut low = AppMatcher::new();
        low.index(vec![app("abcdefghijkl")]);
        assert!(names(&low, "adg").is_empty());

        let mut high = AppMatcher::new();
        high.index(vec![app("abcdef")]);
        assert_eq!(names(&high, "ace"), vec!["abcdef"]);
    }

    #[test]
    fn tier6_init_substring_beats_tier7_zbj() {
        let mut m = AppMatcher::new();
        m.index(vec![app("注册表编辑器"), app("哔哩哔哩直播姬")]);
        assert_eq!(names(&m, "zbj"), vec!["哔哩哔哩直播姬", "注册表编辑器"]);
    }

    #[test]
    fn tier6_init_substring_min_two_chars_zb() {
        let mut m = AppMatcher::new();
        m.index(vec![app("注册表编辑器"), app("哔哩哔哩直播姬")]);
        assert_eq!(names(&m, "zb"), vec!["哔哩哔哩直播姬"]);
    }

    #[test]
    fn denoise_punctuation_fallback() {
        let mut m = AppMatcher::new();
        m.index(vec![app("微信"), app("C++"), app("Chrome")]);
        assert_eq!(names(&m, "微信，"), vec!["微信"]);
        assert_eq!(names(&m, "微，信"), vec!["微信"]);
        assert_eq!(names(&m, "c++"), vec!["C++"]);
    }

    #[test]
    fn denoise_fullwidth_fold() {
        let mut m = AppMatcher::new();
        m.index(vec![app("WeChat")]);
        assert_eq!(names(&m, "ｗｅｃｈａｔ"), vec!["WeChat"]);
    }

    #[test]
    fn denoise_pure_punct_empty() {
        let mut m = AppMatcher::new();
        m.index(vec![app("微信")]);
        assert!(names(&m, "，").is_empty());
        assert!(names(&m, "。").is_empty());
    }

    #[test]
    fn tier7_coverage_denominator_ignores_whitespace() {
        let mut m = AppMatcher::new();
        m.index(vec![app("a b c d e f")]);
        assert_eq!(names(&m, "ace"), vec!["a b c d e f"]);
    }

    #[test]
    fn cjk_literal_suppression_and_word_initials() {
        let mut m = AppMatcher::new();
        m.index(vec![app("丁丁"), app("钉钉"), app("Docker Desktop"), app("Google Chrome")]);
        assert_eq!(names(&m, "钉钉"), vec!["钉钉"]);
        assert!(names(&m, "dd").contains(&"Docker Desktop".to_string()));
        assert!(names(&m, "dd").contains(&"钉钉".to_string()));
        assert_eq!(names(&m, "gc"), vec!["Google Chrome"]);
    }

    fn usage_map(entries: &[(&str, u32, i64)]) -> HashMap<String, UsageEntry> {
        entries
            .iter()
            .map(|(p, count, last_used)| ((*p).to_string(), UsageEntry { count: *count, last_used: *last_used }))
            .collect()
    }

    #[test]
    fn usage_never_displaces_exact_prefix_or_full_pinyin_tiers() {
        let now = 1_000_000_000_000i64;
        let huge = 10_000u32;

        // tier 1 (exact) must beat high-weight tier 2 / tier 3 hits.
        let mut m = AppMatcher::new();
        m.index(vec![app("ding"), app("dingding"), app("钉钉")]);
        m.set_usage_map(
            &usage_map(&[("dingding", huge, now), ("钉钉", huge, now)]),
            now,
        );
        assert_eq!(names(&m, "ding"), vec!["ding", "dingding", "钉钉"]);

        // tier 2 (name prefix) must beat a high-weight tier 3 (full pinyin prefix) hit.
        let mut m2 = AppMatcher::new();
        m2.index(vec![app("dingbot"), app("钉钉")]);
        m2.set_usage_map(&usage_map(&[("钉钉", huge, now)]), now);
        assert_eq!(names(&m2, "ding"), vec!["dingbot", "钉钉"]);

        // tier 3 must beat a high-weight tier 4 (word initials) hit.
        let mut m3 = AppMatcher::new();
        m3.index(vec![app("钉钉"), app("Delta India")]);
        m3.set_usage_map(&usage_map(&[("Delta India", huge, now)]), now);
        assert_eq!(names(&m3, "di"), vec!["钉钉", "Delta India"]);
    }

    #[test]
    fn same_family_and_len_is_decided_by_frecency() {
        let now = 1_000_000_000_000i64;
        let mut m = AppMatcher::new();
        m.index(vec![app("Docker Desktop"), app("钉钉")]);

        // No usage: tier 4 still precedes tier 5 on the shared abbreviation family.
        assert_eq!(names(&m, "dd"), vec!["Docker Desktop", "钉钉"]);

        // Same family + same len: frecency decides, regardless of tier.
        m.set_usage_map(
            &usage_map(&[("Docker Desktop", 5, now), ("钉钉", 150, now)]),
            now,
        );
        assert_eq!(names(&m, "dd"), vec!["钉钉", "Docker Desktop"]);

        m.set_usage_map(
            &usage_map(&[("Docker Desktop", 150, now), ("钉钉", 5, now)]),
            now,
        );
        assert_eq!(names(&m, "dd"), vec!["Docker Desktop", "钉钉"]);
    }

    #[test]
    fn frequent_and_search_share_the_frecency_key() {
        let now = 1_000_000_000_000i64;
        let mut m = AppMatcher::new();
        m.index(vec![app("Docker Desktop"), app("钉钉")]);

        let frequent_names = |m: &AppMatcher| -> Vec<String> {
            m.frequent(2).into_iter().map(|i| m.apps()[i].name.clone()).collect()
        };

        m.set_usage_map(
            &usage_map(&[("Docker Desktop", 150, now), ("钉钉", 5, now)]),
            now,
        );
        assert_eq!(names(&m, "dd"), vec!["Docker Desktop", "钉钉"]);
        assert_eq!(frequent_names(&m), vec!["Docker Desktop", "钉钉"]);

        m.set_usage_map(
            &usage_map(&[("Docker Desktop", 5, now), ("钉钉", 150, now)]),
            now,
        );
        assert_eq!(names(&m, "dd"), vec!["钉钉", "Docker Desktop"]);
        assert_eq!(frequent_names(&m), vec!["钉钉", "Docker Desktop"]);
    }
}
