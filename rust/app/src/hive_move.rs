//! Port of `src/main/hiveMove.ts`: pure rules of a hive move (`config:changeHome`,
//! mode 'move'). The hive's key is a hash of its home, so a move gives it a new key;
//! and the copy overwrites the target's hive data, so the target must not be another
//! hive's.
//!
//! API publique : [`MoveTargetOpts`], [`move_target_taken`], [`merge_last_run`].

use serde_json::{Map, Value};

pub struct MoveTargetOpts<'a> {
    pub old_home: &'a str,
    pub moving_repos: &'a [String],
    /// `config.repoHarnesses`, as raw JSON values (a non-string link is skipped).
    pub links: &'a Map<String, Value>,
    pub normalize: &'a dyn Fn(&str) -> String,
    pub holds_harness_data: bool,
}

/// Whether a 'move' into `target` would overwrite another (closed) hive: the folder
/// already holds hive data, or a repo outside the moving hive is linked to it.
pub fn move_target_taken(target: &str, opts: &MoveTargetOpts) -> bool {
    if opts.holds_harness_data {
        return true;
    }
    for (repo, home) in opts.links {
        let Some(home) = home.as_str().filter(|h| !h.is_empty()) else {
            continue;
        };
        if opts.moving_repos.iter().any(|r| r == repo) {
            continue;
        }
        let h = (opts.normalize)(home);
        if h != opts.old_home && h == target {
            return true;
        }
    }
    false
}

/// The context-trigger last-run map of a moved hive under its new key: per rule, the
/// latest instant of the moved hive and of what the new key had.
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
            .is_some_and(|cur| cur >= at_n);
        if !keep {
            out.insert(rule.clone(), at.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn links(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap_or_default()
    }

    fn taken(target: &str, l: &Map<String, Value>, moving: &[&str], holds: bool) -> bool {
        let moving: Vec<String> = moving.iter().map(|s| s.to_string()).collect();
        let id = |h: &str| h.to_string();
        move_target_taken(
            target,
            &MoveTargetOpts {
                old_home: "/h/old",
                moving_repos: &moving,
                links: l,
                normalize: &id,
                holds_harness_data: holds,
            },
        )
    }

    #[test]
    fn empty_unlinked_target_allowed() {
        let l = links(json!({"/code/a": "/h/old"}));
        assert!(!taken("/h/new", &l, &["/code/a"], false));
    }

    #[test]
    fn target_with_data_refused() {
        assert!(taken("/h/new", &Map::new(), &["/code/a"], true));
    }

    #[test]
    fn closed_hive_home_refused() {
        let l = links(json!({"/code/a": "/h/old", "/code/b": "/h/closed"}));
        assert!(taken("/h/closed", &l, &["/code/a"], false));
        assert!(!taken("/h/new", &l, &["/code/a"], false));
    }

    #[test]
    fn links_compared_normalized() {
        let l = links(json!({"/code/b": "~/closed/"}));
        let moving = vec!["/code/a".to_string()];
        let norm = |h: &str| {
            h.replacen('~', "/home/u", 1)
                .trim_end_matches('/')
                .to_string()
        };
        let opts = MoveTargetOpts {
            old_home: "/h/old",
            moving_repos: &moving,
            links: &l,
            normalize: &norm,
            holds_harness_data: false,
        };
        assert!(move_target_taken("/home/u/closed", &opts));
        let own = links(json!({"/code/a": "/h/new"}));
        assert!(!taken("/h/new", &own, &["/code/a"], false));
    }

    #[test]
    fn merge_keeps_latest() {
        let m = |v: Value| v.as_object().cloned().unwrap_or_default();
        assert_eq!(
            Value::Object(merge_last_run(
                Some(&m(json!({"compact": 5, "clear": 1}))),
                None
            )),
            json!({"compact": 5, "clear": 1})
        );
        assert_eq!(
            Value::Object(merge_last_run(
                Some(&m(json!({"compact": 5, "clear": 1}))),
                Some(&m(json!({"clear": 3})))
            )),
            json!({"clear": 3, "compact": 5})
        );
        assert_eq!(
            Value::Object(merge_last_run(None, Some(&m(json!({"clear": 3}))))),
            json!({"clear": 3})
        );
    }
}
