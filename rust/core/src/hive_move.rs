//! Port of `src/main/hiveMove.ts`: pure rules of a hive move (`config:changeHome`, 'move').

use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub struct MoveTargetOpts<'a> {
    pub old_home: &'a str,
    pub moving_repos: &'a [String],
    pub links: &'a Map<String, Value>,
    pub normalize: &'a dyn Fn(&str) -> String,
    pub holds_harness_data: bool,
}

/// Whether a 'move' into `target` would overwrite another (closed) hive.
pub fn move_target_taken(target: &str, opts: &MoveTargetOpts) -> bool {
    if opts.holds_harness_data {
        return true;
    }
    for (repo, home) in opts.links {
        let Some(home) = home.as_str() else { continue };
        if home.is_empty() || opts.moving_repos.iter().any(|r| r == repo) {
            continue;
        }
        let h = (opts.normalize)(home);
        if h != opts.old_home && h == target {
            return true;
        }
    }
    false
}

/// The context-trigger last-run map of a moved hive under its new key: per rule, the latest.
/// Insertion order of the JS object is kept (existing first, then new rules of `moved`).
pub fn merge_last_run(
    moved: Option<&Map<String, Value>>,
    existing: Option<&Map<String, Value>>,
) -> Map<String, Value> {
    let mut out = existing.cloned().unwrap_or_default();
    for (rule, at) in moved.into_iter().flatten() {
        let Some(at_n) = at.as_f64() else { continue };
        let keep = out
            .get(rule)
            .and_then(Value::as_f64)
            .is_some_and(|o| o >= at_n);
        if !keep {
            out.insert(rule.clone(), at.clone());
        }
    }
    out
}

/// Convenience over plain maps (sorted), for callers holding typed data.
pub fn merge_last_run_typed(
    moved: Option<&BTreeMap<String, f64>>,
    existing: Option<&BTreeMap<String, f64>>,
) -> BTreeMap<String, f64> {
    let mut out = existing.cloned().unwrap_or_default();
    for (rule, &at) in moved.into_iter().flatten() {
        if !out.get(rule).is_some_and(|&o| o >= at) {
            out.insert(rule.clone(), at);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn m(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap_or_default()
    }

    fn opts<'a>(
        links: &'a Map<String, Value>,
        moving: &'a [String],
        hold: bool,
        norm: &'a dyn Fn(&str) -> String,
    ) -> MoveTargetOpts<'a> {
        MoveTargetOpts {
            old_home: "/h/old",
            moving_repos: moving,
            links,
            normalize: norm,
            holds_harness_data: hold,
        }
    }

    #[test]
    fn move_target_rules() {
        let id = |h: &str| h.to_string();
        let moving = vec!["/code/a".to_string()];
        let l = m(json!({"/code/a": "/h/old"}));
        assert!(!move_target_taken("/h/new", &opts(&l, &moving, false, &id)));
        let empty = Map::new();
        assert!(move_target_taken(
            "/h/new",
            &opts(&empty, &moving, true, &id)
        ));
        let l = m(json!({"/code/a": "/h/old", "/code/b": "/h/closed"}));
        assert!(move_target_taken(
            "/h/closed",
            &opts(&l, &moving, false, &id)
        ));
        assert!(!move_target_taken("/h/new", &opts(&l, &moving, false, &id)));
        let norm = |h: &str| {
            let s = h.replacen('~', "/home/u", 1);
            s.strip_suffix('/').map(str::to_string).unwrap_or(s)
        };
        let l = m(json!({"/code/b": "~/closed/"}));
        assert!(move_target_taken(
            "/home/u/closed",
            &opts(&l, &moving, false, &norm)
        ));
        let l = m(json!({"/code/a": "/h/new"}));
        assert!(!move_target_taken("/h/new", &opts(&l, &moving, false, &id)));
    }

    #[test]
    fn merge_last_run_keeps_latest() {
        let a = m(json!({"compact": 5, "clear": 1}));
        assert_eq!(
            Value::Object(merge_last_run(Some(&a), None)),
            json!({"compact": 5, "clear": 1})
        );
        let e = m(json!({"clear": 3}));
        assert_eq!(
            Value::Object(merge_last_run(Some(&a), Some(&e))),
            json!({"compact": 5, "clear": 3})
        );
        assert_eq!(
            Value::Object(merge_last_run(None, Some(&e))),
            json!({"clear": 3})
        );
        let mut t = BTreeMap::new();
        t.insert("x".to_string(), 2.0);
        assert_eq!(merge_last_run_typed(Some(&t), None)["x"], 2.0);
    }
}
