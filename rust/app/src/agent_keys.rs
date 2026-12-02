//! Port of `src/main/agentKeys.ts`.
//!
//! Agent ids repeat across hives (every hive has a `god`), so app-global stores key an
//! agent by `<hiveKey>:<agentId>`.

use std::collections::BTreeSet;

/// The app-global key of an agent: `<8-hex hive key>:<agent id>`.
pub fn qualify(key: &str, agent_id: &str) -> String {
    format!("{key}:{agent_id}")
}

/// Qualify every legacy (colon-less) entry with `legacy_key`. Sorted, de-duplicated, idempotent.
pub fn migrate_paused_agents(list: &[String], legacy_key: &str) -> Vec<String> {
    let mut out = BTreeSet::new();
    for entry in list {
        if entry.is_empty() {
            continue;
        }
        out.insert(if entry.contains(':') {
            entry.clone()
        } else {
            qualify(legacy_key, entry)
        });
    }
    out.into_iter().collect()
}

/// The bare agent ids of hive `key` found in the qualified list.
pub fn paused_agents_of_hive(key: &str, list: &[String]) -> Vec<String> {
    let prefix = format!("{key}:");
    list.iter()
        .filter_map(|e| e.strip_prefix(&prefix).map(str::to_string))
        .collect()
}

/// The list after setting/clearing the pause of one hive's agent. Sorted.
pub fn with_auto_delivery_paused(
    key: &str,
    agent_id: &str,
    paused: bool,
    list: &[String],
) -> Vec<String> {
    let mut set: BTreeSet<String> = list.iter().cloned().collect();
    if paused {
        set.insert(qualify(key, agent_id));
    } else {
        set.remove(&qualify(key, agent_id));
    }
    set.into_iter().collect()
}

/// The list after a hive changed key. Sorted, de-duplicated.
pub fn rekey_paused_agents(list: &[String], old_key: &str, new_key: &str) -> Vec<String> {
    let prefix = format!("{old_key}:");
    let out: BTreeSet<String> = list
        .iter()
        .map(|e| match e.strip_prefix(&prefix) {
            Some(rest) => qualify(new_key, rest),
            None => e.clone(),
        })
        .collect();
    out.into_iter().collect()
}

/// Split an app-global agent key back into its parts.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Unqualified {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub agent_id: String,
}

pub fn unqualify(k: &str) -> Unqualified {
    match k.find(':') {
        None => Unqualified {
            key: None,
            agent_id: k.to_string(),
        },
        Some(i) => Unqualified {
            key: Some(k[..i].to_string()),
            agent_id: k[i + 1..].to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn qualify_prefixes() {
        assert_eq!(qualify("abc12345", "god"), "abc12345:god");
    }

    #[test]
    fn migrate_sorted_idempotent() {
        let once = migrate_paused_agents(&v(&["god", "abc12345:x"]), "deadbeef");
        assert_eq!(once, v(&["abc12345:x", "deadbeef:god"]));
        assert_eq!(migrate_paused_agents(&once, "deadbeef"), once);
        assert_eq!(
            migrate_paused_agents(&v(&["god", "god"]), "deadbeef"),
            v(&["deadbeef:god"])
        );
    }

    #[test]
    fn pause_of_god_in_a_does_not_touch_b() {
        let list = with_auto_delivery_paused("aaaaaaaa", "god", true, &[]);
        assert_eq!(paused_agents_of_hive("aaaaaaaa", &list), v(&["god"]));
        assert!(paused_agents_of_hive("bbbbbbbb", &list).is_empty());
        assert!(with_auto_delivery_paused("aaaaaaaa", "god", false, &list).is_empty());
    }

    #[test]
    fn rekey() {
        let list = v(&["aaaaaaaa:god", "aaaaaaaa:alice", "bbbbbbbb:god"]);
        let out = rekey_paused_agents(&list, "aaaaaaaa", "cccccccc");
        assert_eq!(out, v(&["bbbbbbbb:god", "cccccccc:alice", "cccccccc:god"]));
        assert_eq!(
            paused_agents_of_hive("cccccccc", &out),
            v(&["alice", "god"])
        );
        assert!(paused_agents_of_hive("aaaaaaaa", &out).is_empty());
        assert_eq!(
            rekey_paused_agents(&v(&["bbbbbbbb:x"]), "aaaaaaaa", "cccccccc"),
            v(&["bbbbbbbb:x"])
        );
        assert_eq!(
            rekey_paused_agents(&v(&["aaaaaaaab:x"]), "aaaaaaaa", "cccccccc"),
            v(&["aaaaaaaab:x"])
        );
    }

    #[test]
    fn unqualify_splits() {
        assert_eq!(
            unqualify("god"),
            Unqualified {
                key: None,
                agent_id: "god".into()
            }
        );
        assert_eq!(
            unqualify("k:a:b"),
            Unqualified {
                key: Some("k".into()),
                agent_id: "a:b".into()
            }
        );
    }
}
