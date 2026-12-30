//! In-memory session restore after pasting a leaf.
//!
//! After a leaf is pasted, the parent path and the pasted key are remembered
//! together with the timestamp. If the launcher is woken again within 2 minutes
//! with no search input, it re-opens that parent branch and selects the sibling
//! adjacent to the last pasted leaf (next item, or previous when it was last).
//! Timeout or Esc back to the root clears the state. Nothing here is persisted.

pub const RESTORE_TTL_MS: i64 = 120_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreState {
    pub path: Vec<String>,
    pub last_key: String,
    pub at_ms: i64,
}

impl RestoreState {
    pub fn record(parent_path: &[String], leaf_key: &str, now_ms: i64) -> Self {
        Self { path: parent_path.to_vec(), last_key: leaf_key.to_string(), at_ms: now_ms }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestorePlan {
    /// Branch path to open (empty = root).
    pub path: Vec<String>,
    /// Sibling key to select by default, if any.
    pub select_key: Option<String>,
    /// True when the caller should drop the stored restore state (timeout).
    pub clear: bool,
}

/// Resolve what to do when the launcher is shown. `children` is the ordered list
/// of child keys of the remembered branch (branches first, then leaves, sorted);
/// pass an empty slice if the branch no longer exists, which clears the state.
pub fn resolve_restore(state: Option<&RestoreState>, now_ms: i64, children: &[String]) -> RestorePlan {
    let Some(st) = state else {
        return RestorePlan { path: Vec::new(), select_key: None, clear: false };
    };
    let age = now_ms.saturating_sub(st.at_ms);
    if age > RESTORE_TTL_MS || age < 0 || children.is_empty() && !st.path.is_empty() {
        return RestorePlan { path: Vec::new(), select_key: None, clear: true };
    }
    let pos = children.iter().position(|k| k == &st.last_key);
    let select_key = pos.and_then(|p| {
        if p + 1 < children.len() {
            Some(children[p + 1].clone())
        } else if p > 0 {
            Some(children[p - 1].clone())
        } else {
            None
        }
    });
    RestorePlan { path: st.path.clone(), select_key, clear: false }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_within_ttl_selects_adjacent_sibling() {
        let st = RestoreState::record(&["常州二院".into(), "堡垒机".into()], "账号", 1000);
        let children: Vec<String> = ["密码", "地址", "账号"].iter().map(|s| s.to_string()).collect();
        let plan = resolve_restore(Some(&st), 1000 + RESTORE_TTL_MS, &children);
        assert!(!plan.clear);
        assert_eq!(plan.path, st.path);
        // 账号 is last -> previous sibling 地址.
        assert_eq!(plan.select_key.as_deref(), Some("地址"));

        let children: Vec<String> = ["账号", "密码", "地址"].iter().map(|s| s.to_string()).collect();
        let plan = resolve_restore(Some(&st), 2000, &children);
        assert_eq!(plan.select_key.as_deref(), Some("密码"));

        let children: Vec<String> = ["地址", "密码", "账号"].iter().map(|s| s.to_string()).collect();
        let plan = resolve_restore(Some(&st), 2000, &children);
        assert_eq!(plan.select_key.as_deref(), Some("密码"));
    }

    #[test]
    fn restore_times_out_and_clears() {
        let st = RestoreState::record(&["A".into()], "k", 1000);
        let children = vec!["k".to_string()];
        let plan = resolve_restore(Some(&st), 1000 + RESTORE_TTL_MS + 1, &children);
        assert!(plan.clear);
        assert!(plan.path.is_empty());
        assert_eq!(plan.select_key, None);
        // Missing branch / no children also clears.
        let plan = resolve_restore(Some(&st), 2000, &[]);
        assert!(plan.clear);
    }

    #[test]
    fn root_restore_and_no_state() {
        let plan = resolve_restore(None, 0, &[]);
        assert!(!plan.clear && plan.path.is_empty() && plan.select_key.is_none());

        let st = RestoreState::record(&[], "leaf", 500);
        let children = vec!["leaf".to_string()];
        let plan = resolve_restore(Some(&st), 600, &children);
        assert!(!plan.clear);
        assert!(plan.path.is_empty());
        assert_eq!(plan.select_key, None); // only child, no adjacent sibling
    }
}
