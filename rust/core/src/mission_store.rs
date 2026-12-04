//! État de mission d'un étage : `<home>/teams/<repoSlug>/mission.json`.
//! Le besoin de la mission et l'équipe habituelle mise de côté (`parked_team_id`).

use crate::path_util::join;
use crate::team_store::{TEAM_ID_RE, atomic_write, repo_dir};
use serde::{Deserialize, Serialize};
use serde_json::Value;

// miroir de src/shared/mission.ts
pub const MAX_MISSION_NEED: usize = 2000;
const MAX_STARTED_AT: usize = 40;
const MAX_KEPT_IDS: usize = 50;
const MAX_KEPT_ID_LEN: usize = 80;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionState {
    pub need: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked_team_id: Option<String>,
    pub started_at: String,
    /// Usual-team agents left on the floor at launch (their PTY resisted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_ids: Option<Vec<String>>,
}

fn mission_file(home: &str, repo_root: &str) -> String {
    join(&[repo_dir(home, repo_root).as_str(), "mission.json"])
}

fn parse(v: &Value) -> Result<MissionState, String> {
    let need = v
        .get("need")
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
        .ok_or("need must be a non-blank string")?;
    let need: String = need.chars().take(MAX_MISSION_NEED).collect();
    let parked_team_id = match v.get("parkedTeamId") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if TEAM_ID_RE.is_match(t) => Some(t.clone()),
        Some(_) => return Err("invalid parkedTeamId".into()),
    };
    let started_at = v
        .get("startedAt")
        .and_then(Value::as_str)
        .filter(|s| s.chars().count() <= MAX_STARTED_AT)
        .ok_or("startedAt must be a string of at most 40 characters")?
        .to_string();
    let kept_ids = match v.get("keptIds") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) if items.len() <= MAX_KEPT_IDS => Some(
            items
                .iter()
                .map(|i| {
                    i.as_str()
                        .filter(|s| !s.is_empty() && s.chars().count() <= MAX_KEPT_ID_LEN)
                        .map(str::to_string)
                        .ok_or("invalid keptIds entry")
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Some(_) => return Err("keptIds must be an array of at most 50 ids".into()),
    };
    Ok(MissionState {
        need,
        parked_team_id,
        started_at,
        kept_ids,
    })
}

/// `None` when the file is absent or invalid.
pub fn read_mission(home: &str, repo_root: &str) -> Option<MissionState> {
    let raw = std::fs::read_to_string(mission_file(home, repo_root)).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    parse(&v).ok()
}

/// `v` is the renderer's `{ need, parkedTeamId?, startedAt, keptIds? }`.
pub fn write_mission(home: &str, repo_root: &str, v: &Value) -> Result<(), String> {
    let state = parse(v)?;
    std::fs::create_dir_all(repo_dir(home, repo_root)).map_err(|e| e.to_string())?;
    atomic_write(&mission_file(home, repo_root), &state)
}

/// Removes the file; an absent file is fine.
pub fn clear_mission(home: &str, repo_root: &str) -> Result<(), String> {
    match std::fs::remove_file(mission_file(home, repo_root)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const REPO: &str = "/work/mono";

    fn tmp_home() -> (tempfile::TempDir, String) {
        let d = tempfile::tempdir().expect("tempdir");
        let h = d.path().to_string_lossy().into_owned();
        (d, h)
    }

    #[test]
    fn round_trip() {
        let (_d, h) = tmp_home();
        let v = json!({ "need": "fix the build", "parkedTeamId": "abc-123", "startedAt": "2026-12-04T10:00:00Z" });
        write_mission(&h, REPO, &v).expect("write");
        assert_eq!(
            read_mission(&h, REPO),
            Some(MissionState {
                need: "fix the build".into(),
                parked_team_id: Some("abc-123".into()),
                started_at: "2026-12-04T10:00:00Z".into(),
                kept_ids: None,
            })
        );
        let v = json!({ "need": "n", "startedAt": "t" });
        write_mission(&h, REPO, &v).expect("write");
        assert_eq!(read_mission(&h, REPO).expect("read").parked_team_id, None);
    }

    #[test]
    fn round_trip_with_kept_ids() {
        let (_d, h) = tmp_home();
        let v = json!({ "need": "n", "parkedTeamId": "abc", "startedAt": "t", "keptIds": ["dwalin", "balin"] });
        write_mission(&h, REPO, &v).expect("write");
        let m = read_mission(&h, REPO).expect("read");
        assert_eq!(
            m.kept_ids,
            Some(vec!["dwalin".to_string(), "balin".to_string()])
        );
        let raw = std::fs::read_to_string(mission_file(&h, REPO)).expect("raw");
        assert!(raw.contains("\"keptIds\""), "{raw}");
        write_mission(
            &h,
            REPO,
            &json!({ "need": "n", "startedAt": "t", "keptIds": null }),
        )
        .expect("write");
        let raw = std::fs::read_to_string(mission_file(&h, REPO)).expect("raw");
        assert!(!raw.contains("keptIds"), "{raw}");
        assert_eq!(read_mission(&h, REPO).expect("read").kept_ids, None);
    }

    #[test]
    fn rejects_bad_kept_ids() {
        let (_d, h) = tmp_home();
        let many: Vec<String> = (0..51).map(|i| format!("a{i}")).collect();
        for v in [
            json!({ "need": "n", "startedAt": "t", "keptIds": "dwalin" }),
            json!({ "need": "n", "startedAt": "t", "keptIds": [3] }),
            json!({ "need": "n", "startedAt": "t", "keptIds": [""] }),
            json!({ "need": "n", "startedAt": "t", "keptIds": ["x".repeat(81)] }),
            json!({ "need": "n", "startedAt": "t", "keptIds": many }),
        ] {
            assert!(write_mission(&h, REPO, &v).is_err(), "{v}");
        }
        assert_eq!(read_mission(&h, REPO), None);
    }

    #[test]
    fn absent_is_none() {
        let (_d, h) = tmp_home();
        assert_eq!(read_mission(&h, REPO), None);
    }

    #[test]
    fn clear_removes_file() {
        let (_d, h) = tmp_home();
        clear_mission(&h, REPO).expect("clear absent");
        write_mission(&h, REPO, &json!({ "need": "n", "startedAt": "t" })).expect("write");
        assert!(read_mission(&h, REPO).is_some());
        clear_mission(&h, REPO).expect("clear");
        assert_eq!(read_mission(&h, REPO), None);
    }

    #[test]
    fn rejects_blank_need_and_bad_team_id() {
        let (_d, h) = tmp_home();
        for v in [
            json!({ "need": "   ", "startedAt": "t" }),
            json!({ "startedAt": "t" }),
            json!({ "need": 3, "startedAt": "t" }),
            json!({ "need": "n", "parkedTeamId": "../x", "startedAt": "t" }),
            json!({ "need": "n", "parkedTeamId": 4, "startedAt": "t" }),
            json!({ "need": "n" }),
            json!({ "need": "n", "startedAt": "x".repeat(41) }),
            json!("nope"),
        ] {
            assert!(write_mission(&h, REPO, &v).is_err(), "{v}");
        }
        assert_eq!(read_mission(&h, REPO), None);
    }

    #[test]
    fn need_cut_to_2000() {
        let (_d, h) = tmp_home();
        write_mission(
            &h,
            REPO,
            &json!({ "need": "é".repeat(2500), "startedAt": "t" }),
        )
        .expect("write");
        assert_eq!(
            read_mission(&h, REPO).expect("read").need.chars().count(),
            2000
        );
    }

    #[test]
    fn invalid_file_reads_as_none() {
        let (_d, h) = tmp_home();
        std::fs::create_dir_all(repo_dir(&h, REPO)).expect("mkdir");
        let f = mission_file(&h, REPO);
        std::fs::write(&f, "not json").expect("w");
        assert_eq!(read_mission(&h, REPO), None);
        std::fs::write(&f, r#"{"need":"","startedAt":"t"}"#).expect("w");
        assert_eq!(read_mission(&h, REPO), None);
    }
}
