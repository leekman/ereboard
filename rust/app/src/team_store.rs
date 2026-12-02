//! Port of `src/main/teamStore.ts`: monorepo scope + remembered teams, stored under
//! `<home>/teams/<repoSlug>/`.
//!
//! ```text
//! floor.json                                  { enabled, scope, teamId? } for the floor
//! <scopeKey>/<createdAt-compact>-<id>.json    one remembered team
//! ```
//!
//! API publique :
//! - [`FloorScope`], [`SavedTeam`] ;
//! - [`scope_key`], [`read_floor_scope`], [`write_floor_scope`], [`list_teams`],
//!   [`save_team`], [`touch_team`], [`forget_team`] ;
//! - constantes miroir [`MAX_SCOPE`], [`MAX_TEAM_SUMMARY`], [`TEAM_ID_RE`].
//!
//! Les entrées venues du renderer (`write_floor_scope`, `save_team`) sont prises en JSON
//! brut et validées ici, comme l'original ; une validation ratée rend `Err` (le `throw`).

use crate::config::shared_or;
use crate::path_util::join;
use crate::roster::{iso_now, repo_slug, sha1_hex8, slug40};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::Path;

// miroir de src/shared/scopeLimits.ts
pub const MAX_SCOPE: usize = 40;
// miroir de src/shared/scopeLimits.ts
pub const MAX_TEAM_SUMMARY: usize = 300;
// miroir de src/shared/scopeLimits.ts
pub static TEAM_ID_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[A-Za-z0-9-]{1,64}$").expect("static regex"));

static TEAM_FILE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[0-9TZ]+-(.+)\.json$").expect("static regex"));

const MAX_AGENTS: usize = 50;

/// `teamId` = the remembered team the floor's current team came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FloorScope {
    pub enabled: bool,
    pub scope: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedTeam {
    pub id: String,
    pub repo_root: String,
    pub scope: Vec<String>,
    pub summary: String,
    pub created_at: String,
    pub used_at: String,
    pub agents: Vec<Value>,
    pub queues: Map<String, Value>,
}

/// `isSafeRelPath` (shared-core).
fn is_safe_rel_path(p: &str) -> bool {
    shared_or(|| shared_core::port::is_safe_rel_path(p.to_string()), true)
}

/// Validated, de-duplicated, sorted copy of a scope. `Err` on an unsafe path.
fn clean_scope(scope: &Value) -> Result<Vec<String>, String> {
    let Some(list) = scope.as_array().filter(|l| l.len() <= MAX_SCOPE) else {
        return Err("invalid scope".into());
    };
    let mut out: Vec<String> = vec![];
    for p in list {
        match p.as_str() {
            Some(s) if is_safe_rel_path(s) => {
                if !out.iter().any(|o| o == s) {
                    out.push(s.to_string());
                }
            }
            _ => return Err("unsafe scope path".into()),
        }
    }
    out.sort();
    Ok(out)
}

fn clean_scope_list(scope: &[String]) -> Result<Vec<String>, String> {
    clean_scope(&Value::from(scope.to_vec()))
}

fn check_id(id: &Value) -> Result<String, String> {
    match id.as_str() {
        Some(s) if TEAM_ID_RE.is_match(s) => Ok(s.to_string()),
        _ => Err("invalid team id".into()),
    }
}

/// `scopeKey`: readable label (or `all`) + 8 hex of sha1 of the sorted scope.
pub fn scope_key(scope: &[String]) -> String {
    let mut sorted = scope.to_vec();
    sorted.sort();
    let label = if sorted.is_empty() {
        "all".to_string()
    } else {
        let s = slug40(&sorted.join("+"));
        if s.is_empty() { "scope".into() } else { s }
    };
    format!("{label}-{}", sha1_hex8(&sorted.join("\n")))
}

fn repo_dir(home: &str, repo_root: &str) -> String {
    join(&[home, "teams", &repo_slug(repo_root)])
}

fn atomic_write(file: &str, data: &impl Serialize) -> Result<(), String> {
    let short = uuid::Uuid::new_v4().to_string()[..8].to_string();
    let tmp = format!("{file}.{}.{short}.tmp", std::process::id());
    let body = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file).map_err(|e| e.to_string())
}

/// `readFloorScope`: `None` when absent or invalid; a bad `teamId` is dropped.
pub fn read_floor_scope(home: &str, repo_root: &str) -> Option<FloorScope> {
    let raw =
        std::fs::read_to_string(join(&[repo_dir(home, repo_root).as_str(), "floor.json"])).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let enabled = v.get("enabled")?.as_bool()?;
    let scope = v.get("scope").filter(|s| s.is_array())?;
    let scope = clean_scope(scope).ok()?;
    let team_id = v
        .get("teamId")
        .and_then(Value::as_str)
        .filter(|t| TEAM_ID_RE.is_match(t))
        .map(String::from);
    Some(FloorScope {
        enabled,
        scope,
        team_id,
    })
}

/// `writeFloorScope`: `s` is the renderer's `{ enabled, scope, teamId? }`.
pub fn write_floor_scope(home: &str, repo_root: &str, s: &Value) -> Result<(), String> {
    let scope = clean_scope(s.get("scope").unwrap_or(&Value::Null))?;
    let team_id = match s.get("teamId") {
        None | Some(Value::Null) => None,
        Some(id) => Some(check_id(id)?),
    };
    let enabled = match s.get("enabled") {
        Some(Value::Bool(b)) => *b,
        Some(Value::Null) | None => false,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(t)) => !t.is_empty(),
        Some(_) => true,
    };
    let dir = repo_dir(home, repo_root);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    atomic_write(
        &join(&[dir.as_str(), "floor.json"]),
        &FloorScope {
            enabled,
            scope,
            team_id,
        },
    )
}

/// Team file names in a scope folder, with the id parsed out of the name.
fn team_files(dir: &str) -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut out = vec![];
    for e in rd.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(c) = TEAM_FILE_RE.captures(&name) {
            let id = c[1].to_string();
            if TEAM_ID_RE.is_match(&id) {
                out.push((name, id));
            }
        }
    }
    out.sort();
    out
}

fn js_string(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

fn read_team(file: &str) -> Option<SavedTeam> {
    let parsed = std::fs::read_to_string(file)
        .map_err(|e| e.to_string())
        .and_then(|raw| serde_json::from_str::<Value>(&raw).map_err(|e| e.to_string()));
    let v = match parsed {
        Ok(v) => v,
        Err(e) => {
            log::warn!("[teamStore] skipping unreadable team file {file} {e}");
            return None;
        }
    };
    let id = v.get("id")?.as_str()?.to_string();
    let agents = v.get("agents")?.as_array()?.clone();
    let scope = v.get("scope")?.as_array()?;
    let created_at = v.get("createdAt")?.as_str()?.to_string();
    let used_at = v.get("usedAt")?.as_str()?.to_string();
    Some(SavedTeam {
        id,
        repo_root: js_string(v.get("repoRoot")),
        scope: scope
            .iter()
            .filter_map(|s| s.as_str().map(String::from))
            .collect(),
        summary: js_string(v.get("summary")),
        created_at,
        used_at,
        agents,
        queues: v
            .get("queues")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
    })
}

/// `listTeams`: the remembered teams of a scope, most recently used first.
pub fn list_teams(home: &str, repo_root: &str, scope: &[String]) -> Result<Vec<SavedTeam>, String> {
    let dir = join(&[
        repo_dir(home, repo_root).as_str(),
        &scope_key(&clean_scope_list(scope)?),
    ]);
    let mut teams: Vec<SavedTeam> = team_files(&dir)
        .into_iter()
        .filter_map(|(name, _)| read_team(&join(&[dir.as_str(), name.as_str()])))
        .collect();
    teams.sort_by(|a, b| b.used_at.cmp(&a.used_at));
    Ok(teams)
}

/// `saveTeam`: `t` is the renderer's `{ scope, summary, agents, queues, id? }`. With an
/// id it updates that team in place (same file, same `createdAt`).
pub fn save_team(home: &str, repo_root: &str, t: &Value) -> Result<SavedTeam, String> {
    let scope = clean_scope(t.get("scope").unwrap_or(&Value::Null))?;
    let agents = match t.get("agents").and_then(Value::as_array) {
        Some(a) if a.len() <= MAX_AGENTS => a.clone(),
        _ => return Err("invalid agents".into()),
    };
    let Some(queues) = t.get("queues").and_then(Value::as_object).cloned() else {
        return Err("invalid queues".into());
    };
    let summary: String = t
        .get("summary")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(MAX_TEAM_SUMMARY)
        .collect();
    if agents.is_empty() && summary.is_empty() {
        return Err("empty team".into());
    }
    let id = match t.get("id") {
        None => uuid::Uuid::new_v4().to_string(),
        Some(id) => check_id(id)?,
    };
    let dir = join(&[repo_dir(home, repo_root).as_str(), &scope_key(&scope)]);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let now = iso_now();
    let existing = team_files(&dir).into_iter().find(|(_, i)| *i == id);
    let prev = existing
        .as_ref()
        .and_then(|(name, _)| read_team(&join(&[dir.as_str(), name.as_str()])));
    let created_at = prev.map(|p| p.created_at).unwrap_or_else(|| now.clone());
    let saved = SavedTeam {
        id: id.clone(),
        repo_root: repo_root.to_string(),
        scope,
        summary,
        created_at: created_at.clone(),
        used_at: now,
        agents,
        queues,
    };
    let name = match existing {
        Some((name, _)) => name,
        None => format!("{}-{id}.json", created_at.replace(['-', ':', '.'], "")),
    };
    atomic_write(&join(&[dir.as_str(), name.as_str()]), &saved)?;
    Ok(saved)
}

/// `touchTeam`: bumps `usedAt` of a remembered team (no-op when unknown).
pub fn touch_team(home: &str, repo_root: &str, scope: &[String], id: &str) -> Result<(), String> {
    check_id(&Value::from(id))?;
    let dir = join(&[
        repo_dir(home, repo_root).as_str(),
        &scope_key(&clean_scope_list(scope)?),
    ]);
    let Some((name, _)) = team_files(&dir).into_iter().find(|(_, i)| i == id) else {
        return Ok(());
    };
    let file = join(&[dir.as_str(), name.as_str()]);
    if let Some(mut t) = read_team(&file) {
        t.used_at = iso_now();
        atomic_write(&file, &t)?;
    }
    Ok(())
}

/// `forgetTeam`: removes one remembered team; `true` when it is gone.
pub fn forget_team(
    home: &str,
    repo_root: &str,
    scope: &[String],
    id: &str,
) -> Result<bool, String> {
    check_id(&Value::from(id))?;
    let dir = join(&[
        repo_dir(home, repo_root).as_str(),
        &scope_key(&clean_scope_list(scope)?),
    ]);
    let Some((name, _)) = team_files(&dir).into_iter().find(|(_, i)| i == id) else {
        return Ok(false);
    };
    let file = join(&[dir.as_str(), name.as_str()]);
    let _ = std::fs::remove_file(&file);
    Ok(!Path::new(&file).exists())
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

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn team(summary: &str, scope: &[&str]) -> Value {
        json!({ "scope": scope, "summary": summary, "agents": [{ "id": "a1" }], "queues": { "a1": [] } })
    }

    fn team_dir(home: &str, scope: &[&str]) -> String {
        join(&[home, "teams", &repo_slug(REPO), &scope_key(&s(scope))])
    }

    fn sleep() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    fn list_ids(home: &str, scope: &[&str]) -> Vec<String> {
        list_teams(home, REPO, &s(scope))
            .expect("list")
            .into_iter()
            .map(|t| t.id)
            .collect()
    }

    #[test]
    fn scope_key_is_order_independent() {
        assert_eq!(
            scope_key(&s(&["live", "core"])),
            scope_key(&s(&["core", "live"]))
        );
        assert!(scope_key(&[]).starts_with("all-"));
        assert_ne!(scope_key(&s(&["core"])), scope_key(&s(&["live"])));
    }

    #[test]
    fn save_list_touch_ordering() {
        let (_d, home) = tmp_home();
        let a = save_team(&home, REPO, &team("first", &["core", "live"])).expect("a");
        sleep();
        let b = save_team(&home, REPO, &team("second", &["core", "live"])).expect("b");
        assert_eq!(
            list_ids(&home, &["core", "live"]),
            vec![b.id.clone(), a.id.clone()]
        );
        sleep();
        touch_team(&home, REPO, &s(&["live", "core"]), &a.id).expect("touch");
        assert_eq!(
            list_ids(&home, &["core", "live"]),
            vec![a.id.clone(), b.id.clone()]
        );
        assert!(list_ids(&home, &["core"]).is_empty());
    }

    #[test]
    fn save_with_id_updates_in_place() {
        let (_d, home) = tmp_home();
        let a = save_team(&home, REPO, &team("v1", &["core", "live"])).expect("a");
        sleep();
        let mut t = team("v2", &["core", "live"]);
        t["id"] = json!(a.id);
        let b = save_team(&home, REPO, &t).expect("b");
        assert_eq!(b.id, a.id);
        assert_eq!(b.created_at, a.created_at);
        assert_eq!(
            std::fs::read_dir(team_dir(&home, &["core", "live"]))
                .expect("rd")
                .count(),
            1
        );
        assert_eq!(
            list_teams(&home, REPO, &s(&["core", "live"])).expect("l")[0].summary,
            "v2"
        );
    }

    #[test]
    fn forget_removes_only_that_file() {
        let (_d, home) = tmp_home();
        let a = save_team(&home, REPO, &team("a", &["core", "live"])).expect("a");
        let b = save_team(&home, REPO, &team("b", &["core", "live"])).expect("b");
        assert_eq!(
            forget_team(&home, REPO, &s(&["core", "live"]), &a.id),
            Ok(true)
        );
        assert_eq!(
            forget_team(&home, REPO, &s(&["core", "live"]), &a.id),
            Ok(false)
        );
        assert_eq!(list_ids(&home, &["core", "live"]), vec![b.id]);
    }

    #[test]
    fn floor_scope_round_trip_and_team_id() {
        let (_d, home) = tmp_home();
        assert_eq!(read_floor_scope(&home, REPO), None);
        write_floor_scope(
            &home,
            REPO,
            &json!({ "enabled": true, "scope": ["live", "core"] }),
        )
        .expect("w");
        assert_eq!(
            read_floor_scope(&home, REPO),
            Some(FloorScope {
                enabled: true,
                scope: s(&["core", "live"]),
                team_id: None
            })
        );
        write_floor_scope(
            &home,
            REPO,
            &json!({ "enabled": true, "scope": ["core"], "teamId": "abc-123" }),
        )
        .expect("w");
        assert_eq!(
            read_floor_scope(&home, REPO).expect("r").team_id.as_deref(),
            Some("abc-123")
        );
        write_floor_scope(&home, REPO, &json!({ "enabled": true, "scope": ["core"] })).expect("w");
        assert_eq!(read_floor_scope(&home, REPO).expect("r").team_id, None);

        // Missing sub-project stays in the stored scope.
        write_floor_scope(
            &home,
            REPO,
            &json!({ "enabled": true, "scope": ["gone/dir"] }),
        )
        .expect("w");
        assert_eq!(
            read_floor_scope(&home, REPO).expect("r").scope,
            s(&["gone/dir"])
        );
        let t = save_team(&home, REPO, &team("s", &["gone/dir"])).expect("t");
        assert_eq!(
            list_teams(&home, REPO, &s(&["gone/dir"])).expect("l")[0].scope,
            s(&["gone/dir"])
        );
        assert_eq!(t.repo_root, REPO);
    }

    #[test]
    fn floor_scope_rejects_bad_team_id_on_write_and_drops_it_on_read() {
        let (_d, home) = tmp_home();
        let e = write_floor_scope(
            &home,
            REPO,
            &json!({ "enabled": true, "scope": [], "teamId": "../evil" }),
        );
        assert_eq!(e, Err("invalid team id".into()));
        let e = write_floor_scope(
            &home,
            REPO,
            &json!({ "enabled": true, "scope": [], "teamId": 42 }),
        );
        assert_eq!(e, Err("invalid team id".into()));
        let file = join(&[home.as_str(), "teams", &repo_slug(REPO), "floor.json"]);
        std::fs::create_dir_all(crate::path_util::dirname(&file)).expect("mkdir");
        std::fs::write(
            &file,
            json!({ "enabled": true, "scope": [], "teamId": "bad id!" }).to_string(),
        )
        .expect("w");
        assert_eq!(
            read_floor_scope(&home, REPO),
            Some(FloorScope {
                enabled: true,
                scope: vec![],
                team_id: None
            })
        );
    }

    #[test]
    #[ignore = "attend shared-core: is_safe_rel_path"]
    fn rejects_unsafe_scope_paths() {
        let (_d, home) = tmp_home();
        assert!(save_team(&home, REPO, &team("x", &["../x"])).is_err());
        assert!(
            write_floor_scope(&home, REPO, &json!({ "enabled": true, "scope": ["../x"] })).is_err()
        );
        assert!(list_teams(&home, REPO, &s(&["/abs"])).is_err());
    }

    #[test]
    fn validation_and_corrupted_files() {
        let (_d, home) = tmp_home();
        assert!(
            save_team(
                &home,
                REPO,
                &json!({ "scope": [], "summary": "  ", "agents": [], "queues": {} })
            )
            .is_err()
        );
        assert!(
            save_team(
                &home,
                REPO,
                &json!({ "scope": [], "summary": "s", "agents": "no", "queues": {} })
            )
            .is_err()
        );
        assert!(
            save_team(
                &home,
                REPO,
                &json!({ "scope": [], "summary": "s", "agents": [], "queues": [] })
            )
            .is_err()
        );
        let mut evil = team("s", &["core", "live"]);
        evil["id"] = json!("../evil");
        assert!(save_team(&home, REPO, &evil).is_err());
        assert!(touch_team(&home, REPO, &[], "a/b").is_err());
        assert!(forget_team(&home, REPO, &[], "..").is_err());
        assert!(
            save_team(
                &home,
                REPO,
                &json!({ "scope": "x", "summary": "s", "agents": [], "queues": {} })
            )
            .is_err()
        );
        let long =
            save_team(&home, REPO, &team(&"x".repeat(500), &["core", "live"])).expect("long");
        assert_eq!(long.summary.chars().count(), 300);
        let ok = save_team(&home, REPO, &team("good", &["core", "live"])).expect("ok");
        std::fs::write(
            join(&[team_dir(&home, &["core", "live"]).as_str(), "2000-bad.json"]),
            "{nope",
        )
        .expect("w");
        let ids = list_ids(&home, &["core", "live"]);
        assert!(ids.contains(&ok.id));
        assert_eq!(ids.len(), 2);
    }

    #[test]
    fn saved_file_name_and_shape() {
        let (_d, home) = tmp_home();
        let t = save_team(&home, REPO, &team("s", &["core"])).expect("t");
        let names: Vec<String> = std::fs::read_dir(team_dir(&home, &["core"]))
            .expect("rd")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec![format!(
                "{}-{}.json",
                t.created_at.replace(['-', ':', '.'], ""),
                t.id
            )]
        );
        assert!(TEAM_FILE_RE.is_match(&names[0]));
        let v = serde_json::to_value(&t).expect("ser");
        let keys: Vec<&String> = v.as_object().expect("obj").keys().collect();
        assert_eq!(
            keys,
            vec![
                "id",
                "repoRoot",
                "scope",
                "summary",
                "createdAt",
                "usedAt",
                "agents",
                "queues"
            ]
        );
    }
}
