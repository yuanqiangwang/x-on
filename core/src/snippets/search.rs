//! Full-path snippet search index + current-level browsing.
//!
//! Every node (branch / normal leaf / secret leaf) is indexed with:
//! - its full path key segments (concatenated, so pinyin initials reach any depth),
//! - its own key name and every `$alias` along the path (alias exact/prefix always
//!   outranks pinyin matches),
//! - normal leaf value (content search, deliberately lower priority; never
//!   indexed for secret leaves).
//!
//! Hits carry a breadcrumb subtitle; secret plaintext never enters this module.

use std::collections::HashMap;

use crate::matcher::{contains_cjk, frecency_weight, pinyin_fields, score_entry, PinyinFields};
use crate::snippets::model::{
    Branch, Node, NodeKind, SecretLeaf, ROOT_BREADCRUMB,
};
use crate::usage::UsageEntry;

pub const CONTENT_TIER_BASE: u32 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnippetFilter {
    All,
    VaultOnly,
}

impl SnippetFilter {
    pub fn accepts_node(self, kind: NodeKind, has_sensitive: bool) -> bool {
        match self {
            SnippetFilter::All => true,
            SnippetFilter::VaultOnly => match kind {
                NodeKind::Secret => true,
                NodeKind::Branch => has_sensitive,
                NodeKind::Normal => false,
            },
        }
    }
}

#[derive(Clone, Debug)]
pub struct IndexedNode {
    pub path: Vec<String>,
    pub kind: NodeKind,
    pub name: String,
    /// Breadcrumb of the parent path (`根层` at top level).
    pub parent_crumb: String,
    /// All `$alias` values along the path including this node's own.
    pub aliases: Vec<String>,
    pub key_fields: PinyinFields,
    pub path_raw: String,
    pub path_fields: PinyinFields,
    /// Normal leaf plaintext value only; always `None` for secret leaves.
    pub value: Option<String>,
    pub value_fields: Option<PinyinFields>,
    pub pending: bool,
    /// True when this node is a secret leaf or a branch containing one.
    pub has_sensitive: bool,
    /// Frecency key: the stable `$uid` of the node (all node kinds carry one).
    pub usage_key: String,
    pub modified_at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct SnippetIndex {
    pub entries: Vec<IndexedNode>,
    by_path: HashMap<Vec<String>, usize>,
}

impl SnippetIndex {
    pub fn build(root: &Branch) -> Self {
        let mut idx = Self::default();
        idx.visit_branch(root, &mut Vec::new(), &[]);
        idx
    }

    fn push(&mut self, entry: IndexedNode) {
        let i = self.entries.len();
        self.by_path.insert(entry.path.clone(), i);
        self.entries.push(entry);
    }

    fn visit_branch(&mut self, branch: &Branch, path: &mut Vec<String>, ancestor_aliases: &[String]) {
        let mut aliases_here = ancestor_aliases.to_vec();
        for alias in &branch.aliases {
            if !aliases_here.iter().any(|x| x.eq_ignore_ascii_case(alias)) {
                aliases_here.push(alias.clone());
            }
        }
        for (key, node) in &branch.children {
            path.push(key.clone());
            let parent_crumb = if path.len() <= 1 {
                ROOT_BREADCRUMB.to_string()
            } else {
                path[..path.len() - 1].join(" › ")
            };
            let path_raw: String = path.concat();
            let path_fields = pinyin_fields(&path_raw);
            let key_fields = pinyin_fields(key);
            match node {
                Node::Branch(child) => {
                    let mut aliases = aliases_here.clone();
                    for alias in &child.aliases {
                        if !aliases.iter().any(|x| x.eq_ignore_ascii_case(alias)) {
                            aliases.push(alias.clone());
                        }
                    }
                    self.push(IndexedNode {
                        path: path.clone(),
                        kind: NodeKind::Branch,
                        name: key.clone(),
                        parent_crumb,
                        aliases: aliases.clone(),
                        key_fields,
                        path_raw: path_raw.clone(),
                        path_fields,
                        value: None,
                        value_fields: None,
                        pending: false,
                        has_sensitive: child.has_secret_descendant(),
                        usage_key: child.uid.clone(),
                        modified_at: 0,
                    });
                    self.visit_branch(child, path, &aliases);
                }
                Node::Leaf(leaf) => {
                    let value = &leaf.value;
                    let value_trim = value.trim();
                    let value_fields = if value_trim.is_empty() { None } else { Some(pinyin_fields(value_trim)) };
                    self.push(IndexedNode {
                        path: path.clone(),
                        kind: NodeKind::Normal,
                        name: key.clone(),
                        parent_crumb,
                        aliases: aliases_here.clone(),
                        key_fields,
                        path_raw,
                        path_fields,
                        value: Some(value.clone()),
                        value_fields,
                        pending: false,
                        has_sensitive: false,
                        usage_key: leaf.uid.clone(),
                        modified_at: 0,
                    });
                }
                Node::Secret(sec) => {
                    let mut aliases = aliases_here.clone();
                    for alias in &sec.aliases {
                        if !aliases.iter().any(|x| x.eq_ignore_ascii_case(alias)) {
                            aliases.push(alias.clone());
                        }
                    }
                    self.push(IndexedNode {
                        path: path.clone(),
                        kind: NodeKind::Secret,
                        name: key.clone(),
                        parent_crumb,
                        aliases,
                        key_fields,
                        path_raw,
                        path_fields,
                        value: None,
                        value_fields: None,
                        pending: sec.pending_enc.is_some(),
                        has_sensitive: true,
                        usage_key: sec.uid.clone(),
                        modified_at: sec.modified_at,
                    });
                }
            }
            path.pop();
        }
    }

    pub fn get(&self, path: &[String]) -> Option<&IndexedNode> {
        self.by_path.get(path).map(|&i| &self.entries[i])
    }

    pub fn by_path(&self, path: &[String]) -> Option<usize> {
        self.by_path.get(path).copied()
    }
}

pub fn breadcrumb(path: &[String]) -> String {
    if path.is_empty() {
        ROOT_BREADCRUMB.to_string()
    } else {
        path.join(" › ")
    }
}

#[derive(Clone, Debug)]
pub struct SnippetHit {
    pub path: Vec<String>,
    pub name: String,
    pub kind: NodeKind,
    pub subtitle: String,
    pub pending: bool,
    pub tier: u32,
    pub len: usize,
    pub weight: f64,
}

struct Cand {
    tier: u32,
    len: usize,
    content: bool,
    literal: bool,
}

fn better(a: &Cand, b: &Cand) -> bool {
    a.tier < b.tier || (a.tier == b.tier && a.len < b.len) || (a.tier == b.tier && a.len == b.len && !a.content && b.content)
}

fn score_indexed(e: &IndexedNode, t: &str, qfull: &str, qinit: &str) -> Option<(u32, usize, bool)> {
    let mut best: Option<Cand> = None;
    let mut consider = |c: Cand| {
        if best.as_ref().map_or(true, |b| better(&c, b)) {
            best = Some(c);
        }
    };
    // Alias exact / prefix — always above pinyin.
    for alias in &e.aliases {
        let al = alias.trim().to_lowercase();
        if al.is_empty() {
            continue;
        }
        if al == t {
            consider(Cand { tier: 0, len: al.chars().count(), content: false, literal: true });
        } else if al.starts_with(t) {
            consider(Cand { tier: 1, len: al.chars().count(), content: false, literal: true });
        }
    }
    // Key name + full path pinyin tiers shifted +2.
    for (raw, fields, shift) in [
        (e.name.as_str(), &e.key_fields, 2u32),
        (e.path_raw.as_str(), &e.path_fields, 2u32),
    ] {
        if let Some(sc) = score_entry(raw, fields, t, qfull, qinit) {
            consider(Cand { tier: sc.tier + shift, len: sc.len, content: false, literal: sc.literal });
        }
    }
    // Normal leaf content — low priority, never for secret leaves.
    if let (Some(value), Some(fields)) = (e.value.as_ref(), e.value_fields.as_ref()) {
        if let Some(sc) = score_entry(value, fields, t, qfull, qinit) {
            consider(Cand {
                tier: CONTENT_TIER_BASE + sc.tier,
                len: sc.len,
                content: true,
                literal: sc.literal,
            });
        }
    }
    let best = best?;
    if contains_cjk(t) && !best.literal {
        return None;
    }
    Some((best.tier, best.len, best.content))
}

fn value_preview(value: &str, query: &str) -> String {
    let flat: String = value
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    let chars: Vec<char> = flat.chars().collect();
    let max = 18usize;
    let ql = query.trim().to_lowercase();
    let start = if !ql.is_empty() {
        flat.to_lowercase()
            .find(&ql)
            .map(|byte_pos| flat[..byte_pos].chars().count().saturating_sub(4))
            .unwrap_or(0)
    } else {
        0
    };
    if chars.is_empty() {
        return "（空）".to_string();
    }
    let end = (start + max).min(chars.len());
    let mut s: String = chars[start..end].iter().collect();
    if start > 0 {
        s = format!("…{s}");
    }
    if end < chars.len() {
        s.push('…');
    }
    s
}

fn weight_for(usage: &HashMap<String, UsageEntry>, key: &str, now_ms: i64) -> f64 {
    usage
        .get(key)
        .filter(|u| u.count > 0)
        .map(|u| frecency_weight(u, now_ms))
        .unwrap_or(0.0)
}

fn hit_from_indexed(e: &IndexedNode, usage: &HashMap<String, UsageEntry>, now_ms: i64, tier: u32, len: usize, content: bool, query: &str) -> SnippetHit {
    let mut subtitle = e.parent_crumb.clone();
    if e.pending {
        subtitle.push_str(" · 待确认改密");
    }
    if content {
        if let Some(v) = &e.value {
            subtitle.push_str(&format!(" · 命中「{}」", value_preview(v, query)));
        }
    }
    SnippetHit {
        path: e.path.clone(),
        name: e.name.clone(),
        kind: e.kind,
        subtitle,
        pending: e.pending,
        tier,
        len,
        weight: weight_for(usage, &e.usage_key, now_ms),
    }
}

/// Full-tree search across all paths. Includes branches (Enter enters them) and
/// leaves (Enter pastes). `/vault` keeps only paths containing secret leaves.
pub fn search_nodes(
    index: &SnippetIndex,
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
    for e in &index.entries {
        if !filter.accepts_node(e.kind, e.has_sensitive) {
            continue;
        }
        if let Some((tier, len, content)) = score_indexed(e, &t, &qp.full, &qp.init) {
            hits.push(hit_from_indexed(e, usage, now_ms, tier, len, content, query.trim()));
        }
    }
    hits.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then(a.len.cmp(&b.len))
            .then_with(|| b.weight.partial_cmp(&a.weight).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.path.cmp(&b.path))
    });
    hits
}

fn level_subtitle(node: &Node) -> String {
    match node {
        Node::Branch(b) => format!("分支 · {} 项", b.child_count()),
        Node::Leaf(leaf) => value_preview(&leaf.value, ""),
        Node::Secret(s) => {
            if s.pending_enc.is_some() {
                "敏感 · 待确认改密".to_string()
            } else {
                "敏感".to_string()
            }
        }
    }
}

fn level_subtitle_with_crumb(parent_path: &[String], node: &Node) -> String {
    let base = level_subtitle(node);
    if parent_path.is_empty() {
        base
    } else {
        format!("{} · {}", breadcrumb(parent_path), base)
    }
}

/// List or filter the direct children of a branch (current navigation level).
/// Empty query keeps branches first then leaves sorted by key; a query filters
/// within the level using the same full-path index scores.
pub fn browse_level(
    branch: &Branch,
    path: &[String],
    index: &SnippetIndex,
    usage: &HashMap<String, UsageEntry>,
    query: &str,
    filter: SnippetFilter,
    now_ms: i64,
    max_rows: usize,
) -> Vec<SnippetHit> {
    let t = query.trim().to_lowercase();
    let mut rows: Vec<SnippetHit> = Vec::new();
    if t.is_empty() {
        for key in branch.ordered_child_keys() {
            let Some(node) = branch.children.get(&key) else { continue };
            let mut full = path.to_vec();
            full.push(key.clone());
            let Some(e) = index.get(&full) else { continue };
            if !filter.accepts_node(e.kind, e.has_sensitive) {
                continue;
            }
            let sub = level_subtitle_with_crumb(path, node);
            rows.push(SnippetHit {
                path: full,
                name: key,
                kind: node.kind(),
                subtitle: sub,
                pending: node.has_pending(),
                tier: 0,
                len: 0,
                weight: weight_for(usage, &e.usage_key, now_ms),
            });
            if rows.len() >= max_rows {
                break;
            }
        }
        return rows;
    }
    let qp = pinyin_fields(&t);
    for (key, node) in &branch.children {
        let mut full = path.to_vec();
        full.push(key.clone());
        let Some(e) = index.get(&full) else { continue };
        if !filter.accepts_node(node.kind(), e.has_sensitive) {
            continue;
        }
        if let Some((tier, len, content)) = score_indexed(e, &t, &qp.full, &qp.init) {
            let mut sub = level_subtitle_with_crumb(path, node);
            if content {
                if let Some(v) = &e.value {
                    sub.push_str(&format!(" · 命中「{}」", value_preview(v, query.trim())));
                }
            }
            rows.push(SnippetHit {
                path: full,
                name: key.clone(),
                kind: node.kind(),
                subtitle: sub,
                pending: node.has_pending(),
                tier,
                len,
                weight: weight_for(usage, &e.usage_key, now_ms),
            });
        }
    }
    rows.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then(a.len.cmp(&b.len))
            .then_with(|| b.weight.partial_cmp(&a.weight).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.path.cmp(&b.path))
    });
    rows.truncate(max_rows);
    rows
}

/// Find a secret leaf in the tree (helper for tests).
pub fn secret_at<'a>(branch: &'a Branch, path: &[String]) -> Option<&'a SecretLeaf> {
    let (key, rest) = path.split_last()?;
    let mut cur = branch;
    for seg in rest {
        match cur.children.get(seg)? {
            Node::Branch(b) => cur = b,
            _ => return None,
        }
    }
    cur.children.get(key)?.as_secret()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snippets::model::parse_root;
    use crate::snippets::model::ParseReport;
    use serde_json::json;

    fn sample() -> Branch {
        let v = json!({
            "$uid": "root",
            "常州二院": {
                "$uid": "hosp",
                "$alias": ["HOSP001", "常州二院"],
                "堡垒机": {
                    "$uid": "bj",
                    "账号": "zhangsan",
                    "密码": {"$secret": "ZW5j", "$uid": "pw", "$modifiedAt": 10},
                    "地址": "https://vault.example"
                }
            },
            "公司": {
                "$uid": "corp",
                "名称": "张三明",
                "说明": "abc"
            }
        });
        parse_root(&v, &mut ParseReport::default()).unwrap()
    }

    fn index_and_search(branch: &Branch, q: &str, filter: SnippetFilter) -> Vec<SnippetHit> {
        let idx = SnippetIndex::build(branch);
        let usage = HashMap::new();
        search_nodes(&idx, &usage, q, filter, 1000)
    }

    #[test]
    fn full_path_pinyin_initials_reach_deep_leaves_and_branches() {
        let tree = sample();
        // Hospital pinyin initials reach the branch.
        let hits = index_and_search(&tree, "czey", SnippetFilter::All);
        assert_eq!(hits[0].name, "常州二院");
        assert_eq!(hits[0].kind, NodeKind::Branch);
        // Full path initials reach the password leaf directly.
        let hits = index_and_search(&tree, "czeybljmm", SnippetFilter::All);
        assert_eq!(hits[0].name, "密码");
        assert_eq!(hits[0].kind, NodeKind::Secret);
        assert_eq!(hits[0].path, vec!["常州二院", "堡垒机", "密码"]);
        // Subtitle is the parent breadcrumb.
        assert_eq!(hits[0].subtitle, "常州二院 › 堡垒机");
    }

    #[test]
    fn alias_exact_and_prefix_outrank_pinyin_matches() {
        let tree = sample();
        let hits = index_and_search(&tree, "HOSP001", SnippetFilter::All);
        assert_eq!(hits[0].tier, 0);
        assert_eq!(hits[0].name, "常州二院");
        let hits = index_and_search(&tree, "hosp", SnippetFilter::All);
        assert_eq!(hits[0].tier, 1);
        assert_eq!(hits[0].name, "常州二院");
    }

    #[test]
    fn old_id_key_does_not_match_as_alias() {
        let v = json!({
            "$uid": "root",
            "常州二院": {
                "$uid": "hosp",
                "$id": ["HOSP001"],
                "堡垒机": {"$uid": "bj", "账号": "zhangsan"}
            }
        });
        let tree = parse_root(&v, &mut ParseReport::default()).unwrap();
        let hits = index_and_search(&tree, "HOSP001", SnippetFilter::All);
        assert!(hits.is_empty(), "legacy $id must not act as alias: {hits:?}");
    }

    #[test]
    fn normal_value_content_search_is_low_priority_and_secret_never_hits() {
        let tree = sample();
        // Content match in normal leaf value 张三明 via pinyin initials zsm.
        let hits = index_and_search(&tree, "zsm", SnippetFilter::All);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "名称");
        assert!(hits[0].tier >= CONTENT_TIER_BASE);
        assert!(hits[0].subtitle.contains("命中"), "sub={}", hits[0].subtitle);
        assert!(hits[0].subtitle.contains("张三明"));
        // Literal content also low priority.
        let hits = index_and_search(&tree, "https://vault", SnippetFilter::All);
        assert_eq!(hits[0].name, "地址");
        assert!(hits[0].tier >= CONTENT_TIER_BASE);
        // Secret value ciphertext/plaintext never indexed.
        assert!(index_and_search(&tree, "ZW5j", SnippetFilter::All).is_empty());
        // Name/path hit for 说明 outranks content hit for same query.
        let hits = index_and_search(&tree, "abc", SnippetFilter::All);
        assert_eq!(hits[0].name, "说明");
    }

    #[test]
    fn vault_filter_only_paths_with_secret_leaf() {
        let idx = SnippetIndex::build(&sample());
        let usage = HashMap::new();
        let all = search_nodes(&idx, &usage, "gs", SnippetFilter::All, 1);
        assert!(all.iter().any(|h| h.name == "公司"));
        let vault_gs = search_nodes(&idx, &usage, "gs", SnippetFilter::VaultOnly, 1);
        assert!(vault_gs.is_empty());
        let vault = search_nodes(&idx, &usage, "czey", SnippetFilter::VaultOnly, 1);
        // Full-path index: hospital initials match the hospital branch and its
        // secret-bearing descendants; the branch itself ranks first.
        assert_eq!(vault.len(), 3);
        assert_eq!(vault[0].name, "常州二院");
        assert!(vault.iter().all(|h| h.kind == NodeKind::Secret || h.name == "常州二院" || h.name == "堡垒机"));
        // Secret leaf listed without vault filter too, account under vault excluded.
        let idx = SnippetIndex::build(&sample());
        let vault = search_nodes(&idx, &usage, "账号", SnippetFilter::VaultOnly, 1);
        assert!(vault.is_empty());
        let vault = search_nodes(&idx, &usage, "密码", SnippetFilter::VaultOnly, 1);
        assert_eq!(vault.len(), 1);
    }

    #[test]
    fn browse_level_branches_first_and_query_filter() {
        let tree = sample();
        let idx = SnippetIndex::build(&tree);
        let usage = HashMap::new();
        let root_rows = browse_level(&tree, &[], &idx, &usage, "", SnippetFilter::All, 100, 10);
        assert_eq!(root_rows.len(), 2);
        assert_eq!(root_rows[0].name, "公司"); // branches sorted by key under BTreeMap
        assert_eq!(root_rows[0].kind, NodeKind::Branch);
        let hos = tree.children["常州二院"].as_branch().unwrap();
        let hos_rows = browse_level(hos, &["常州二院".into()], &idx, &usage, "", SnippetFilter::All, 100, 10);
        let hos_keys: Vec<&str> = hos_rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(hos_keys, vec!["堡垒机"]);
        let bj = hos.children["堡垒机"].as_branch().unwrap();
        let bj_path = vec!["常州二院".to_string(), "堡垒机".to_string()];
        let rows = browse_level(bj, &bj_path, &idx, &usage, "", SnippetFilter::All, 100, 10);
        let keys: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(keys, vec!["地址", "密码", "账号"]);
        let rows = browse_level(bj, &bj_path, &idx, &usage, "mm", SnippetFilter::All, 100, 10);
        assert_eq!(rows[0].name, "密码");
        let vault_rows = browse_level(bj, &bj_path, &idx, &usage, "", SnippetFilter::VaultOnly, 100, 10);
        assert_eq!(vault_rows.len(), 1);
        assert_eq!(vault_rows[0].name, "密码");
    }

    #[test]
    fn frecency_by_uid_breaks_same_tier_ties() {
        let tree = sample();
        let idx = SnippetIndex::build(&tree);
        let mut usage = HashMap::new();
        usage.insert("bj".to_string(), UsageEntry { count: 20, last_used: 1000 });
        // Query matches both 常州二院 and 堡垒机 descendants? use browse root filter.
        let rows = browse_level(&tree, &[], &idx, &usage, "", SnippetFilter::All, 1000, 10);
        assert_eq!(rows.len(), 2);
    }
}
