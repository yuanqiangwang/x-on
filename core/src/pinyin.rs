//! `pinyin-pro` compatible syllabize port (offline, embedded AC automaton + DICT1).
//!
//! Mirrors `pinyin(run, { type: "all", toneType: "none" })` followed by matcher.ts's
//! `(it.pinyin || run).toLowerCase()` — including AC segmentation (`MaxProbability`),
//! surname-off matching, special rules for 一/不/了/々, tone stripping (`ü` kept),
//! and fallback to the whole run when a character has no dictionary entry.

const BIN: &[u8] = include_bytes!("pinyin_dict.bin");

const PRIORITY_NORMAL: u32 = 1;
const PRIORITY_CUSTOM: u32 = 100;
const PRIORITY_SURNAME: u32 = 10;

fn u32_at(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn f64_at(b: &[u8], off: usize) -> f64 {
    f64::from_le_bytes(b[off..off + 8].try_into().unwrap())
}

struct Pattern {
    pinyin: String,
    length: usize,
    priority: u32,
    prob: f64,
}

#[derive(Clone)]
struct MatchPat {
    index: usize,
    length: usize,
    probability: f64,
    priority: u32,
    pinyin: String,
}

struct PyDict {
    b: &'static [u8],
    node_count: usize,
    syl_count: usize,
    dict1_count: usize,
    node_off: usize,
    edge_off: usize,
    pat_off: usize,
    syl_off: usize,
    dict1_off: usize,
    pool_off: usize,
}

impl PyDict {
    fn new() -> Self {
        assert_eq!(&BIN[0..8], b"XONPY01\0", "bad pinyin dict magic");
        let node_count = u32_at(BIN, 8) as usize;
        let edge_count = u32_at(BIN, 12) as usize;
        let pat_count = u32_at(BIN, 16) as usize;
        let syl_count = u32_at(BIN, 20) as usize;
        let dict1_count = u32_at(BIN, 24) as usize;
        let pool_len = u32_at(BIN, 28) as usize;
        let node_off = 32usize;
        let edge_off = node_off + node_count * 16;
        let pat_off = edge_off + edge_count * 8;
        let syl_off = pat_off + pat_count * 32;
        let dict1_off = syl_off + syl_count * 8;
        let pool_off = dict1_off + dict1_count * 8;
        assert_eq!(BIN.len(), pool_off + pool_len, "pinyin dict size mismatch");
        Self {
            b: BIN,
            node_count,
            syl_count,
            dict1_count,
            node_off,
            edge_off,
            pat_off,
            syl_off,
            dict1_off,
            pool_off,
        }
    }

    fn pool_str(&self, off: u32, len: u32) -> String {
        let start = self.pool_off + off as usize;
        String::from_utf8_lossy(&self.b[start..start + len as usize]).into_owned()
    }

    fn node_fail(&self, node: usize) -> u32 {
        u32_at(self.b, self.node_off + node * 16)
    }

    fn node_best_pat(&self, node: usize) -> u32 {
        u32_at(self.b, self.node_off + node * 16 + 4)
    }

    fn find_child(&self, node: usize, cp: u32) -> Option<usize> {
        let base = self.node_off + node * 16;
        let edge_start = u32_at(self.b, base + 8) as usize;
        let edge_count = u32_at(self.b, base + 12) as usize;
        let (mut lo, mut hi) = (0usize, edge_count);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let e = self.edge_off + (edge_start + mid) * 8;
            let key = u32_at(self.b, e);
            if key < cp {
                lo = mid + 1;
            } else if key > cp {
                hi = mid;
            } else {
                return Some(u32_at(self.b, e + 4) as usize);
            }
        }
        None
    }

    fn pattern(&self, id: u32) -> Pattern {
        let p = self.pat_off + id as usize * 32;
        let py_off = u32_at(self.b, p);
        let py_len = u32_at(self.b, p + 4);
        Pattern {
            pinyin: self.pool_str(py_off, py_len),
            length: u32_at(self.b, p + 8) as usize,
            priority: u32_at(self.b, p + 12),
            prob: f64_at(self.b, p + 16),
        }
    }

    /// First toned syllable of DICT1 for a char (`None` when absent).
    fn single_first(&self, ch: char) -> Option<String> {
        let cp = ch as u32;
        let (mut lo, mut hi) = (0usize, self.dict1_count);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let p = self.dict1_off + mid * 8;
            let key = u32_at(self.b, p);
            if key < cp {
                lo = mid + 1;
            } else if key > cp {
                hi = mid;
            } else {
                let syl_id = u32_at(self.b, p + 4) as usize;
                if syl_id >= self.syl_count {
                    return None;
                }
                let s = self.syl_off + syl_id * 8;
                return Some(self.pool_str(u32_at(self.b, s), u32_at(self.b, s + 4)));
            }
        }
        None
    }

    /// `AC.match(text, surname = "off")` using per-node preselected best pattern + fail chain.
    fn ac_match(&self, chars: &[char]) -> Vec<MatchPat> {
        let mut cur = 0usize; // root
        let mut result = Vec::new();
        for (i, &c) in chars.iter().enumerate() {
            let mut next = self.find_child(cur, c as u32);
            while next.is_none() && cur != 0 {
                cur = self.node_fail(cur) as usize;
                next = self.find_child(cur, c as u32);
            }
            if let Some(n) = next {
                cur = n;
                let bp = self.node_best_pat(cur);
                if bp != u32::MAX {
                    self.push_match(&mut result, bp, i);
                }
                let mut fail = self.node_fail(cur);
                while fail != u32::MAX {
                    let f = fail as usize;
                    if f < self.node_count {
                        let fbp = self.node_best_pat(f);
                        if fbp != u32::MAX {
                            self.push_match(&mut result, fbp, i);
                        }
                    }
                    fail = self.node_fail(f);
                }
            }
        }
        result
    }

    fn push_match(&self, out: &mut Vec<MatchPat>, pat_id: u32, i: usize) {
        let p = self.pattern(pat_id);
        if p.length > 0 && i + 1 >= p.length {
            out.push(MatchPat {
                index: i + 1 - p.length,
                length: p.length,
                probability: p.prob,
                priority: p.priority,
                pinyin: p.pinyin,
            });
        }
    }
}

#[derive(Clone, Debug)]
struct DpNode {
    probability: f64,
    decimal: i32,
    pattern_idx: Option<usize>,
    next_index: usize,
}

fn get_max_probability(a: Option<DpNode>, b: DpNode) -> DpNode {
    match a {
        None => b,
        Some(a) => {
            if a.decimal < b.decimal {
                a
            } else if a.decimal == b.decimal {
                if a.probability > b.probability { a } else { b }
            } else {
                b
            }
        }
    }
}

fn check_decimal(prob: &mut f64, decimal: &mut i32) {
    if *prob < 1e-300 {
        *prob *= 1e300;
        *decimal += 1;
    }
}

fn get_pattern_decimal(pattern: &MatchPat) -> i32 {
    let l = pattern.length as i32;
    if pattern.priority == PRIORITY_CUSTOM {
        -(l * l * 100)
    } else if pattern.priority == PRIORITY_SURNAME {
        -(l * l * 10)
    } else {
        0
    }
}

fn max_probability(patterns: &[MatchPat], length: usize) -> Vec<&MatchPat> {
    if length == 0 {
        return Vec::new();
    }
    let mut dp: Vec<Option<DpNode>> = vec![None; length];
    let terminal_dp = DpNode {
        probability: 1.0,
        decimal: 0,
        pattern_idx: None,
        next_index: length,
    };
    let mut pcur: isize = patterns.len() as isize - 1;
    for i in (0..length).rev() {
        let suffix_dp = if i + 1 >= length {
            terminal_dp.clone()
        } else {
            dp[i + 1].clone().unwrap_or_else(|| terminal_dp.clone())
        };
        let next_index = if suffix_dp.pattern_idx.is_some() {
            i + 1
        } else {
            suffix_dp.next_index
        };
        while pcur >= 0 {
            let pi = pcur as usize;
            let pattern = &patterns[pi];
            if pattern.index + pattern.length - 1 != i {
                break;
            }
            let start_index = pattern.index;
            let mut cur_prob = pattern.probability * suffix_dp.probability;
            let mut cur_dec = suffix_dp.decimal + get_pattern_decimal(pattern);
            check_decimal(&mut cur_prob, &mut cur_dec);
            let cur_dp = DpNode {
                probability: cur_prob,
                decimal: cur_dec,
                pattern_idx: Some(pi),
                next_index,
            };
            dp[start_index] = Some(get_max_probability(dp[start_index].take(), cur_dp));
            pcur -= 1;
        }
        let mut i_prob = 1e-13 * suffix_dp.probability;
        let mut i_dec = 0i32;
        check_decimal(&mut i_prob, &mut i_dec);
        let i_dp = DpNode {
            probability: i_prob,
            decimal: i_dec,
            pattern_idx: None,
            next_index,
        };
        dp[i] = Some(get_max_probability(dp[i].take(), i_dp));
    }

    let mut result = Vec::new();
    let mut index = 0usize;
    while index < length {
        let item = &dp[index];
        let Some(item) = item else { break };
        if let Some(pi) = item.pattern_idx {
            result.push(&patterns[pi]);
        }
        if item.next_index <= index {
            break;
        }
        index = item.next_index;
    }
    result
}

fn get_pinyin_without_tone(s: &str) -> String {
    s.replace(['ā', 'á', 'ǎ', 'à'], "a")
        .replace(['ō', 'ó', 'ǒ', 'ò'], "o")
        .replace(['ē', 'é', 'ě', 'è'], "e")
        .replace(['ī', 'í', 'ǐ', 'ì'], "i")
        .replace(['ū', 'ú', 'ǔ', 'ù'], "u")
        .replace(['ǖ', 'ǘ', 'ǚ', 'ǜ'], "ü")
        .replace("n\u{0304}", "n")
        .replace('ń', "n")
        .replace('ň', "n")
        .replace('ǹ', "n")
        .replace("m\u{0304}", "m")
        .replace('ḿ', "m")
        .replace("m\u{030c}", "m")
        .replace("m\u{0300}", "m")
        .replace("ê\u{0304}", "ê")
        .replace('ế', "ê")
        .replace("ê\u{030c}", "ê")
        .replace('ề', "ê")
}

fn get_num_of_tone(pinyin: &str) -> u32 {
    for ch in pinyin.chars() {
        match ch {
            'ā' | 'ō' | 'ē' | 'ī' | 'ū' | 'ǖ' => return 1,
            'á' | 'ó' | 'é' | 'í' | 'ú' | 'ǘ' => return 2,
            'ǎ' | 'ǒ' | 'ě' | 'ǐ' | 'ǔ' | 'ǚ' => return 3,
            'à' | 'ò' | 'è' | 'ì' | 'ù' | 'ǜ' => return 4,
            'a' | 'o' | 'e' | 'i' | 'u' | 'ü' | 'ê' => return 0,
            _ => {}
        }
    }
    0
}

fn get_single_word_pinyin(d: &PyDict, ch: char) -> String {
    d.single_first(ch).unwrap_or_else(|| ch.to_string())
}

fn process_tone_sandhi(d: &PyDict, cur: char, pre: Option<char>, next: Option<char>) -> Option<String> {
    if cur != '一' && cur != '不' {
        return Some(get_single_word_pinyin(d, cur));
    }
    if let (Some(p), Some(n)) = (pre, next) {
        if p == n && d.single_first(p).is_some() {
            return Some(get_pinyin_without_tone(&get_single_word_pinyin(d, cur)));
        }
    }
    if let Some(n) = next {
        let ignore: &[char] = if cur == '不' {
            &['的', '而', '之', '后', '也', '还', '地']
        } else {
            &['的', '而', '之', '后', '也', '还', '是']
        };
        if !ignore.contains(&n) {
            let next_py = get_single_word_pinyin(d, n);
            if next_py != n.to_string() {
                let next_tone = get_num_of_tone(&next_py);
                let candidates: &[(&str, &[u32])] = if cur == '不' {
                    &[("bú", &[4])]
                } else {
                    &[("yí", &[4]), ("yì", &[1, 2, 3])]
                };
                for (py, tones) in candidates {
                    if tones.contains(&next_tone) {
                        return Some((*py).to_string());
                    }
                }
            }
        }
    }
    None
}

/// `processSepecialPinyin`: returns (result_with_tone, is_zh).
fn process_special_pinyin(
    d: &PyDict,
    cur: char,
    pre: Option<char>,
    next: Option<char>,
    has_redup: bool,
) -> (String, bool) {
    if has_redup && cur == '々' {
        let s = match pre.and_then(|p| d.single_first(p)) {
            Some(first) => first,
            None => "tóng".to_string(),
        };
        return (s.clone(), s != cur.to_string());
    }
    if cur == '了' && pre.and_then(|p| d.single_first(p)).is_none() {
        let s = "liǎo".to_string();
        return (s, true);
    }
    if let Some(s) = process_tone_sandhi(d, cur, pre, next) {
        return (s.clone(), s != cur.to_string());
    }
    let s = get_single_word_pinyin(d, cur);
    let is_zh = s != cur.to_string();
    (s, is_zh)
}

/// `pinyin-pro` syllabize used by matcher.ts:
/// `(pinyin(run, { type: "all", toneType: "none" })).map(it => (it.pinyin || run).toLowerCase())`.
pub fn syllabize(run: &str) -> Vec<String> {
    static DICT: std::sync::OnceLock<PyDict> = std::sync::OnceLock::new();
    let d = DICT.get_or_init(PyDict::new);

    if run.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = run.chars().collect();
    let has_redup = run.contains('々');
    let matches = d.ac_match(&chars);
    let segs = max_probability(&matches, chars.len());

    let mut by_start: std::collections::HashMap<usize, &MatchPat> = std::collections::HashMap::new();
    for s in segs {
        by_start.insert(s.index, s);
    }

    let mut list: Vec<(String, bool)> = Vec::with_capacity(chars.len());
    let mut i = 0usize;
    while i < chars.len() {
        if let Some(&pat) = by_start.get(&i) {
            if pat.length == 1 && pat.priority <= PRIORITY_NORMAL {
                let (s, is_zh) = process_special_pinyin(
                    d,
                    chars[i],
                    i.checked_sub(1).map(|j| chars[j]),
                    chars.get(i + 1).copied(),
                    has_redup,
                );
                list.push((s, is_zh));
                i += 1;
                continue;
            }
            let pinyins: Vec<&str> = pat.pinyin.split(' ').collect();
            for j in 0..pat.length {
                let py = pinyins.get(j).copied().unwrap_or("");
                list.push((py.to_string(), true));
            }
            i += pat.length;
        } else {
            let (s, is_zh) = process_special_pinyin(
                d,
                chars[i],
                i.checked_sub(1).map(|j| chars[j]),
                chars.get(i + 1).copied(),
                has_redup,
            );
            list.push((s, is_zh));
            i += 1;
        }
    }

    list.into_iter()
        .map(|(res, is_zh)| {
            let py = if is_zh { get_pinyin_without_tone(&res) } else { String::new() };
            if py.is_empty() {
                run.to_lowercase()
            } else {
                py.to_lowercase()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syllabize_matches_pinyin_pro_reference() {
        let cases: &[(&str, &[&str])] = &[
            ("钉钉", &["ding", "ding"]),
            ("丁丁", &["ding", "ding"]),
            ("微信", &["wei", "xin"]),
            ("计算机管理", &["ji", "suan", "ji", "guan", "li"]),
            ("哔哩哔哩直播姬", &["bi", "li", "bi", "li", "zhi", "bo", "ji"]),
            ("注册表编辑器", &["zhu", "ce", "biao", "bian", "ji", "qi"]),
            ("腾讯文档", &["teng", "xun", "wen", "dang"]),
            ("控制面板", &["kong", "zhi", "mian", "ban"]),
            ("重庆银行", &["chong", "qing", "yin", "hang"]),
            ("音乐", &["yin", "yue"]),
            ("行长", &["hang", "zhang"]),
            ("厦门", &["xia", "men"]),
            ("朝阳", &["chao", "yang"]),
            ("便宜", &["pian", "yi"]),
            ("方便", &["fang", "bian"]),
            ("参差", &["cen", "ci"]),
            ("人参", &["ren", "shen"]),
            ("单于", &["chan", "yu"]),
            ("了解", &["liao", "jie"]),
            ("角色", &["jue", "se"]),
            ("角落", &["jiao", "luo"]),
            ("校对", &["jiao", "dui"]),
            ("匀称", &["yun", "chen"]),
            ("下载", &["xia", "zai"]),
            ("载重", &["zai", "zhong"]),
            ("卡壳", &["qia", "ke"]),
            ("绿卡", &["lü", "ka"]),
            ("头发", &["tou", "fa"]),
            ("干什么", &["gan", "shen", "me"]),
            ("骨头", &["gu", "tou"]),
            ("渲染", &["xuan", "ran"]),
            ("皈依", &["gui", "yi"]),
            ("可口可乐", &["ke", "kou", "ke", "le"]),
            ("龘", &["da"]),
            ("㐀", &["㐀"]),
            ("", &[]),
        ];
        for (input, expected) in cases {
            assert_eq!(&syllabize(input), expected, "input={input}");
        }
    }

    #[test]
    fn tone_sandhi_and_reduplication_match() {
        // 一 and 不 sandhi via getSingleWordPinyin (single chars from DICT1 first tone).
        assert_eq!(syllabize("一个"), vec!["yi", "ge"]);
        assert_eq!(syllabize("不是"), vec!["bu", "shi"]);
        assert_eq!(syllabize("说了"), vec!["shuo", "le"]);
        assert_eq!(syllabize("好了"), vec!["hao", "le"]);
    }
}
