//! Port of `src/main/rosterMigration.ts`: one-time split of the legacy shared
//! `<home>/roster.json` into per-repo rosters (`<home>/rosters/<slug>.json`). The legacy
//! file is never modified; a `.migrated` marker makes the migration run once.
//!
//! API publique :
//! - [`AgentLocation`] (l'argument de `ResolveRepo`), [`ExistsFn`],
//!   [`MigrationFallback`], [`MigrationFallbackOpts`], [`MigrationOutcome`] ;
//! - [`plan_legacy_migration`] (async ; rend une liste ordonnée `(repo, snapshot)`,
//!   l'équivalent de la `Map` d'origine) ;
//! - [`migrate_legacy_roster`] (async).

use crate::path_util::{basename, join};
use crate::roster::{RosterSnapshot, RosterStore, repo_roster_path, roster_path};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::future::Future;
use std::path::Path;
use std::sync::Arc;

/// What `ResolveRepo` receives: the agent's folder and worktree, when set.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentLocation {
    pub cwd: Option<String>,
    pub worktree_path: Option<String>,
}

pub type ExistsFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Where an agent goes when its own folder can't be resolved.
#[derive(Clone)]
pub struct MigrationFallback {
    /// The harness home folder: always exists, the "no repo" floor.
    pub home: String,
    /// Normalized registered repos, matched by basename against an agent's `project`.
    pub registered_repos: Vec<String>,
    /// Injected for tests; defaults to `Path::exists`.
    pub exists: Option<ExistsFn>,
}

/// `Partial<MigrationFallback>` for [`migrate_legacy_roster`].
#[derive(Clone, Default)]
pub struct MigrationFallbackOpts {
    pub home: Option<String>,
    pub registered_repos: Option<Vec<String>>,
    pub exists: Option<ExistsFn>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MigrationOutcome {
    pub migrated: bool,
    pub repos: Vec<String>,
}

const LISTS: [&str; 3] = ["agents", "archived", "restorable"];

fn list_mut<'a>(s: &'a mut RosterSnapshot, list: &str) -> &'a mut Vec<Value> {
    match list {
        "agents" => &mut s.agents,
        "archived" => &mut s.archived,
        _ => &mut s.restorable,
    }
}

fn list_of<'a>(s: &'a RosterSnapshot, list: &str) -> &'a Vec<Value> {
    match list {
        "agents" => &s.agents,
        "archived" => &s.archived,
        _ => &s.restorable,
    }
}

/// `str()`: a non-empty string, else `None`.
fn str_of(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn project_repo(
    project: Option<&str>,
    repos: &[String],
    exists: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let project = project?;
    let mut uniq: Vec<&String> = vec![];
    for r in repos {
        if !uniq.contains(&r) {
            uniq.push(r);
        }
    }
    let matches: Vec<&String> = uniq
        .into_iter()
        .filter(|r| basename(r) == project && exists(r))
        .collect();
    if matches.len() == 1 {
        Some(matches[0].clone())
    } else {
        None
    }
}

fn group<'a>(
    groups: &'a mut Vec<(String, RosterSnapshot)>,
    repo: &str,
    saved_at: &str,
) -> &'a mut RosterSnapshot {
    let i = match groups.iter().position(|(r, _)| r == repo) {
        Some(i) => i,
        None => {
            groups.push((repo.to_string(), RosterSnapshot::empty(saved_at)));
            groups.len() - 1
        }
    };
    &mut groups[i].1
}

/// `planLegacyMigration`: groups the legacy roster's entries by resolved repo. God is
/// copied into every group that exists (never creates one); queues and the selection
/// follow their agent. Group keys always exist on disk.
pub async fn plan_legacy_migration<F, Fut>(
    legacy: &RosterSnapshot,
    resolve_repo: F,
    fallback: Option<&MigrationFallback>,
) -> Vec<(String, RosterSnapshot)>
where
    F: Fn(AgentLocation) -> Fut,
    Fut: Future<Output = Option<String>>,
{
    let default_exists = |p: &str| Path::new(p).exists();
    let exists: &dyn Fn(&str) -> bool = match fallback.and_then(|f| f.exists.as_ref()) {
        Some(e) => e.as_ref(),
        None => &default_exists,
    };
    let mut groups: Vec<(String, RosterSnapshot)> = vec![];
    let mut gods: [Vec<Value>; 3] = [vec![], vec![], vec![]];
    let mut repo_of_id: Vec<(String, String)> = vec![];
    let mut god_ids: Vec<String> = vec![];

    for (li, list) in LISTS.iter().enumerate() {
        for entry in list_of(legacy, list) {
            if !entry.is_object() {
                continue;
            }
            if entry.get("isGod") == Some(&Value::Bool(true)) {
                gods[li].push(entry.clone());
                if let Some(gid) = str_of(entry.get("id")) {
                    god_ids.push(gid);
                }
                continue;
            }
            let loc = AgentLocation {
                cwd: str_of(entry.get("cwd")),
                worktree_path: str_of(entry.get("worktreePath")),
            };
            let mut repo = resolve_repo(loc).await;
            if repo.as_deref().is_some_and(|r| !exists(r)) {
                repo = None;
            }
            if repo.is_none()
                && let Some(fb) = fallback
            {
                repo = project_repo(
                    str_of(entry.get("project")).as_deref(),
                    &fb.registered_repos,
                    exists,
                )
                .or_else(|| exists(&fb.home).then(|| fb.home.clone()));
            }
            let Some(repo) = repo else {
                continue; // no fallback: stays in roster.json only
            };
            list_mut(group(&mut groups, &repo, &legacy.saved_at), list).push(entry.clone());
            if let Some(id) = str_of(entry.get("id")) {
                repo_of_id.retain(|(i, _)| *i != id);
                repo_of_id.push((id, repo));
            }
        }
    }

    for (_, g) in groups.iter_mut() {
        for (li, list) in LISTS.iter().enumerate() {
            let mut merged = gods[li].clone();
            merged.extend(list_of(g, list).iter().cloned());
            *list_mut(g, list) = merged;
        }
    }

    let lookup = |id: &str| {
        repo_of_id
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, r)| r.clone())
    };
    for (id, q) in &legacy.queues {
        if god_ids.contains(id) {
            for (_, g) in groups.iter_mut() {
                g.queues.insert(id.clone(), q.clone());
            }
            continue;
        }
        if let Some(repo) = lookup(id) {
            group(&mut groups, &repo, &legacy.saved_at)
                .queues
                .insert(id.clone(), q.clone());
        }
    }
    if let Some(sel) = legacy.selected_id.as_deref().filter(|s| !s.is_empty()) {
        if god_ids.iter().any(|g| g == sel) {
            for (_, g) in groups.iter_mut() {
                g.selected_id = Some(sel.to_string());
            }
        } else if let Some(repo) = lookup(sel) {
            group(&mut groups, &repo, &legacy.saved_at).selected_id = Some(sel.to_string());
        }
    }
    groups
}

/// `migrateLegacyRoster`: writes each planned repo roster (never over an existing one),
/// then the `.migrated` marker. A failed write leaves no marker (retried next launch).
pub async fn migrate_legacy_roster<F, Fut>(
    home: &str,
    resolve_repo: F,
    fallback: MigrationFallbackOpts,
) -> MigrationOutcome
where
    F: Fn(AgentLocation) -> Fut,
    Fut: Future<Output = Option<String>>,
{
    let marker = join(&[home, "rosters", ".migrated"]);
    let legacy_file = roster_path(home);
    if !Path::new(&legacy_file).exists() || Path::new(&marker).exists() {
        return MigrationOutcome::default();
    }
    let Some(parsed) = std::fs::read_to_string(&legacy_file)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
    else {
        return MigrationOutcome::default();
    };
    let legacy: RosterSnapshot = match parsed {
        Value::Object(_) => match serde_json::from_value(parsed) {
            Ok(s) => s,
            Err(_) => return MigrationOutcome::default(),
        },
        // An array is an object in JS: it migrates as an empty roster.
        Value::Array(_) => RosterSnapshot::empty(""),
        _ => return MigrationOutcome::default(),
    };

    let fb = MigrationFallback {
        home: fallback.home.unwrap_or_else(|| home.to_string()),
        registered_repos: fallback.registered_repos.unwrap_or_default(),
        exists: fallback.exists,
    };
    let plan = plan_legacy_migration(&legacy, resolve_repo, Some(&fb)).await;
    let mut repos = vec![];
    for (repo_root, snap) in plan {
        if Path::new(&repo_roster_path(home, &repo_root)).exists() {
            continue;
        }
        let h = home.to_string();
        let mut store = RosterStore::new(move || Some(h.clone()), Some(repo_root.clone()));
        let body = serde_json::to_value(&snap).unwrap_or(Value::Null);
        if !store.write(&body).ok {
            return MigrationOutcome {
                migrated: false,
                repos,
            };
        }
        repos.push(repo_root);
    }
    let _ = std::fs::create_dir_all(join(&[home, "rosters"]))
        .and_then(|_| std::fs::write(&marker, crate::roster::iso_now()));
    MigrationOutcome {
        migrated: true,
        repos,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    struct Repos {
        _root: tempfile::TempDir,
        root: String,
        r: HashMap<&'static str, String>,
    }

    fn repos() -> Repos {
        let d = tempfile::tempdir().expect("tempdir");
        let root = d.path().to_string_lossy().into_owned();
        let mut r = HashMap::new();
        for n in ["r1", "r2", "web", "api", "home", "other/web"] {
            let p = join(&[root.as_str(), n]);
            std::fs::create_dir_all(&p).expect("mkdir");
            r.insert(n, p);
        }
        Repos { _root: d, root, r }
    }

    fn snap(over: Value) -> RosterSnapshot {
        let mut base = json!({
            "version": 1, "savedAt": "1970-01-01T00:00:00.000Z", "agents": [], "archived": [],
            "restorable": [], "queues": {}, "selectedId": null
        });
        for (k, v) in over.as_object().expect("obj") {
            base[k] = v.clone();
        }
        serde_json::from_value(base).expect("snap")
    }

    /// `table(m)`: worktreePath first, then cwd.
    fn table(
        m: HashMap<String, String>,
    ) -> impl Fn(AgentLocation) -> std::future::Ready<Option<String>> {
        move |a: AgentLocation| {
            let hit = a
                .worktree_path
                .as_ref()
                .and_then(|w| m.get(w))
                .or_else(|| a.cwd.as_ref().and_then(|c| m.get(c)))
                .cloned();
            std::future::ready(hit)
        }
    }

    fn t(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn get<'a>(plan: &'a [(String, RosterSnapshot)], k: &str) -> &'a RosterSnapshot {
        &plan.iter().find(|(r, _)| r == k).expect("group").1
    }

    fn ids(s: &RosterSnapshot) -> Vec<String> {
        s.agents
            .iter()
            .map(|a| a["id"].as_str().unwrap_or("").to_string())
            .collect()
    }

    fn keys(plan: &[(String, RosterSnapshot)]) -> Vec<String> {
        plan.iter().map(|(k, _)| k.clone()).collect()
    }

    fn fb(r: &Repos, registered: Vec<String>) -> MigrationFallback {
        MigrationFallback {
            home: r.r["home"].clone(),
            registered_repos: registered,
            exists: None,
        }
    }

    #[tokio::test]
    async fn grouped_by_resolved_repo_with_god_queues_and_selection() {
        let r = repos();
        let legacy = snap(json!({ "agents": [
            { "id": "a", "cwd": "/r1" }, { "id": "b", "cwd": "/r1/sub" },
            { "id": "c", "cwd": "/r2", "worktreePath": "/wt/c" }
        ]}));
        let m = t(&[
            ("/r1", &r.r["r1"]),
            ("/r1/sub", &r.r["r1"]),
            ("/wt/c", &r.r["r2"]),
        ]);
        let plan = plan_legacy_migration(&legacy, table(m), None).await;
        let mut k = keys(&plan);
        k.sort();
        let mut want = vec![r.r["r1"].clone(), r.r["r2"].clone()];
        want.sort();
        assert_eq!(k, want);
        assert_eq!(ids(get(&plan, &r.r["r1"])), vec!["a", "b"]);
        assert_eq!(ids(get(&plan, &r.r["r2"])), vec!["c"]);

        let legacy = snap(json!({
            "agents": [{ "id": "g", "cwd": "/r1", "isGod": true }, { "id": "a", "cwd": "/r1" }, { "id": "c", "cwd": "/r2" }],
            "queues": { "g": [9] }, "selectedId": "g"
        }));
        let m = t(&[("/r1", &r.r["r1"]), ("/r2", &r.r["r2"])]);
        let plan = plan_legacy_migration(&legacy, table(m), None).await;
        assert_eq!(ids(get(&plan, &r.r["r1"])), vec!["g", "a"]);
        assert_eq!(ids(get(&plan, &r.r["r2"])), vec!["g", "c"]);
        for k in [&r.r["r1"], &r.r["r2"]] {
            assert_eq!(get(&plan, k).queues["g"], json!([9]));
            assert_eq!(get(&plan, k).selected_id.as_deref(), Some("g"));
        }

        let god_only = snap(json!({ "agents": [{ "id": "g", "cwd": "/r1", "isGod": true }] }));
        assert!(
            plan_legacy_migration(&god_only, table(t(&[])), None)
                .await
                .is_empty()
        );
    }

    #[tokio::test]
    async fn queues_follow_their_agent() {
        let r = repos();
        let legacy = snap(json!({
            "agents": [{ "id": "a", "cwd": "/r1" }, { "id": "c", "cwd": "/r2" }],
            "archived": [{ "id": "z", "cwd": "/r2" }],
            "queues": { "a": [1], "c": [2, 3] }, "selectedId": "c"
        }));
        let plan = plan_legacy_migration(
            &legacy,
            table(t(&[("/r1", &r.r["r1"]), ("/r2", &r.r["r2"])])),
            None,
        )
        .await;
        let r1 = get(&plan, &r.r["r1"]);
        assert_eq!(Value::Object(r1.queues.clone()), json!({ "a": [1] }));
        assert_eq!(r1.selected_id, None);
        let r2 = get(&plan, &r.r["r2"]);
        assert_eq!(Value::Object(r2.queues.clone()), json!({ "c": [2, 3] }));
        assert_eq!(r2.selected_id.as_deref(), Some("c"));
        assert_eq!(r2.archived[0]["id"], "z");
    }

    #[tokio::test]
    async fn fallbacks_never_produce_a_missing_key() {
        let r = repos();
        let plain = snap(json!({ "agents": [{ "id": "a", "cwd": "/plain" }, { "id": "n" }] }));
        assert!(
            plan_legacy_migration(&plain, table(t(&[])), None)
                .await
                .is_empty()
        );

        let missing = join(&[r.root.as_str(), "missing"]);
        let gone = snap(json!({ "agents": [{ "id": "a", "cwd": "/gone" }] }));
        let plan = plan_legacy_migration(
            &gone,
            table(t(&[("/gone", &missing)])),
            Some(&fb(&r, vec![])),
        )
        .await;
        assert_eq!(keys(&plan), vec![r.r["home"].clone()]);

        let wt = join(&[r.root.as_str(), "worktrees", "agent-1"]);
        let l = snap(
            json!({ "agents": [{ "id": "a", "cwd": wt, "worktreePath": wt, "project": "web" }] }),
        );
        let plan = plan_legacy_migration(
            &l,
            table(t(&[])),
            Some(&fb(&r, vec![r.r["web"].clone(), r.r["api"].clone()])),
        )
        .await;
        assert_eq!(keys(&plan), vec![r.r["web"].clone()]);

        let l = snap(json!({ "agents": [
            { "id": "amb", "cwd": wt, "worktreePath": wt, "project": "web" },
            { "id": "unk", "cwd": wt, "worktreePath": wt, "project": "nope" },
            { "id": "nocwd", "project": "nope" }, { "id": "bare" }
        ]}));
        let reg = vec![
            r.r["web"].clone(),
            r.r["other/web"].clone(),
            join(&[missing.as_str(), "nope"]),
        ];
        let plan = plan_legacy_migration(&l, table(t(&[])), Some(&fb(&r, reg))).await;
        assert_eq!(keys(&plan), vec![r.r["home"].clone()]);
        assert_eq!(
            ids(get(&plan, &r.r["home"])),
            vec!["amb", "unk", "nocwd", "bare"]
        );

        let l = snap(json!({ "agents": [
            { "id": "ok", "cwd": "/r1" }, { "id": "wt", "cwd": wt, "worktreePath": wt, "project": "api" },
            { "id": "raw", "cwd": "/definitely/not/here" }, { "id": "n" }
        ]}));
        let plan = plan_legacy_migration(
            &l,
            table(t(&[("/r1", &r.r["r1"])])),
            Some(&fb(&r, vec![r.r["api"].clone()])),
        )
        .await;
        for k in keys(&plan) {
            assert!(Path::new(&k).exists(), "{k}");
        }
        assert_eq!(ids(get(&plan, &r.r["api"])), vec!["wt"]);
        assert_eq!(ids(get(&plan, &r.r["home"])), vec!["raw", "n"]);
    }

    fn write_legacy(home: &str, s: Value) {
        std::fs::write(roster_path(home), s.to_string()).expect("write");
    }

    fn legacy_json(agents: Value) -> Value {
        json!({ "version": 1, "savedAt": "1970-01-01T00:00:00.000Z", "agents": agents, "archived": [], "restorable": [], "queues": {}, "selectedId": null })
    }

    #[tokio::test]
    async fn migrate_writes_once_and_keeps_legacy_byte_identical() {
        let r = repos();
        let d = tempfile::tempdir().expect("tempdir");
        let home = d.path().to_string_lossy().into_owned();
        write_legacy(
            &home,
            legacy_json(json!([{ "id": "a", "cwd": r.r["r1"] }, { "id": "c", "cwd": r.r["r2"] }])),
        );
        let before = std::fs::read(roster_path(&home)).expect("read");
        let m = t(&[(&r.r["r1"], &r.r["r1"]), (&r.r["r2"], &r.r["r2"])]);
        let res =
            migrate_legacy_roster(&home, table(m.clone()), MigrationFallbackOpts::default()).await;
        assert!(res.migrated);
        let mut got = res.repos.clone();
        got.sort();
        let mut want = vec![r.r["r1"].clone(), r.r["r2"].clone()];
        want.sort();
        assert_eq!(got, want);
        let p1 = repo_roster_path(&home, &r.r["r1"]);
        let r1: Value =
            serde_json::from_str(&std::fs::read_to_string(&p1).expect("r")).expect("json");
        assert_eq!(r1["agents"][0]["id"], "a");
        assert_eq!(r1["repoRoot"], json!(r.r["r1"]));
        assert!(Path::new(&join(&[home.as_str(), "rosters", ".migrated"])).exists());
        assert_eq!(std::fs::read(roster_path(&home)).expect("read"), before);
        let r1_bytes = std::fs::read(&p1).expect("read");
        let again = migrate_legacy_roster(&home, table(m), MigrationFallbackOpts::default()).await;
        assert!(!again.migrated);
        assert_eq!(std::fs::read(&p1).expect("read"), r1_bytes);
    }

    #[tokio::test]
    async fn migrate_fallback_noop_and_no_overwrite() {
        let r = repos();
        let d = tempfile::tempdir().expect("tempdir");
        let home = d.path().to_string_lossy().into_owned();
        write_legacy(&home, legacy_json(json!([{ "id": "x", "cwd": "/gone" }])));
        let res = migrate_legacy_roster(
            &home,
            |_| std::future::ready(None),
            MigrationFallbackOpts::default(),
        )
        .await;
        assert_eq!(res.repos, vec![home.clone()]);

        let d2 = tempfile::tempdir().expect("tempdir");
        let empty = d2.path().to_string_lossy().into_owned();
        assert_eq!(
            migrate_legacy_roster(
                &empty,
                |_| std::future::ready(None),
                MigrationFallbackOpts::default()
            )
            .await,
            MigrationOutcome {
                migrated: false,
                repos: vec![]
            }
        );

        let d3 = tempfile::tempdir().expect("tempdir");
        let h3 = d3.path().to_string_lossy().into_owned();
        write_legacy(
            &h3,
            legacy_json(json!([{ "id": "a", "cwd": r.r["r1"] }, { "id": "c", "cwd": r.r["r2"] }])),
        );
        std::fs::create_dir_all(join(&[h3.as_str(), "rosters"])).expect("mkdir");
        let existing = repo_roster_path(&h3, &r.r["r1"]);
        std::fs::write(
            &existing,
            json!({ "agents": [{ "id": "user-edit" }], "archived": [], "restorable": [] })
                .to_string(),
        )
        .expect("w");
        let before = std::fs::read(&existing).expect("read");
        let m = t(&[(&r.r["r1"], &r.r["r1"]), (&r.r["r2"], &r.r["r2"])]);
        let res = migrate_legacy_roster(&h3, table(m), MigrationFallbackOpts::default()).await;
        assert!(res.migrated);
        assert_eq!(std::fs::read(&existing).expect("read"), before);
        assert!(Path::new(&repo_roster_path(&h3, &r.r["r2"])).exists());
    }
}
