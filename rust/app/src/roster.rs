//! Port of `src/main/roster.ts`: the roster on disk (`<home>/roster.json`, or one file
//! per repo under `<home>/rosters/<slug>.json`), with append-only backups.
//!
//! API publique :
//! - [`RosterSnapshot`], [`RosterWriteResult`], [`RosterSkip`], [`RepoRosterInfo`] ;
//! - [`RosterStore`] — `new(get_home, repo_root)`, `read()`, `write(&snap)`, `archive()` ;
//! - [`roster_path`], [`roster_backup_dir`], [`repo_slug`], [`repo_roster_path`],
//!   [`repo_roster_backup_dir`], [`list_repo_rosters`], [`read_all_roster_agents`].
//!
//! Utilitaires partagés avec teamStore/teamComposer : [`slug40`], [`iso_now`].
//!
//! Durability rules (unchanged): every write first copies the previous file into the
//! backup folder (never pruned); writes go to a temp file renamed into place; an empty
//! snapshot cannot overwrite a non-empty roster before this run wrote a non-empty one.

use crate::path_util::{basename, join};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use sha1::{Digest, Sha1};
use std::path::Path;

fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let v = Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}

fn version_one() -> Value {
    Value::from(1)
}

/// What the renderer mirrors to disk. The agent shape is opaque here (`Value`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RosterSnapshot {
    /// Toujours 1 à l'écriture ; conservé tel quel à la lecture.
    #[serde(default = "version_one")]
    pub version: Value,
    #[serde(default, deserialize_with = "lenient")]
    pub saved_at: String,
    #[serde(default)]
    pub agents: Vec<Value>,
    #[serde(default)]
    pub archived: Vec<Value>,
    #[serde(default)]
    pub restorable: Vec<Value>,
    #[serde(default, deserialize_with = "lenient")]
    pub queues: Map<String, Value>,
    #[serde(default, deserialize_with = "lenient")]
    pub selected_id: Option<String>,
    /// Set by a repo-bound store: the repo this roster belongs to.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub repo_root: Option<String>,
}

impl RosterSnapshot {
    /// An empty snapshot (`version: 1`, no entries).
    pub fn empty(saved_at: &str) -> Self {
        Self {
            version: version_one(),
            saved_at: saved_at.to_string(),
            agents: vec![],
            archived: vec![],
            restorable: vec![],
            queues: Map::new(),
            selected_id: None,
            repo_root: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RosterSkip {
    #[serde(rename = "empty-first-write")]
    EmptyFirstWrite,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RosterWriteResult {
    pub ok: bool,
    /// Set when the write was deliberately declined; the file is unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<RosterSkip>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl RosterWriteResult {
    fn err(e: impl Into<String>) -> Self {
        Self {
            ok: false,
            skipped: None,
            error: Some(e.into()),
        }
    }
}

/// `new Date().toISOString()`.
pub fn iso_now() -> String {
    chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// `s.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40)
/// .replace(/-+$/g, '')` — `""` when nothing is left (the caller picks the fallback).
pub fn slug40(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut out = String::new();
    let mut dash = false;
    for c in lower.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    let cut: String = trimmed.chars().take(40).collect();
    cut.trim_end_matches('-').to_string()
}

pub(crate) fn sha1_hex8(s: &str) -> String {
    let mut h = Sha1::new();
    h.update(s.as_bytes());
    hex::encode(h.finalize())[..8].to_string()
}

pub fn roster_path(home: &str) -> String {
    join(&[home, "roster.json"])
}

pub fn roster_backup_dir(home: &str) -> String {
    join(&[home, "roster-backups"])
}

/// `<basename slugified, max 40>-<first 8 hex of sha1(repoRoot)>`.
pub fn repo_slug(repo_root: &str) -> String {
    let mut base = slug40(&basename(repo_root));
    if base.is_empty() {
        base = "repo".into();
    }
    format!("{base}-{}", sha1_hex8(repo_root))
}

pub fn repo_roster_path(home: &str, repo_root: &str) -> String {
    join(&[home, "rosters", &format!("{}.json", repo_slug(repo_root))])
}

pub fn repo_roster_backup_dir(home: &str, repo_root: &str) -> String {
    join(&[home, "rosters", "backups", &repo_slug(repo_root)])
}

/// `isSnapshot`: an object whose `agents`, `archived` and `restorable` are arrays.
fn is_snapshot(v: &Value) -> bool {
    v.is_object()
        && v.get("agents").is_some_and(Value::is_array)
        && v.get("archived").is_some_and(Value::is_array)
        && v.get("restorable").is_some_and(Value::is_array)
}

fn as_snapshot(v: Value) -> Option<RosterSnapshot> {
    if !is_snapshot(&v) {
        return None;
    }
    serde_json::from_value(v).ok()
}

fn entry_count(s: &RosterSnapshot) -> usize {
    s.agents.len() + s.archived.len() + s.restorable.len()
}

type HomeFn = Box<dyn Fn() -> Option<String> + Send + Sync>;

/// Reads and writes one home folder's roster. One instance per process (the
/// empty-guard's state survives renderer reloads); tests make their own.
pub struct RosterStore {
    get_home: HomeFn,
    repo_root: Option<String>,
    /// Set once this store has written successfully.
    wrote: bool,
    /// Disambiguates backups made inside the same millisecond.
    backup_seq: u64,
}

impl RosterStore {
    pub fn new(
        get_home: impl Fn() -> Option<String> + Send + Sync + 'static,
        repo_root: Option<String>,
    ) -> Self {
        Self {
            get_home: Box::new(get_home),
            repo_root,
            wrote: false,
            backup_seq: 0,
        }
    }

    fn file_path(&self, home: &str) -> String {
        match &self.repo_root {
            Some(r) => repo_roster_path(home, r),
            None => roster_path(home),
        }
    }

    fn backup_dir(&self, home: &str) -> String {
        match &self.repo_root {
            Some(r) => repo_roster_backup_dir(home, r),
            None => roster_backup_dir(home),
        }
    }

    fn home(&self) -> Option<String> {
        (self.get_home)()
    }

    /// The stored roster, or `None` when there isn't one (or it can't be parsed).
    pub fn read(&self) -> Option<RosterSnapshot> {
        let home = self.home()?;
        let p = self.file_path(&home);
        let raw = std::fs::read_to_string(&p).ok()?;
        as_snapshot(serde_json::from_str(&raw).ok()?)
    }

    /// Write the roster, keeping the previous contents as a backup (see the empty-guard
    /// in the TS doc). `snap` is untrusted renderer JSON.
    pub fn write(&mut self, snap: &Value) -> RosterWriteResult {
        let Some(home) = self.home() else {
            return RosterWriteResult::err("no harnessHome");
        };
        let Some(input) = as_snapshot(snap.clone()) else {
            return RosterWriteResult::err("invalid snapshot");
        };
        let p = self.file_path(&home);
        let tmp = format!("{p}.tmp");
        let run = |this: &mut Self| -> Result<RosterWriteResult, String> {
            let parent = if this.repo_root.is_some() {
                join(&[home.as_str(), "rosters"])
            } else {
                home.clone()
            };
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            let existing = this.read();
            if !this.wrote
                && existing.as_ref().is_some_and(|e| entry_count(e) > 0)
                && entry_count(&input) == 0
            {
                this.backup(&home, &p, "declined");
                log::warn!("[roster] refused to overwrite a non-empty roster with an empty one");
                return Ok(RosterWriteResult {
                    ok: false,
                    skipped: Some(RosterSkip::EmptyFirstWrite),
                    error: None,
                });
            }
            let reason = if this.wrote { "write" } else { "run-start" };
            this.backup(&home, &p, reason);
            let body = RosterSnapshot {
                version: version_one(),
                saved_at: iso_now(),
                agents: input.agents.clone(),
                archived: input.archived.clone(),
                restorable: input.restorable.clone(),
                queues: input.queues.clone(),
                selected_id: input.selected_id.clone(),
                repo_root: this.repo_root.clone(),
            };
            let text = serde_json::to_string_pretty(&body).map_err(|e| e.to_string())?;
            std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
            this.wrote = true;
            Ok(RosterWriteResult {
                ok: true,
                skipped: None,
                error: None,
            })
        };
        match run(self) {
            Ok(r) => r,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                RosterWriteResult::err(e)
            }
        }
    }

    /// Retire the active roster during a full reset: backed up, then removed.
    pub fn archive(&mut self) {
        let Some(home) = self.home() else {
            return;
        };
        let p = self.file_path(&home);
        if !Path::new(&p).exists() {
            return;
        }
        self.backup(&home, &p, "reset");
        let _ = std::fs::remove_file(&p);
    }

    /// Copy the current roster into the append-only backup folder. Never prunes.
    fn backup(&mut self, home: &str, p: &str, reason: &str) {
        if !Path::new(p).exists() {
            return;
        }
        let dir = self.backup_dir(home);
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let stamp = iso_now().replace([':', '.'], "-");
        self.backup_seq += 1;
        let name = format!("roster-{stamp}-{}-{reason}.json", self.backup_seq);
        let _ = std::fs::copy(p, join(&[dir.as_str(), name.as_str()]));
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoRosterInfo {
    pub repo_root: String,
    pub slug: String,
    pub agent_count: usize,
    pub saved_at: String,
}

fn read_repo_snapshots(home: &str) -> Vec<(String, RosterSnapshot)> {
    let dir = join(&[home, "rosters"]);
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return vec![];
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut out = vec![];
    for name in names {
        if !name.ends_with(".json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(join(&[dir.as_str(), name.as_str()])) else {
            continue;
        };
        if let Some(snap) = serde_json::from_str(&raw).ok().and_then(as_snapshot) {
            out.push((name, snap));
        }
    }
    out
}

/// Every per-repo roster under `<home>/rosters/`, newest first.
pub fn list_repo_rosters(home: &str) -> Vec<RepoRosterInfo> {
    let mut list: Vec<RepoRosterInfo> = read_repo_snapshots(home)
        .into_iter()
        .filter_map(|(file, snap)| {
            Some(RepoRosterInfo {
                repo_root: snap.repo_root.clone()?,
                slug: file.strip_suffix(".json").unwrap_or(&file).to_string(),
                agent_count: snap.agents.len(),
                saved_at: snap.saved_at.clone(),
            })
        })
        .collect();
    list.sort_by(|a, b| b.saved_at.cmp(&a.saved_at));
    list
}

/// Agents of the legacy `roster.json` plus every per-repo roster.
pub fn read_all_roster_agents(home: &str) -> Vec<Value> {
    let mut agents = vec![];
    if let Some(snap) = std::fs::read_to_string(roster_path(home))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .and_then(as_snapshot)
    {
        agents.extend(snap.agents);
    }
    for (_, snap) in read_repo_snapshots(home) {
        agents.extend(snap.agents);
    }
    agents
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp_home() -> (tempfile::TempDir, String) {
        let d = tempfile::tempdir().expect("tempdir");
        let h = d.path().to_string_lossy().into_owned();
        (d, h)
    }

    fn store_at(home: &str) -> RosterStore {
        let h = home.to_string();
        RosterStore::new(move || Some(h.clone()), None)
    }

    fn repo_store(home: &str, repo: &str) -> RosterStore {
        let h = home.to_string();
        RosterStore::new(move || Some(h.clone()), Some(repo.into()))
    }

    fn backups_in(home: &str) -> Vec<String> {
        std::fs::read_dir(roster_backup_dir(home))
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn snapshot(agents: Value) -> Value {
        json!({
            "version": 1, "savedAt": "1970-01-01T00:00:00.000Z", "agents": agents,
            "archived": [], "restorable": [], "queues": {}, "selectedId": null
        })
    }

    #[test]
    fn round_trip() {
        let (_d, home) = tmp_home();
        let mut store = store_at(&home);
        assert_eq!(store.read(), None);
        assert!(
            store
                .write(&snapshot(
                    json!([{ "id": "a", "name": "Fili", "note": "beets" }])
                ))
                .ok
        );
        let back = store.read().expect("read");
        assert_eq!(back.agents.len(), 1);
        assert_eq!(back.agents[0]["note"], "beets");
        assert_eq!(back.version, json!(1));
    }

    #[test]
    fn empty_first_write_is_refused_until_a_non_empty_write() {
        let (_d, home) = tmp_home();
        store_at(&home).write(&snapshot(json!([{ "id": "a" }])));
        let mut next = store_at(&home);
        let r = next.write(&snapshot(json!([])));
        assert!(!r.ok);
        assert_eq!(r.skipped, Some(RosterSkip::EmptyFirstWrite));
        assert_eq!(
            next.write(&snapshot(json!([]))).skipped,
            Some(RosterSkip::EmptyFirstWrite)
        );
        assert_eq!(next.read().expect("read").agents.len(), 1);
        assert!(backups_in(&home).iter().any(|f| f.contains("declined")));
        assert!(next.write(&snapshot(json!([{ "id": "a" }]))).ok);
        assert!(next.write(&snapshot(json!([]))).ok);
        assert_eq!(next.read().expect("read").agents.len(), 0);
        let ser = serde_json::to_value(r).expect("ser");
        assert_eq!(ser, json!({ "ok": false, "skipped": "empty-first-write" }));
    }

    #[test]
    fn every_previous_version_is_kept_within_one_millisecond() {
        let (_d, home) = tmp_home();
        let mut store = store_at(&home);
        store.write(&snapshot(json!([{ "id": "a" }])));
        store.write(&snapshot(json!([{ "id": "a" }, { "id": "b" }])));
        store.write(&snapshot(
            json!([{ "id": "a" }, { "id": "b" }, { "id": "c" }]),
        ));
        let b = backups_in(&home);
        assert_eq!(b.len(), 2);
        let mut sizes: Vec<usize> = b
            .iter()
            .map(|f| {
                let raw = std::fs::read_to_string(join(&[roster_backup_dir(&home).as_str(), f]))
                    .expect("read");
                serde_json::from_str::<Value>(&raw).expect("json")["agents"]
                    .as_array()
                    .expect("arr")
                    .len()
            })
            .collect();
        sizes.sort();
        assert_eq!(sizes, vec![1, 2]);
    }

    #[test]
    fn corrupt_or_invalid_and_no_home() {
        let (_d, home) = tmp_home();
        std::fs::write(roster_path(&home), "{ this is not json").expect("write");
        assert_eq!(store_at(&home).read(), None);
        std::fs::remove_file(roster_path(&home)).expect("rm");

        let mut store = store_at(&home);
        store.write(&snapshot(json!([{ "id": "a" }])));
        assert!(!store.write(&json!({ "version": 1, "agents": "nope" })).ok);
        assert_eq!(store.read().expect("read").agents.len(), 1);
        assert!(!Path::new(&format!("{}.tmp", roster_path(&home))).exists());

        let mut none = RosterStore::new(|| None, None);
        assert_eq!(none.read(), None);
        assert_eq!(
            none.write(&snapshot(json!([{ "id": "a" }])))
                .error
                .as_deref(),
            Some("no harnessHome")
        );
        none.archive();
    }

    #[test]
    fn reset_archives_instead_of_destroying() {
        let (_d, home) = tmp_home();
        let mut store = store_at(&home);
        store.write(&snapshot(json!([{ "id": "a", "note": "do not lose me" }])));
        store.archive();
        assert!(!Path::new(&roster_path(&home)).exists());
        assert_eq!(store.read(), None);
        let saved: Vec<String> = backups_in(&home)
            .into_iter()
            .filter(|f| f.contains("reset"))
            .collect();
        assert_eq!(saved.len(), 1);
        let raw = std::fs::read_to_string(join(&[
            roster_backup_dir(&home).as_str(),
            saved[0].as_str(),
        ]))
        .expect("read");
        assert_eq!(
            serde_json::from_str::<Value>(&raw).expect("json")["agents"][0]["note"],
            "do not lose me"
        );
    }

    #[test]
    fn agents_queues_and_selection_round_trip() {
        let (_d, home) = tmp_home();
        let mut store = store_at(&home);
        let agent = json!({
            "id": "w1", "name": "Balin", "cwd": "/x/worktrees/w1", "worktreePath": "/x/worktrees/w1",
            "note": "- shipping the queue fix\n- then the roster"
        });
        let mut s = snapshot(json!([agent]));
        s["queues"] = json!({ "a": [{ "id": "q1", "text": "ship it" }] });
        s["selectedId"] = json!("a");
        store.write(&s);
        let back = store.read().expect("read");
        assert_eq!(back.agents[0], agent);
        assert_eq!(back.queues["a"][0]["text"], "ship it");
        assert_eq!(back.selected_id.as_deref(), Some("a"));
        s["queues"] = Value::Null;
        s["selectedId"] = json!(42);
        store.write(&s);
        let back = store.read().expect("read");
        assert!(back.queues.is_empty());
        assert_eq!(back.selected_id, None);
    }

    #[test]
    fn repo_slug_is_stable_and_distinct() {
        assert_eq!(repo_slug("/a/app"), repo_slug("/a/app"));
        assert_ne!(repo_slug("/a/app"), repo_slug("/b/app"));
        let re = regex::Regex::new("^app-[0-9a-f]{8}$").expect("re");
        assert!(re.is_match(&repo_slug("/a/app")));
        // sha1('/a/app') computed by Node: same 8 hex chars.
        assert_eq!(sha1_hex8("abc"), "a9993e36");
        assert_eq!(repo_slug("/"), format!("repo-{}", sha1_hex8("/")));
        assert_eq!(slug40("  Hello, World!! "), "hello-world");
    }

    #[test]
    fn repo_store_is_separate_from_roster_json() {
        let (_d, home) = tmp_home();
        std::fs::write(
            roster_path(&home),
            snapshot(json!([{ "id": "legacy" }])).to_string(),
        )
        .expect("w");
        let before = std::fs::read(roster_path(&home)).expect("read");
        let mut store = repo_store(&home, "/r/one");
        assert!(
            store
                .write(&snapshot(json!([{ "id": "a" }, { "id": "b" }])))
                .ok
        );
        let p = repo_roster_path(&home, "/r/one");
        assert_eq!(
            p,
            join(&[
                home.as_str(),
                "rosters",
                &format!("{}.json", repo_slug("/r/one"))
            ])
        );
        let saved: Value =
            serde_json::from_str(&std::fs::read_to_string(&p).expect("r")).expect("json");
        assert_eq!(saved["agents"].as_array().expect("arr").len(), 2);
        assert_eq!(saved["repoRoot"], "/r/one");
        assert_eq!(std::fs::read(roster_path(&home)).expect("read"), before);
        assert!(repo_roster_backup_dir(&home, "/r/one").starts_with(&join(&[
            home.as_str(),
            "rosters",
            "backups"
        ])));

        let mut a = repo_store(&home, "/r/a");
        let mut b = repo_store(&home, "/r/b");
        a.write(&snapshot(json!([{ "id": "a1" }])));
        b.write(&snapshot(json!([{ "id": "b1" }, { "id": "b2" }])));
        assert_eq!(a.read().expect("a").agents.len(), 1);
        assert_eq!(b.read().expect("b").agents.len(), 2);

        let mut fresh = repo_store(&home, "/r/one");
        let r = fresh.write(&snapshot(json!([])));
        assert_eq!(
            r,
            RosterWriteResult {
                ok: false,
                skipped: Some(RosterSkip::EmptyFirstWrite),
                error: None
            }
        );
    }

    #[test]
    fn list_and_read_all() {
        let (_d, home) = tmp_home();
        std::fs::write(
            roster_path(&home),
            snapshot(json!([{ "id": "legacy" }])).to_string(),
        )
        .expect("w");
        repo_store(&home, "/r/a").write(&snapshot(json!([{ "id": "a" }])));
        repo_store(&home, "/r/b").write(&snapshot(json!([{ "id": "b" }, { "id": "b2" }])));
        std::fs::write(join(&[home.as_str(), "rosters", "junk.json"]), "{").expect("w");
        let list = list_repo_rosters(&home);
        assert_eq!(list.len(), 2);
        let a = list.iter().find(|r| r.repo_root == "/r/a").expect("a");
        assert_eq!(a.agent_count, 1);
        assert_eq!(a.slug, repo_slug("/r/a"));
        assert_eq!(
            list.iter()
                .find(|r| r.repo_root == "/r/b")
                .expect("b")
                .agent_count,
            2
        );
        let mut ids: Vec<String> = read_all_roster_agents(&home)
            .iter()
            .map(|a| a["id"].as_str().unwrap_or("").to_string())
            .collect();
        ids.sort();
        assert_eq!(ids, vec!["a", "b", "b2", "legacy"]);
    }
}
