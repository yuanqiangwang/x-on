//! Snippet search: reuses xon's existing pinyin scoring (`matcher::score_entry`)
//! and frecency weights (`matcher::frecency_weight`). Searches metadata only
//! (name, IDs/aliases, tags, address, account) — never passwords.

use std::collections::HashMap;

use crate::matcher::{contains_cjk, frecency_weight, pinyin_fields, score_entry};
use crate::snippets::model::{Snippet, SnippetKind};
use crate::usage::UsageEntry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnippetFilter {
    All,
    VaultOnly,
}

impl SnippetFilter {
    fn accepts(&self, s: &Snippet) -> bool {
        match self {
            SnippetFilter::All => true,
            SnippetFilter::VaultOnly => s.kind == SnippetKind::Sensitive,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SnippetHit {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub kind: SnippetKind,
    pub pending: bool,
    pub tier: u32,
    pub len: usize,
    pub weight: f64,
}

fn field_texts(s: &Snippet) -> Vec<&str> {
    let mut v = Vec::with_capacity(5 + s.aliases.len());
    v.push(s.name.as_str());
    for a in &s.aliases {
        v.push(a.as_str());
    }
    for t in &s.tags {
        v.push(t.as_str());
    }
    if !s.address.is_empty() {
        v.push(s.address.as_str());
    }
    if !s.account.is_empty() {
        v.push(s.account.as_str());
    }
    v
}

/// Returns the best raw score for a snippet: (tier, len, literal).
/// Tier 0 = exact ID/alias, tier 1 = ID/alias prefix, tier 2..8 = shared pinyin
/// matcher tiers shifted +1 so ID hits always outrank pinyin matches.
fn score_snippet(s: &Snippet, t: &str, qfull: &str, qinit: &str) -> Option<(u32, usize, bool)> {
    let qlen = t.chars().count();
    let mut best: Option<(u32, usize, bool)> = None;
    let mut better = |cand: (u32, usize, bool)| {
        best = match best {
            None => Some(cand),
            Some(b) => {
                if cand.0 < b.0 || (cand.0 == b.0 && cand.1 < b.1) {
                    Some(cand)
                } else {
                    Some(b)
                }
            }
        };
    };

    for alias in s.aliases.iter().map(|a| a.trim()).filter(|a| !a.is_empty()) {
        let al = alias.to_lowercase();
        if al == t {
            better((0, al.chars().count(), true));
        } else if qlen >= 1 && al.starts_with(t) {
            better((1, al.chars().count(), true));
        }
    }

    let mut literal_best: Option<(u32, usize, bool)> = None;
    let mut any_best: Option<(u32, usize, bool)> = None;
    for raw in field_texts(s) {
        let f = pinyin_fields(raw);
        if let Some(sc) = score_entry(raw, &f, t, qfull, qinit) {
            let cand = (sc.tier + 1, sc.len, sc.literal);
            if sc.literal {
                literal_best = match literal_best {
                    Some(b) if !(cand.0 < b.0 || (cand.0 == b.0 && cand.1 < b.1)) => Some(b),
                    _ => Some(cand),
                };
            }
            any_best = match any_best {
                Some(b) if !(cand.0 < b.0 || (cand.0 == b.0 && cand.1 < b.1)) => Some(b),
                _ => Some(cand),
            };
        }
    }
    if let Some(c) = literal_best {
        better(c);
    } else if !contains_cjk(t) {
        if let Some(c) = any_best {
            better(c);
        }
    }
    best
}

fn make_hit(s: &Snippet, tier: u32, len: usize, weight: f64) -> SnippetHit {
    SnippetHit {
        id: s.id.clone(),
        name: s.name.clone(),
        subtitle: s.subtitle(),
        kind: s.kind,
        pending: s.has_pending(),
        tier,
        len,
        weight,
    }
}

pub fn search_snippets(
    entries: &[Snippet],
    usage: &HashMap<String, UsageEntry>,
    query: &str,
    filter: SnippetFilter,
    now_ms: i64,
) -> Vec<SnippetHit> {
    let t = query.trim().to_lowercase();
    if t.is_empty() {
        return Vec::new();
    }
    let qp = pinyin_fields(&t);
    let mut hits: Vec<SnippetHit> = Vec::new();
    for s in entries.iter().filter(|s| filter.accepts(s)) {
        if let Some((tier, len, _literal)) = score_snippet(s, &t, &qp.full, &qp.init) {
            let weight = usage
                .get(&s.id)
                .filter(|u| u.count > 0)
                .map(|u| frecency_weight(u, now_ms))
                .unwrap_or(0.0);
            hits.push(make_hit(s, tier, len, weight));
        }
    }
    hits.sort_by(|a, b| {
        let fa = if a.tier == 6 { 5 } else { a.tier };
        let fb = if b.tier == 6 { 5 } else { b.tier };
        fa.cmp(&fb)
            .then(a.len.cmp(&b.len))
            .then_with(|| b.weight.partial_cmp(&a.weight).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.id.cmp(&b.id))
    });
    hits
}

/// Recent / pending snippets for the empty-query state. Pending password
/// changes surface first, then most recently used, then newest modified.
pub fn recent_snippets(
    entries: &[Snippet],
    usage: &HashMap<String, UsageEntry>,
    filter: SnippetFilter,
    limit: usize,
) -> Vec<SnippetHit> {
    let mut rows: Vec<&Snippet> = entries.iter().filter(|s| filter.accepts(s)).collect();
    rows.sort_by(|a, b| {
        let pa = a.has_pending() as u8;
        let pb = b.has_pending() as u8;
        let ua = usage.get(&a.id).map(|u| (u.last_used, u.count)).unwrap_or((0, 0));
        let ub = usage.get(&b.id).map(|u| (u.last_used, u.count)).unwrap_or((0, 0));
        pb.cmp(&pa)
            .then(ub.cmp(&ua))
            .then(b.modified_at.cmp(&a.modified_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    rows.into_iter()
        .take(limit)
        .map(|s| {
            let weight = usage
                .get(&s.id)
                .filter(|u| u.count > 0)
                .map(|u| frecency_weight(u, u64::MAX as i64 / 2))
                .unwrap_or(0.0);
            make_hit(s, 0, 0, weight)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sensitive(id: &str, name: &str, alias: &str, account: &str) -> Snippet {
        let mut s = Snippet::new_sensitive(name, account, 1);
        s.id = id.to_string();
        s.aliases = vec![alias.to_string()];
        s
    }

    fn names(hits: &[SnippetHit]) -> Vec<&str> {
        hits.iter().map(|h| h.name.as_str()).collect()
    }

    #[test]
    fn pinyin_initials_and_alias_exact_prioritize_id() {
        let mut a = sensitive("a", "医院账号", "HOSP001", "zhangsan");
        a.tags = vec!["门诊".into()];
        a.address = "https://hospital.example.com".to_string();
        let b = sensitive("b", "另一个账号", "SR999", "lisi");
        let c = {
            let mut n = Snippet::new_normal("医院地址", "北京市", 1);
            n.id = "c".into();
            n.aliases = vec!["HOSP001-ALT".into()];
            n
        };
        let entries = vec![a, b, c];
        let usage = HashMap::new();
        // Pinyin initials of 医院账号 -> yyzh
        let hits = search_snippets(&entries, &usage, "yyzh", SnippetFilter::All, 100);
        assert_eq!(hits.first().map(|h| h.id.as_str()), Some("a"));
        assert!(names(&hits).contains(&"医院账号"));
        // Alias query returns both, exact alias outranks prefix alias.
        let hits = search_snippets(&entries, &usage, "HOSP001", SnippetFilter::All, 100);
        assert_eq!(hits[0].id, "a");
        assert_eq!(hits[0].tier, 0);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[1].id, "c");
        assert_eq!(hits[1].tier, 1);
        // Alias exact always before pinyin name match with same-ish query.
        let hits = search_snippets(&entries, &usage, "SR999", SnippetFilter::All, 100);
        assert_eq!(hits[0].id, "b");
        // Tag / address / account are searchable.
        assert_eq!(
            search_snippets(&entries, &usage, "zhangsan", SnippetFilter::All, 100)
                .first()
                .map(|h| h.id.clone()),
            Some("a".into())
        );
        assert!(!search_snippets(&entries, &usage, "hospital.example", SnippetFilter::All, 100).is_empty());
        assert!(!search_snippets(&entries, &usage, "门诊", SnippetFilter::All, 100).is_empty());
        // Vault filter only shows sensitive entries.
        let vault = search_snippets(&entries, &usage, "hosp001", SnippetFilter::VaultOnly, 100);
        assert_eq!(vault.len(), 1);
        assert_eq!(vault[0].id, "a");
        // Password plaintext isn't searched: sensitive has no plaintext anyway.
        assert!(search_snippets(&entries, &usage, "zzzzzz", SnippetFilter::All, 100).is_empty());
    }

    #[test]
    fn frecency_breaks_ties_within_same_tier() {
        let a = sensitive("a", "钉钉", "x1", "");
        let b = sensitive("b", "钉钉", "x2", "");
        let mut usage = HashMap::new();
        usage.insert("b".to_string(), UsageEntry { count: 20, last_used: 1000 });
        let hits = search_snippets(&[a, b], &usage, "dingding", SnippetFilter::All, 1000);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].id, "b");
    }

    #[test]
    fn recent_snippets_surface_pending_then_recently_used() {
        let mut a = sensitive("a", "A", "a", "");
        a.modified_at = 10;
        let mut b = sensitive("b", "B", "b", "");
        b.modified_at = 20;
        let mut c = sensitive("c", "C", "c", "");
        c.pending_enc = Some("x".into());
        c.pending_since = Some(1);
        let mut usage = HashMap::new();
        usage.insert("a".into(), UsageEntry { count: 2, last_used: 999 });
        let rows = recent_snippets(&[a, b, c], &usage, SnippetFilter::All, 3);
        assert_eq!(rows[0].id, "c");
        assert!(rows[0].pending);
        assert_eq!(rows[1].id, "a");
        assert_eq!(rows[2].id, "b");
    }
}
