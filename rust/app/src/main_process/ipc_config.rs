//! "IPC: config" of `src/main/index.ts`: the per-floor config view, `config:get`,
//! `config:update`, `config:ensureHome`, `config:changeHome` (move the sender's hive to
//! another folder) and the `config:changed` fan-out.
//!
//! API (crate): [`floor_config_view`], [`install_config_listener`],
//! [`migrate_agent_keyed_stores`], [`handle`].

use super::floors::{
    looks_like_harness, migrate_legacy_roster_of_home, reload_floor, set_repo_harness,
};
use super::state::{
    HARNESSES, STATE, active_homes, app, attach_bound_floors, attach_floor, attach_result,
    floor_alive, floor_label, runtime_for_sender_ready, sender_home_sync,
};
use super::{to_ipc, write_patch};
use crate::agent_keys::{migrate_paused_agents, rekey_paused_agents};
use crate::config::{HarnessConfig, ensure_harness_home, on_config_written, read_config};
use crate::fs::expand_tilde;
use crate::harness_key::{harness_key, normalize_home};
use crate::hive_move::{MoveTargetOpts, move_target_taken};
use crate::ipc::{Ctx, IpcResult, arg};
use crate::path_util::{join, resolve};
use serde_json::{Map, Value, json};
use std::path::Path;

/// `config` as the floor sees it: global settings, but `harnessHome` is the home of the
/// floor's OWN hive (null: none yet), and `recentHives` normalized the same way.
pub fn floor_config_view(config: &HarnessConfig, floor_id: u32) -> Value {
    let mut v = serde_json::to_value(config).unwrap_or(Value::Null);
    if let Value::Object(o) = &mut v {
        if let Some(recents) = &config.recent_hives {
            let mut out: Vec<String> = Vec::new();
            for h in recents.iter().filter(|h| !h.is_empty()) {
                let n = normalize_home(h);
                if !out.contains(&n) {
                    out.push(n);
                }
            }
            o.insert("recentHives".into(), json!(out));
        }
        o.insert("harnessHome".into(), json!(sender_home_sync(floor_id)));
    }
    v
}

/// The per-floor view after the floor's in-flight attach.
async fn config_for_sender(floor_id: u32) -> Value {
    runtime_for_sender_ready(floor_id).await;
    floor_config_view(&read_config(), floor_id)
}

/// Every floor loads the config once: tell them all when a setting is saved.
pub fn install_config_listener() {
    let unsubscribe = on_config_written(|config| {
        let Some(app) = app() else { return };
        let ids: Vec<u32> = STATE.lock().floor_views.iter().copied().collect();
        for id in ids {
            if !floor_alive(id) {
                continue;
            }
            // Per-floor view: the raw global harnessHome never replaces a floor's own.
            crate::events::emit_to(
                &app,
                &floor_label(id),
                "config:changed",
                floor_config_view(config, id),
            );
        }
    });
    // For the app's lifetime.
    std::mem::forget(unsubscribe);
}

/// Legacy per-agent stores keyed by bare agent id are attributed to `config.harnessHome`.
pub fn migrate_agent_keyed_stores() {
    let cfg = read_config();
    let Some(home) = cfg.harness_home.filter(|h| !h.is_empty()) else {
        return;
    };
    let legacy_key = harness_key(&home);
    if let Some(paused) = cfg.auto_delivery_paused_agents.filter(|p| !p.is_empty()) {
        let migrated = migrate_paused_agents(&paused, &legacy_key);
        if migrated != paused
            && let Err(e) = write_patch(json!({ "autoDeliveryPausedAgents": migrated }))
        {
            log::error!("[migrate] autoDeliveryPausedAgents: {e}");
        }
    }
}

pub async fn handle(ctx: &Ctx, channel: &str, args: &[Value]) -> Option<IpcResult> {
    let sender = ctx.floor_id().unwrap_or(0);
    Some(match channel {
        "config:get" => Ok(config_for_sender(sender).await),
        "config:update" => {
            let had_home = read_config().harness_home.is_some_and(|h| !h.is_empty());
            let mut patch: Map<String, Value> =
                arg(args, 0).as_object().cloned().unwrap_or_default();
            // Once a home is configured, harnessHome is main's (the last-used hive).
            if had_home {
                patch.remove("harnessHome");
            }
            let next = match crate::config::write_config(&patch) {
                Ok(c) => c,
                Err(e) => return Some(Err(e)),
            };
            if patch
                .get("orchestratorMaySpawn")
                .is_some_and(Value::is_boolean)
            {
                for h in HARNESSES.all() {
                    h.hive
                        .set_orchestrator_may_spawn(next.orchestrator_may_spawn);
                }
            }
            if !had_home && next.harness_home.is_some_and(|h| !h.is_empty()) {
                log::info!(
                    "[hive] harnessHome configured — starting the hive of every bound floor"
                );
                attach_bound_floors();
            }
            Ok(config_for_sender(sender).await)
        }
        "config:ensureHome" => match arg(args, 0).as_str().filter(|p| !p.is_empty()) {
            None => Ok(json!({ "ok": false, "error": "invalid path" })),
            Some(p) => to_ipc(ensure_harness_home(p)),
        },
        "config:changeHome" => {
            let p = arg(args, 0);
            let Some(new_home) = p
                .get("newHome")
                .and_then(Value::as_str)
                .filter(|h| !h.is_empty())
            else {
                return Some(Ok(json!({ "ok": false, "error": "invalid newHome" })));
            };
            let mode = if p.get("mode").and_then(Value::as_str) == Some("fresh") {
                Mode::Fresh
            } else {
                Mode::Move
            };
            Ok(move_hive_home(sender, new_home, mode).await)
        }
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Move,
    Fresh,
}

/// True when `a` and `b` are distinct folders, one inside the other.
fn homes_nested(a: &str, b: &str) -> bool {
    if a == b {
        return false;
    }
    let sep = std::path::MAIN_SEPARATOR;
    format!("{a}{sep}").starts_with(&format!("{b}{sep}"))
        || format!("{b}{sep}").starts_with(&format!("{a}{sep}"))
}

fn err(e: impl Into<String>) -> Value {
    json!({ "ok": false, "error": e.into() })
}

/// Re-point the sender's hive (all its floors, all repos linked to it) at
/// `raw_new_home`: stop it, optionally copy, relink, re-attach, reload.
async fn move_hive_home(sender: u32, raw_new_home: &str, mode: Mode) -> Value {
    let new_raw = resolve(&[expand_tilde(raw_new_home).as_str()]);
    let old_home = runtime_for_sender_ready(sender).await;
    if let Some(old) = &old_home
        && STATE.lock().moving_homes.contains(old)
    {
        return err("This hive is already moving.");
    }
    // Every floor of this hive — attached or attaching — the sender included.
    let mut floor_ids: Vec<u32> = old_home
        .as_ref()
        .map(|h| HARNESSES.floors_of(h))
        .unwrap_or_default();
    if let Some(old) = &old_home {
        let s = STATE.lock();
        for (id, p) in &s.pending_attach {
            if &p.home == old && !floor_ids.contains(id) {
                floor_ids.push(*id);
            }
        }
    }
    if !floor_ids.contains(&sender) {
        floor_ids.push(sender);
    }
    let moved_repos: Vec<String> = {
        let s = STATE.lock();
        floor_ids
            .iter()
            .filter_map(|id| s.floors.repo_of(*id))
            .collect()
    };

    // 'move' copies over the target's hive data: refuse another hive's folder, before
    // anything is created.
    if mode == Mode::Move
        && let Some(old) = &old_home
    {
        let target = normalize_home(&new_raw);
        let links: Map<String, Value> = read_config()
            .repo_harnesses
            .unwrap_or_default()
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect();
        let holds = Path::new(&new_raw).exists()
            && looks_like_harness(&new_raw)
            && std::fs::read_dir(&new_raw).is_ok_and(|mut rd| rd.next().is_some());
        if &target != old
            && move_target_taken(
                &target,
                &MoveTargetOpts {
                    old_home: old,
                    moving_repos: &moved_repos,
                    links: &links,
                    normalize: &normalize_home,
                    holds_harness_data: holds,
                },
            )
        {
            return err("That folder already holds another hive. Pick an empty folder.");
        }
    }

    // The guards compare normalized homes, so the folder must exist first.
    let ensured = ensure_harness_home(&new_raw);
    if !ensured.ok {
        return serde_json::to_value(ensured).unwrap_or(Value::Null);
    }
    let new_home = normalize_home(&new_raw);
    if let Some(old) = &old_home {
        if &new_home == old {
            return err("That is already the current home folder.");
        }
        if homes_nested(&new_home, old) {
            return err("Pick a folder that is not inside (or a parent of) the current home.");
        }
    }
    let mut others: Vec<String> = active_homes();
    others.extend(STATE.lock().moving_homes.iter().cloned());
    for other in others {
        if Some(&other) == old_home.as_ref() {
            continue;
        }
        if other == new_home {
            return err("That folder is the hive of other open floors. Pick another folder.");
        }
        if homes_nested(&new_home, &other) {
            return err("Pick a folder that is not inside (or a parent of) another open hive.");
        }
    }

    {
        let mut s = STATE.lock();
        if let Some(old) = &old_home {
            s.moving_homes.insert(old.clone());
        }
        s.moving_homes.insert(new_home.clone());
    }
    let out = move_floors_home(
        old_home.as_deref(),
        &new_home,
        mode,
        &floor_ids,
        &moved_repos,
    )
    .await;
    {
        let mut s = STATE.lock();
        if let Some(old) = &old_home {
            s.moving_homes.remove(old);
        }
        s.moving_homes.remove(&new_home);
    }
    out
}

/// Copy one tree (`cpSync(..., { recursive, force, dereference: false })`).
fn copy_tree(src: &str, dst: &str) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(src)?;
        let _ = std::fs::remove_file(dst);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, dst)?;
        #[cfg(not(unix))]
        std::fs::copy(src, dst).map(|_| ())?;
        return Ok(());
    }
    if meta.is_dir() {
        std::fs::create_dir_all(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().to_string();
            copy_tree(&join(&[src, &name]), &join(&[dst, &name]))?;
        }
        return Ok(());
    }
    std::fs::copy(src, dst).map(|_| ())
}

/// moveHiveHome past its guards: stop, copy, relink, re-attach, reload.
async fn move_floors_home(
    old_home: Option<&str>,
    new_home: &str,
    mode: Mode,
    floor_ids: &[u32],
    moved_repos: &[String],
) -> Value {
    {
        let mut s = STATE.lock();
        for id in floor_ids {
            s.floor_writes_blocked.insert(*id);
            s.pending_attach.remove(id);
        }
    }
    // The hive stops quietly (no archive, worktrees kept).
    for id in floor_ids {
        if let Some(h) = HARNESSES.runtime_for(*id) {
            h.ext.quiet.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    for id in floor_ids {
        if let Err(e) = HARNESSES.detach(*id).await {
            log::error!("[hive] detach: {e}");
        }
    }

    if mode == Mode::Move
        && let Some(old) = old_home
    {
        let old = old.to_string();
        let new = new_home.to_string();
        let copied = super::blocking(move || -> Result<(), String> {
            for sub in ["hive", "roster.json", "roster-backups", "rosters"] {
                let src = join(&[old.as_str(), sub]);
                if !Path::new(&src).exists() {
                    continue;
                }
                copy_tree(&src, &join(&[new.as_str(), sub])).map_err(|e| e.to_string())?;
            }
            Ok(())
        })
        .await
        .unwrap_or_else(|| Err("copy aborted".into()));
        if let Err(e) = copied {
            let error = format!("Could not copy data: {e}");
            log::error!("[hive] changeHome: {error}");
            reattach_and_reload(floor_ids, old_home.unwrap_or_default()).await;
            return err(error);
        }
    }

    if mode == Mode::Move {
        relink_hive(old_home, new_home);
        if let Some(old) = old_home {
            rekey_hive_state(old, new_home);
        }
    }
    for repo in moved_repos {
        set_repo_harness(repo, new_home);
    }
    if let Err(e) = write_patch(json!({ "harnessHome": new_home })) {
        log::error!("[hive] harnessHome: {e}");
    }
    super::blocking(migrate_legacy_roster_of_home).await;
    reattach_and_reload(floor_ids, new_home).await
}

/// 'move': the per-agent state keyed by the old hive key follows the new key.
fn rekey_hive_state(old_home: &str, new_home: &str) {
    let old_key = harness_key(old_home);
    let new_key = harness_key(new_home);
    if old_key == new_key {
        return;
    }
    let paused = read_config()
        .auto_delivery_paused_agents
        .unwrap_or_default();
    let next = rekey_paused_agents(&paused, &old_key, &new_key);
    if next != paused
        && let Err(e) = write_patch(json!({ "autoDeliveryPausedAgents": next }))
    {
        log::error!("[hive] rekey paused agents: {e}");
    }
    super::schedule::rekey_context_last_run(&old_key, &new_key);
}

/// Point every `config.repoHarnesses` entry of `old_home` at `new_home`.
fn relink_hive(old_home: Option<&str>, new_home: &str) {
    let Some(old) = old_home else { return };
    let cur = read_config().repo_harnesses.unwrap_or_default();
    let mut next = cur.clone();
    let mut changed = false;
    for (repo, home) in &cur {
        if home.is_empty() || normalize_home(home) != old {
            continue;
        }
        next.insert(repo.clone(), new_home.to_string());
        changed = true;
    }
    if changed && let Err(e) = write_patch(json!({ "repoHarnesses": next })) {
        log::error!("[floors] relink repoHarnesses: {e}");
    }
}

/// Attach the floors bound to a repo to the hive at `home` and reload them all.
async fn reattach_and_reload(floor_ids: &[u32], home: &str) -> Value {
    let mut waits = Vec::new();
    for id in floor_ids {
        if !floor_alive(*id) {
            STATE.lock().floor_writes_blocked.remove(id);
            continue;
        }
        let bound = STATE.lock().floors.repo_of(*id).is_some();
        if bound {
            waits.push(attach_floor(*id, home));
        }
        STATE.lock().floor_writes_blocked.insert(*id);
        reload_floor(*id);
    }
    let mut all_ok = true;
    for w in waits {
        all_ok &= attach_result(w).await;
    }
    if !all_ok {
        return err(format!("The hive could not start in {home}."));
    }
    json!({ "ok": true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_homes() {
        assert!(!homes_nested("/a", "/a"));
        assert!(homes_nested("/a/b", "/a"));
        assert!(homes_nested("/a", "/a/b"));
        assert!(!homes_nested("/ab", "/a"));
    }

    #[test]
    fn config_view_carries_the_floors_home() {
        let cfg = HarnessConfig {
            harness_home: Some("/global".into()),
            recent_hives: Some(vec!["/x".into(), "".into(), "/x".into()]),
            ..Default::default()
        };
        let v = floor_config_view(&cfg, 900_200);
        assert_eq!(v["harnessHome"], Value::Null);
        assert_eq!(v["recentHives"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn copy_tree_copies_nested_files() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src");
        std::fs::create_dir_all(src.join("a")).unwrap();
        std::fs::write(src.join("a").join("f.txt"), "hi").unwrap();
        let dst = d.path().join("dst");
        copy_tree(&src.to_string_lossy(), &dst.to_string_lossy()).unwrap();
        assert_eq!(
            std::fs::read_to_string(dst.join("a").join("f.txt")).unwrap(),
            "hi"
        );
    }
}
