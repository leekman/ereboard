//! "Floors: window ↔ repo" of `src/main/index.ts`: the per-repo roster mirror, the
//! persisted open floors and tab layout, which hive a repo opens in, and the floor
//! channels (`floor:chooseRepo`, `harnessInfo`, `listRepos`, `hiveError`, `release`,
//! the sync reads).
//!
//! API (crate): [`floor_title`], [`persist_open_floors`], [`persist_layout`],
//! [`repo_hive`], [`linked_home`], [`harness_for_repo`], [`looks_like_harness`],
//! [`set_repo_harness`], [`floor_repo_from_input`], [`migrate_legacy_roster_of_home`],
//! [`reload_floor`], [`handle`], [`handle_sync`].

use super::state::{
    FLOOR_LAYOUT_KEY, HARNESSES, PERSIST, STATE, active_homes, app, attach_floor, attach_result,
    floor_alive, floor_label, harness_parent, runtime_for_sender_ready, sender_home_sync,
};
use super::windows::{focus_floor, refresh_host};
use super::{blocking, to_ipc, write_patch};
use crate::config::{ensure_harness_home, read_config};
use crate::floor_layout::{HostSnapshot, serialize_layout};
use crate::floor_open::{FloorOpenChoice, FloorOpenDecision, decide_floor_open};
use crate::floors::normalize_floor_repo;
use crate::fs::expand_tilde;
use crate::git::main_repo_root;
use crate::harness_key::{harness_key, normalize_home};
use crate::ipc::{Ctx, IpcResult, arg};
use crate::path_util::{basename, join, resolve};
use crate::repo_harness::{HarnessLookup, resolve_repo_harness};
use crate::roster::{RosterStore, list_repo_rosters};
use crate::roster_migration::{AgentLocation, MigrationFallbackOpts, migrate_legacy_roster};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use tauri::Manager;

pub fn floor_title(repo_root: &str) -> String {
    format!("{} — Ereboard", basename(repo_root))
}

fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

// ─── Roster mirror ───────────────────────────────────────────────────────────

/// One RosterStore per (hive home, repo) for the whole run: the empty-guard's state
/// must survive renderer reloads.
static REPO_ROSTERS: Lazy<Mutex<HashMap<String, Arc<Mutex<RosterStore>>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

pub(crate) fn roster_for_repo(home: &str, repo_root: &str) -> Arc<Mutex<RosterStore>> {
    let k = format!("{home}\0{repo_root}");
    REPO_ROSTERS
        .lock()
        .entry(k)
        .or_insert_with(|| {
            let h = home.to_string();
            Arc::new(Mutex::new(RosterStore::new(
                move || Some(h.clone()),
                Some(repo_root.to_string()),
            )))
        })
        .clone()
}

/// The roster of the sender's floor, in the sender's hive; `None` without repo or hive.
fn sender_roster(floor_id: u32) -> Option<Arc<Mutex<RosterStore>>> {
    let repo = STATE.lock().floors.repo_of(floor_id)?;
    let home = sender_home_sync(floor_id)?;
    Some(roster_for_repo(&home, &repo))
}

// ─── Persisted floors and layout ─────────────────────────────────────────────

/// Persist the open floors: the flat `openFloors` list (only when the set of repos
/// changed) and the tab layout.
pub fn persist_open_floors() {
    let next = STATE.lock().floors.open_repos();
    let cur = read_config().open_floors.unwrap_or_default();
    if cur != next
        && let Err(e) = write_patch(json!({ "openFloors": next }))
    {
        log::error!("[floors] persist openFloors: {e}");
    }
    persist_layout();
}

/// The tab layout (which repos in which host, their order, the active tab, the
/// primary) to the kv store. No write when unchanged, never while the app quits.
pub fn persist_layout() {
    let snapshots = {
        let s = STATE.lock();
        if s.app_quitting || s.allow_quit {
            return;
        }
        let primary = s.primary_floor.filter(|p| s.floor_views.contains(p));
        s.tabs
            .hosts()
            .into_iter()
            .filter(|h| !s.closing_hosts.contains(h))
            .map(|h| {
                let ids: Vec<u32> = s
                    .tabs
                    .tabs_of(h)
                    .into_iter()
                    .filter(|id| !s.unloading_floors.contains(id))
                    .collect();
                let index_of = |x: u32| ids.iter().position(|i| *i == x).map_or(-1, |i| i as i64);
                let primary_index = primary.map_or(-1, index_of);
                let active = s.tabs.active_of(h);
                let snap = HostSnapshot {
                    repos: ids.iter().map(|id| s.floors.repo_of(*id)).collect(),
                    active_index: active.map_or(0, |a| index_of(a).max(0)),
                    has_primary: primary_index >= 0,
                    primary_index,
                    bounds: None,
                };
                (h, snap)
            })
            .collect::<Vec<_>>()
    };
    // Each window's place, read outside the state lock (the window calls hop to the
    // main thread): restored windows come back where they were, not stacked.
    let snapshots: Vec<HostSnapshot> = snapshots
        .into_iter()
        .map(|(h, mut snap)| {
            snap.bounds = super::windows::layout_bounds(h);
            snap
        })
        .collect();
    let layout = serialize_layout(&snapshots);
    let Ok(value) = serde_json::to_value(&layout) else {
        return;
    };
    let json = value.to_string();
    let last = {
        let cached = STATE.lock().last_layout_json.clone();
        match cached {
            Some(j) => j,
            None => {
                let saved = PERSIST
                    .lock()
                    .get_kv(FLOOR_LAYOUT_KEY)
                    .unwrap_or(Value::Null);
                saved.to_string()
            }
        }
    };
    if last == json {
        STATE.lock().last_layout_json = Some(json);
        return;
    }
    match PERSIST.lock().set_kv(FLOOR_LAYOUT_KEY, &value) {
        Ok(()) => STATE.lock().last_layout_json = Some(json),
        Err(e) => log::error!("[floors] persist layout: {e}"),
    }
}

// ─── Which hive a repo works in ──────────────────────────────────────────────

/// A harness with no team at all yet (no legacy roster, no per-repo roster).
fn harness_unused(home: &str) -> bool {
    if exists(&join(&[home, "roster.json"])) {
        return false;
    }
    match std::fs::read_dir(join(&[home, "rosters"])) {
        Ok(rd) => rd
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().ends_with(".json")),
        Err(_) => true,
    }
}

/// An existing folder that may be adopted as a harness: already one, or empty.
pub fn looks_like_harness(path: &str) -> bool {
    if ["hive", "roster.json", "rosters"]
        .iter()
        .any(|f| exists(&join(&[path, f])))
    {
        return true;
    }
    std::fs::read_dir(path).is_ok_and(|mut rd| rd.next().is_none())
}

fn abs_home(h: &str) -> String {
    resolve(&[expand_tilde(h).as_str()])
}

/// The harness `repo` works in (saved link, adopted, or to create).
pub fn harness_for_repo(repo: &str) -> String {
    let cfg = read_config();
    let lookup = HarnessLookup {
        mapping: cfg
            .repo_harnesses
            .clone()
            .unwrap_or_default()
            .into_iter()
            .collect(),
        current: cfg
            .harness_home
            .as_deref()
            .filter(|h| !h.is_empty())
            .map(abs_home),
        recents: cfg
            .recent_hives
            .clone()
            .unwrap_or_default()
            .iter()
            .map(|h| abs_home(h))
            .collect(),
        exists: &exists,
        is_unused: &harness_unused,
        looks_like_harness: &looks_like_harness,
        default_parent: harness_parent(),
    };
    resolve_repo_harness(repo, &lookup).harness
}

/// The repo's saved hive (normalized), when that folder still exists.
pub fn linked_home(repo: &str) -> Option<String> {
    let linked = read_config().repo_harnesses?.get(repo)?.clone();
    if linked.is_empty() {
        return None;
    }
    let abs = abs_home(&linked);
    exists(&abs).then(|| normalize_home(&abs))
}

/// Create the hive folder `home` if needed; its normalized form (the registry key).
fn prepare_home(home: &str) -> Result<String, String> {
    let abs = abs_home(home);
    if !exists(&abs) {
        let made = ensure_harness_home(&abs);
        if !made.ok {
            return Err(made
                .error
                .unwrap_or_else(|| "could not create the hive folder".into()));
        }
    }
    Ok(normalize_home(&abs))
}

/// Save `repo → home` (config.repoHarnesses).
pub fn set_repo_harness(repo: &str, home: &str) {
    let mut cur = read_config().repo_harnesses.unwrap_or_default();
    if cur.get(repo).map(String::as_str) == Some(home) {
        return;
    }
    cur.insert(repo.to_string(), home.to_string());
    if let Err(e) = write_patch(json!({ "repoHarnesses": cur })) {
        log::error!("[floors] repoHarnesses: {e}");
    }
}

/// The hive a repo opens in when nobody is asked: its saved link, else its own hive —
/// created if needed and linked.
pub fn repo_hive(repo: &str) -> Result<String, String> {
    if let Some(linked) = linked_home(repo) {
        set_repo_harness(repo, &linked);
        return Ok(linked);
    }
    if let Some(stale) = read_config()
        .repo_harnesses
        .and_then(|m| m.get(repo).cloned())
    {
        log::info!("[floors] linked hive folder is gone, relinking {repo} (was {stale})");
    }
    let prepared = prepare_home(&harness_for_repo(repo))?;
    set_repo_harness(repo, &prepared);
    Ok(prepared)
}

/// The repos of a running hive: its open floors first, then the other linked repos.
fn repos_of_hive(home: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |r: String| {
        if !out.contains(&r) {
            out.push(r);
        }
    };
    for id in HARNESSES.floors_of(home) {
        if let Some(r) = STATE.lock().floors.repo_of(id) {
            add(r);
        }
    }
    for (repo, h) in read_config().repo_harnesses.unwrap_or_default() {
        if !h.is_empty() && normalize_home(&h) == home {
            add(repo);
        }
    }
    out
}

/// Reject non-string / blank input up front; canonical repo root or `None`.
pub async fn floor_repo_from_input(path: &Value) -> Option<String> {
    let p = path.as_str().filter(|p| !p.trim().is_empty())?.to_string();
    blocking(move || normalize_floor_repo(&p, main_repo_root))
        .await
        .flatten()
}

/// Migration resolver: an agent's live worktree, else its cwd, canonicalised the same
/// way as a chosen floor so the slugs match.
fn resolve_agent_repo(a: AgentLocation) -> Option<String> {
    let p = match a.worktree_path {
        Some(w) if exists(&w) => Some(w),
        _ => a.cwd,
    }?;
    if !exists(&p) {
        return None;
    }
    normalize_floor_repo(&p, main_repo_root)
}

/// One-time split of the current home's legacy shared roster.json into per-repo
/// rosters. Idempotent (marker file) and never fails. BLOCKING (git per agent): call
/// it at boot or through `spawn_blocking`.
pub fn migrate_legacy_roster_of_home() {
    let cfg = read_config();
    let Some(home) = cfg.harness_home.filter(|h| !h.is_empty()) else {
        return;
    };
    let normalize = |p: &str| {
        if p.trim().is_empty() {
            None
        } else {
            normalize_floor_repo(p, main_repo_root)
        }
    };
    let registered: Vec<String> = cfg
        .registered_repos
        .iter()
        .filter_map(|r| normalize(r))
        .collect();
    let home_floor = normalize(&home).unwrap_or_else(|| home.clone());
    let res = tauri::async_runtime::block_on(migrate_legacy_roster(
        &home,
        |a| std::future::ready(resolve_agent_repo(a)),
        MigrationFallbackOpts {
            home: Some(home_floor),
            registered_repos: Some(registered),
            exists: None,
        },
    ));
    if res.migrated {
        log::info!(
            "[floors] legacy roster migrated to {} repo roster(s)",
            res.repos.len()
        );
    }
}

/// Reload a floor's page; its writes stay refused until the reload lands.
pub fn reload_floor(id: u32) {
    super::state::on_next_load(id, move || {
        STATE.lock().floor_writes_blocked.remove(&id);
    });
    match app().and_then(|a| a.get_webview(&floor_label(id))) {
        Some(wv) => {
            if wv.reload().is_err() {
                let _ = wv.eval("location.reload()");
            }
        }
        None => {
            STATE.lock().floor_writes_blocked.remove(&id);
        }
    }
}

// ─── IPC ─────────────────────────────────────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RepoEntry {
    repo_root: String,
    agent_count: usize,
    open: bool,
    harness: Option<String>,
}

pub async fn handle(ctx: &Ctx, channel: &str, args: &[Value]) -> Option<IpcResult> {
    let sender = ctx.floor_id().unwrap_or(0);
    Some(match channel {
        "roster:write" => {
            let blocked = STATE.lock().floor_writes_blocked.contains(&sender);
            match sender_roster(sender).filter(|_| !blocked) {
                None => Ok(json!({ "ok": false, "error": "no floor repo" })),
                Some(store) => {
                    let snap = arg(args, 0).clone();
                    let r = blocking(move || store.lock().write(&snap)).await;
                    match r {
                        Some(r) => to_ipc(r),
                        None => Ok(json!({ "ok": false, "error": "roster write failed" })),
                    }
                }
            }
        }
        "floor:chooseRepo" => choose_repo(sender, arg(args, 0), arg(args, 1)).await,
        "floor:harnessInfo" => {
            let home = runtime_for_sender_ready(sender).await;
            let other = home.as_ref().map_or(0, |h| {
                HARNESSES
                    .floors_of(h)
                    .into_iter()
                    .filter(|id| *id != sender)
                    .count()
            });
            let running: Vec<String> = active_homes()
                .into_iter()
                .filter(|h| Some(h) != home.as_ref())
                .collect();
            Ok(json!({ "harness": home, "otherFloors": other, "runningHives": running }))
        }
        "floor:listRepos" => list_repos().await,
        "floor:hiveError" => {
            runtime_for_sender_ready(sender).await;
            Ok(json!(STATE.lock().hive_errors.get(&sender).cloned()))
        }
        "floor:release" => {
            if runtime_for_sender_ready(sender).await.is_some() {
                return Some(Ok(json!({ "ok": false, "error": "this floor has a hive" })));
            }
            {
                let mut s = STATE.lock();
                s.floor_writes_blocked.insert(sender);
                s.floors.unbind(sender);
                s.hive_errors.remove(&sender);
            }
            let _ = HARNESSES.detach(sender).await;
            persist_open_floors();
            // Back on the picker: no « ask me » badge left on its tab.
            let host = {
                let mut s = STATE.lock();
                s.ask_counts.remove(&sender);
                s.tabs.host_of(sender)
            };
            if let Some(h) = host {
                refresh_host(h);
            }
            reload_floor(sender);
            Ok(json!({ "ok": true }))
        }
        _ => return None,
    })
}

/// `floor:chooseRepo`: open the chosen repo in its hive, next to the running ones. An
/// unlinked repo with hives running first gets `chooseHive`.
async fn choose_repo(sender: u32, path: &Value, opts: &Value) -> IpcResult {
    let Some(repo) = floor_repo_from_input(path).await else {
        return Ok(json!({ "ok": false, "error": "folder not found" }));
    };
    let owner = STATE.lock().floors.owner_of(&repo);
    if let Some(o) = owner.filter(|o| *o != sender) {
        focus_floor(o);
        return Ok(json!({ "ok": false, "focused": true }));
    }
    let has_window = {
        let s = STATE.lock();
        s.tabs
            .host_of(sender)
            .is_some_and(|h| s.hosts.contains_key(&h))
    };
    if !has_window {
        return Ok(json!({ "ok": false, "error": "no window" }));
    }
    // A chosen hive is only taken when it is one of the running hives.
    let choice = match opts.get("hive") {
        Some(Value::String(h)) if h == "own" => Some(FloorOpenChoice { hive: "own".into() }),
        Some(Value::String(h)) if !h.is_empty() => Some(FloorOpenChoice {
            hive: normalize_home(h),
        }),
        _ => None,
    };
    let linked = linked_home(&repo);
    let decision = decide_floor_open(
        &repo,
        linked.as_deref(),
        &active_homes(),
        choice.as_ref(),
        harness_for_repo,
    );
    let home = match decision {
        FloorOpenDecision::Ask { active_homes } => {
            let hives: Vec<Value> = active_homes
                .iter()
                .map(|h| json!({ "home": h, "repos": repos_of_hive(h) }))
                .collect();
            return Ok(json!({ "ok": false, "chooseHive": hives }));
        }
        FloorOpenDecision::Open { home, .. } => home,
    };
    let home = match prepare_home(&home) {
        Ok(h) => h,
        Err(e) => return Ok(json!({ "ok": false, "error": e })),
    };
    if STATE.lock().moving_homes.contains(&home) {
        return Ok(json!({
            "ok": false,
            "error": "This hive is moving to another folder; try again in a moment."
        }));
    }
    // From the bind on, a write still in flight from the old page is refused.
    let bound = {
        let mut s = STATE.lock();
        s.floor_writes_blocked.insert(sender);
        let b = s.floors.bind(sender, &repo);
        if !b.ok {
            s.floor_writes_blocked.remove(&sender);
        }
        b
    };
    if !bound.ok {
        if let Some(o) = bound.owner_id {
            focus_floor(o);
        }
        return Ok(json!({ "ok": false, "focused": true }));
    }
    if !attach_result(attach_floor(sender, &home)).await {
        // The hive did not start: the window stays on the picker, free to pick again.
        {
            let mut s = STATE.lock();
            s.floor_writes_blocked.remove(&sender);
            s.floors.unbind(sender);
            s.hive_errors.remove(&sender);
        }
        let _ = HARNESSES.detach(sender).await;
        log::error!("[floors] hive did not start for {repo} in {home}");
        return Ok(json!({ "ok": false, "error": format!("The hive could not start in {home}.") }));
    }
    set_repo_harness(&repo, &home);
    if read_config().harness_home.as_deref() != Some(home.as_str())
        && let Err(e) = write_patch(json!({ "harnessHome": home }))
    {
        log::error!("[floors] harnessHome: {e}");
    }
    persist_open_floors();
    let repos = read_config().registered_repos;
    let mut next = vec![repo.clone()];
    next.extend(repos.into_iter().filter(|r| *r != repo));
    if let Err(e) = write_patch(json!({ "registeredRepos": next })) {
        log::error!("[floors] registeredRepos: {e}");
    }
    if !floor_alive(sender) {
        return Ok(json!({ "ok": true }));
    }
    // The reloaded page reports its own « ask me » count: no stale badge meanwhile.
    let host = {
        let mut s = STATE.lock();
        s.ask_counts.remove(&sender);
        s.tabs.host_of(sender)
    };
    if let Some(h) = host {
        refresh_host(h);
    }
    reload_floor(sender);
    Ok(json!({ "ok": true }))
}

/// `floor:listRepos`: the rostered repos of the running hives (and the last-used one),
/// then the registered repos.
async fn list_repos() -> IpcResult {
    let cfg = read_config();
    let links = cfg.repo_harnesses.clone().unwrap_or_default();
    let linked_to: HashMap<String, String> = links
        .iter()
        .filter(|(_, h)| !h.is_empty())
        .map(|(r, h)| (r.clone(), normalize_home(h)))
        .collect();
    let mut homes: Vec<String> = active_homes();
    if let Some(h) = cfg.harness_home.as_deref().filter(|h| !h.is_empty()) {
        let n = normalize_home(h);
        if !homes.contains(&n) {
            homes.push(n);
        }
    }
    let mut out: Vec<RepoEntry> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for home in &homes {
        let h = home.clone();
        let rosters = blocking(move || list_repo_rosters(&h))
            .await
            .unwrap_or_default();
        for r in rosters {
            if seen.contains(&r.repo_root) {
                continue;
            }
            if let Some(own) = linked_to.get(&r.repo_root)
                && own != home
            {
                continue;
            }
            seen.insert(r.repo_root.clone());
            let open = STATE.lock().floors.owner_of(&r.repo_root).is_some();
            out.push(RepoEntry {
                harness: links.get(&r.repo_root).cloned(),
                repo_root: r.repo_root,
                agent_count: r.agent_count,
                open,
            });
        }
    }
    for r in &cfg.registered_repos {
        let Some(repo) = floor_repo_from_input(&Value::String(r.clone())).await else {
            continue;
        };
        if seen.contains(&repo) {
            continue;
        }
        seen.insert(repo.clone());
        let open = STATE.lock().floors.owner_of(&repo).is_some();
        out.push(RepoEntry {
            harness: links.get(&repo).cloned(),
            repo_root: repo,
            agent_count: 0,
            open,
        });
    }
    to_ipc(out)
}

/// `roster:readSync`, `config:homeSync`, `floor:hiveKeySync`, `floor:repoSync`.
pub fn handle_sync(floor_id: u32, channel: &str) -> Option<Value> {
    Some(match channel {
        "roster:readSync" => sender_roster(floor_id)
            .and_then(|s| s.lock().read())
            .and_then(|snap| serde_json::to_value(snap).ok())
            .unwrap_or(Value::Null),
        "config:homeSync" => json!(sender_home_sync(floor_id)),
        "floor:hiveKeySync" => json!(sender_home_sync(floor_id).map(|h| harness_key(&h))),
        "floor:repoSync" => json!(STATE.lock().floors.repo_of(floor_id)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_names_the_repo() {
        assert_eq!(floor_title("/code/alpha"), "alpha — Ereboard");
    }

    #[test]
    fn harness_detection() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().to_string_lossy().to_string();
        assert!(looks_like_harness(&p), "empty folder can be adopted");
        assert!(harness_unused(&p));
        std::fs::write(d.path().join("x.txt"), "x").unwrap();
        assert!(!looks_like_harness(&p));
        std::fs::create_dir(d.path().join("rosters")).unwrap();
        assert!(looks_like_harness(&p));
        assert!(harness_unused(&p));
        std::fs::write(d.path().join("rosters").join("a.json"), "{}").unwrap();
        assert!(!harness_unused(&p));
    }

    #[test]
    fn sync_reads_of_an_unbound_floor_are_null() {
        assert_eq!(handle_sync(999_999, "floor:repoSync"), Some(Value::Null));
        assert_eq!(handle_sync(999_999, "config:homeSync"), Some(Value::Null));
        assert_eq!(handle_sync(999_999, "roster:readSync"), Some(Value::Null));
        assert_eq!(handle_sync(999_999, "nope"), None);
    }
}
