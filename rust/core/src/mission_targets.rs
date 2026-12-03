//! Port of `src/main/missionTargets.ts`: scheduled missions / context triggers across hives.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionRuntimeView {
    pub key: String,
    pub god_id: Option<String>,
    pub agent_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionTarget {
    pub key: String,
    pub agent_id: String,
}

/// Who a mission reaches: empty / 'god' / 'human' is the orchestrator of each runtime that
/// has one; any other id reaches each runtime that has that agent.
pub fn mission_targets(to: &str, runtimes: &[MissionRuntimeView]) -> Vec<MissionTarget> {
    let mut out = Vec::new();
    let to_god = to.is_empty() || to == "god" || to == "human";
    for rt in runtimes {
        if to_god {
            if let Some(g) = rt.god_id.as_deref().filter(|g| !g.is_empty()) {
                out.push(MissionTarget {
                    key: rt.key.clone(),
                    agent_id: g.to_string(),
                });
            }
        } else if rt.agent_ids.iter().any(|a| a == to) {
            out.push(MissionTarget {
                key: rt.key.clone(),
                agent_id: to.to_string(),
            });
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastRunMigrationPlan {
    pub copy_to: Option<Map<String, Value>>,
    pub delete_legacy: bool,
}

/// Migration of the legacy global `triggers.context.lastRun` kv value to the per-hive key.
pub fn plan_last_run_migration(
    legacy: Option<&Map<String, Value>>,
    home_key: Option<&str>,
    existing: Option<&Map<String, Value>>,
) -> LastRunMigrationPlan {
    match (legacy, home_key.filter(|k| !k.is_empty())) {
        (Some(l), Some(_)) => LastRunMigrationPlan {
            copy_to: if existing.is_some() {
                None
            } else {
                Some(l.clone())
            },
            delete_legacy: true,
        },
        _ => LastRunMigrationPlan {
            copy_to: None,
            delete_legacy: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rts() -> Vec<MissionRuntimeView> {
        vec![
            MissionRuntimeView {
                key: "aaaa".into(),
                god_id: Some("god".into()),
                agent_ids: vec!["alice".into()],
            },
            MissionRuntimeView {
                key: "bbbb".into(),
                god_id: None,
                agent_ids: vec!["alice".into(), "carl".into()],
            },
        ]
    }
    fn t(k: &str, a: &str) -> MissionTarget {
        MissionTarget {
            key: k.into(),
            agent_id: a.into(),
        }
    }

    #[test]
    fn targets() {
        assert_eq!(mission_targets("god", &rts()), vec![t("aaaa", "god")]);
        assert_eq!(mission_targets("", &rts()), vec![t("aaaa", "god")]);
        assert_eq!(mission_targets("human", &rts()), vec![t("aaaa", "god")]);
        assert_eq!(
            mission_targets("alice", &rts()),
            vec![t("aaaa", "alice"), t("bbbb", "alice")]
        );
        assert!(mission_targets("bob", &rts()).is_empty());
    }

    #[test]
    fn last_run_migration() {
        let legacy = json!({"compact": 5})
            .as_object()
            .cloned()
            .unwrap_or_default();
        let existing = json!({"compact": 9})
            .as_object()
            .cloned()
            .unwrap_or_default();
        let p = plan_last_run_migration(Some(&legacy), Some("aaaa"), None);
        assert_eq!(
            p,
            LastRunMigrationPlan {
                copy_to: Some(legacy.clone()),
                delete_legacy: true
            }
        );
        let p = plan_last_run_migration(Some(&legacy), Some("aaaa"), Some(&existing));
        assert_eq!(
            p,
            LastRunMigrationPlan {
                copy_to: None,
                delete_legacy: true
            }
        );
        let none = LastRunMigrationPlan {
            copy_to: None,
            delete_legacy: false,
        };
        assert_eq!(plan_last_run_migration(Some(&legacy), None, None), none);
        assert_eq!(plan_last_run_migration(None, Some("aaaa"), None), none);
    }
}
