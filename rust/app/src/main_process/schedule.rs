//! Scheduled missions (recurring auto-dispatch), the heartbeat, and the context trigger
//! (auto-compact / auto-clear cadences): `missions:*`, `triggers:*`, `missions:updated`,
//! `trigger:context`, `mission:autoCompact`.
//!
//! Timers are tokio tasks (one per mission / per context action): aborting the task is
//! `clearTimeout` + `clearInterval`.

use super::runtime::{Hive, pty_for_agent, spawn_task};
use super::state::{HARNESSES, PERSIST, PTY, PTY_HIVE};
use super::{to_ipc, write_patch};
use crate::config::{
    ContextRule, ContextTriggerConfig, MissionKind, ScheduledMission, compact_maintenance_mission,
    default_context_trigger, heartbeat_mission, ops_standup_mission, read_config,
};
use crate::harness_runtime::HarnessRuntime;
use crate::ipc::{IpcResult, arg};
use crate::mission_targets::{MissionRuntimeView, mission_targets, plan_last_run_migration};
use crate::worker_wake::now_ms;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::task::AbortHandle;

static MISSION_TIMERS: Lazy<Mutex<HashMap<String, AbortHandle>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static CONTEXT_TIMERS: Lazy<Mutex<HashMap<&'static str, AbortHandle>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

fn sleep_ms(ms: f64) -> tokio::time::Sleep {
    tokio::time::sleep(Duration::from_millis(ms.max(0.0) as u64))
}

fn missions() -> Vec<ScheduledMission> {
    read_config().missions.unwrap_or_default()
}

fn write_missions(list: &[ScheduledMission]) {
    if let Err(e) = write_patch(json!({ "missions": list })) {
        log::error!("[scheduler] write missions: {e}");
    }
}

/// Stamp `lastFiredAt = now` on one mission.
fn stamp_mission(id: &str) {
    let now = now_ms() as f64;
    let next: Vec<ScheduledMission> = missions()
        .into_iter()
        .map(|mut x| {
            if x.id == id {
                x.last_fired_at = Some(now);
            }
            x
        })
        .collect();
    write_missions(&next);
}

/// Clear and forget every armed mission timer.
pub fn clear_mission_timers() {
    for (_, t) in MISSION_TIMERS.lock().drain() {
        t.abort();
    }
}

/// Snapshot of every active hive for `mission_targets` (non-archived agents only).
fn harness_views() -> Vec<MissionRuntimeView> {
    HARNESSES
        .all()
        .iter()
        .map(|h| {
            let reg = h.hive.registry();
            MissionRuntimeView {
                key: h.key.clone(),
                god_id: reg.god_id.clone(),
                agent_ids: reg
                    .agents
                    .iter()
                    .filter(|(_, a)| a.archived != Some(true))
                    .map(|(id, _)| id.clone())
                    .collect(),
            }
        })
        .collect()
}

/// Let each hive's SCHEDULES panel refresh its "last fired".
fn emit_missions_updated() {
    for h in HARNESSES.all() {
        h.emit("missions:updated", Value::Null);
    }
}

fn fire_mission(m: &ScheduledMission) {
    // A compact mission carries no dispatch: it only asks for compaction.
    if m.kind != Some(MissionKind::Compact) {
        let all = HARNESSES.all();
        for t in mission_targets(&m.to, &harness_views()) {
            if let Some(h) = all.iter().find(|h| h.key == t.key)
                && h.hive.enabled()
                && let Err(e) = h.hive.send(
                    &json!({ "to": t.agent_id, "act": "request", "subject": m.label, "body": m.body }),
                    "scheduler",
                )
            {
                log::error!("[scheduler] mission {} {e}", m.id);
            }
        }
    }
    if m.auto_compact == Some(true) || m.kind == Some(MissionKind::Compact) {
        emit_context_trigger("compact", &context_rule("compact"));
    }
    stamp_mission(&m.id);
    emit_missions_updated();
}

/// Rebuild the scheduler from config: clear every timer, then arm each enabled mission
/// honoring its `lastFiredAt`.
pub fn sync_missions() {
    clear_mission_timers();
    for m in missions() {
        if !m.enabled {
            continue;
        }
        let heartbeat = m.kind == Some(MissionKind::Heartbeat);
        let weekly = if heartbeat {
            None
        } else {
            m.weekly
                .as_ref()
                .and_then(|w| serde_json::to_value(w).ok())
                .and_then(|w| shared_core::port::normalize_weekly(w).ok().flatten())
        };
        if weekly.is_none() && m.interval_ms <= 0.0 {
            continue;
        }
        let id = m.id.clone();
        let task = if heartbeat {
            arm_heartbeat(m)
        } else if let Some(weekly) = weekly {
            // Self-rescheduling: the gap between two slots varies. `just_fired` is the
            // spin guard: a failed stamp can never make the delay 0 forever.
            spawn_task(async move {
                let mut just_fired = false;
                loop {
                    let now = now_ms() as f64;
                    let persisted = missions()
                        .iter()
                        .find(|x| x.id == m.id)
                        .and_then(|x| x.last_fired_at)
                        .unwrap_or(0.0);
                    let last = if just_fired {
                        persisted.max(now)
                    } else {
                        persisted
                    };
                    let Some(delay) =
                        shared_core::port::weekly_delay_ms(weekly.clone(), now, Some(last))
                            .ok()
                            .flatten()
                    else {
                        break;
                    };
                    sleep_ms(delay).await;
                    fire_mission(&m);
                    just_fired = true;
                }
            })
        } else {
            let remaining =
                (m.interval_ms - (now_ms() as f64 - m.last_fired_at.unwrap_or(0.0))).max(0.0);
            spawn_task(async move {
                sleep_ms(remaining).await;
                loop {
                    fire_mission(&m);
                    sleep_ms(m.interval_ms).await;
                }
            })
        };
        MISSION_TIMERS.lock().insert(id, task.abort_handle());
    }
}

// ─── Context trigger ─────────────────────────────────────────────────────────

const CONTEXT_LAST_RUN_KV_KEY: &str = "triggers.context.lastRun";
static CONTEXT_LAST_RUN: Lazy<Mutex<HashMap<String, Map<String, Value>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static CONTEXT_MIGRATED: AtomicBool = AtomicBool::new(false);

fn kv_key(key: &str) -> String {
    format!("{CONTEXT_LAST_RUN_KV_KEY}.{key}")
}

fn kv_obj(key: &str) -> Option<Map<String, Value>> {
    match PERSIST.lock().get_kv(key) {
        Some(Value::Object(m)) => Some(m),
        _ => None,
    }
}

/// The hive the legacy global value belongs to: the configured `harnessHome`.
fn configured_home_key() -> Option<String> {
    read_config()
        .harness_home
        .filter(|h| !h.is_empty())
        .map(|h| crate::harness_key::harness_key(&h))
}

fn migrate_legacy_context_last_run() {
    if CONTEXT_MIGRATED.swap(true, Ordering::SeqCst) {
        return;
    }
    let home_key = configured_home_key();
    let legacy = kv_obj(CONTEXT_LAST_RUN_KV_KEY);
    let existing = home_key.as_deref().and_then(|k| kv_obj(&kv_key(k)));
    let plan = plan_last_run_migration(legacy.as_ref(), home_key.as_deref(), existing.as_ref());
    if let (Some(copy), Some(k)) = (plan.copy_to, home_key.as_deref())
        && let Err(e) = PERSIST.lock().set_kv(&kv_key(k), &Value::Object(copy))
    {
        log::warn!("[triggers] migrate last run: {e}");
    }
    if plan.delete_legacy {
        let _ = PERSIST.lock().delete_kv(CONTEXT_LAST_RUN_KV_KEY);
    }
}

fn context_run_map(key: &str) -> Map<String, Value> {
    migrate_legacy_context_last_run();
    if let Some(m) = CONTEXT_LAST_RUN.lock().get(key) {
        return m.clone();
    }
    let m = kv_obj(&kv_key(key)).unwrap_or_default();
    CONTEXT_LAST_RUN.lock().insert(key.to_string(), m.clone());
    m
}

/// Every active hive, plus the configured one (it may not be running yet).
fn context_run_keys() -> Vec<String> {
    let mut keys: Vec<String> = HARNESSES.all().iter().map(|h| h.key.clone()).collect();
    if let Some(k) = configured_home_key()
        && !keys.contains(&k)
    {
        keys.push(k);
    }
    keys
}

/// When the rule last ran (most recent across hives). An unrecorded half is stamped
/// NOW: a first launch waits a full cadence instead of compacting at once.
fn context_last_run_at(action: &str) -> f64 {
    let best = context_run_keys()
        .iter()
        .filter_map(|k| context_run_map(k).get(action).and_then(Value::as_f64))
        .filter(|v| v.is_finite())
        .fold(None, |b: Option<f64>, v| Some(b.map_or(v, |b| b.max(v))));
    best.unwrap_or_else(|| stamp_context_run(action, now_ms() as f64))
}

fn stamp_context_run(action: &str, at: f64) -> f64 {
    for key in context_run_keys() {
        let mut map = context_run_map(&key);
        map.insert(action.to_string(), json!(at));
        CONTEXT_LAST_RUN.lock().insert(key.clone(), map.clone());
        let _ = PERSIST.lock().set_kv(&kv_key(&key), &Value::Object(map));
    }
    at
}

/// A hive moved to a new key: its last runs follow (`rekeyHiveState`).
pub fn rekey_context_last_run(old_key: &str, new_key: &str) {
    let merged = crate::hive_move::merge_last_run(
        Some(&context_run_map(old_key)),
        Some(&context_run_map(new_key)),
    );
    CONTEXT_LAST_RUN
        .lock()
        .insert(new_key.to_string(), merged.clone());
    if let Err(e) = PERSIST
        .lock()
        .set_kv(&kv_key(new_key), &Value::Object(merged))
    {
        log::error!("[hive] rekey context last runs: {e}");
    }
}

fn context_trigger() -> ContextTriggerConfig {
    read_config()
        .context_trigger
        .unwrap_or_else(default_context_trigger)
}

/// The live rule for one half.
fn context_rule(action: &str) -> ContextRule {
    let c = context_trigger();
    if action == "clear" {
        c.clear
    } else {
        c.compact
    }
}

pub fn clear_context_timers() {
    for (_, t) in CONTEXT_TIMERS.lock().drain() {
        t.abort();
    }
}

/// Ask the renderer to run one half of the context trigger.
fn emit_context_trigger(action: &str, rule: &ContextRule) {
    let payload = json!({ "action": action, "rule": rule });
    for h in HARNESSES.all() {
        h.emit("trigger:context", payload.clone());
    }
    // Transitional alias for the pre-Triggers listener.
    if action == "compact" {
        for h in HARNESSES.all() {
            h.emit("mission:autoCompact", Value::Null);
        }
    }
}

/// (Re)arm both context timers from config (clear-then-arm).
pub fn sync_context_triggers() {
    clear_context_timers();
    for action in ["compact", "clear"] {
        let rule = context_rule(action);
        if !rule.enabled || rule.every_ms <= 0.0 {
            continue;
        }
        let remaining = (rule.every_ms - (now_ms() as f64 - context_last_run_at(action))).max(0.0);
        let every = rule.every_ms;
        let task = spawn_task(async move {
            sleep_ms(remaining).await;
            loop {
                stamp_context_run(action, now_ms() as f64);
                emit_context_trigger(action, &context_rule(action));
                sleep_ms(every).await;
            }
        });
        CONTEXT_TIMERS.lock().insert(action, task.abort_handle());
    }
}

/// One-time migrations of the built-in missions (ops standup and heartbeat seeds, the
/// compact-maintenance retirement, the autoCompact flag strip).
pub fn ensure_default_missions() {
    let now = now_ms() as f64;
    let cfg = read_config();
    if cfg.ops_standup_seeded != Some(true) {
        let mut list = cfg.missions.clone().unwrap_or_default();
        let ops = ops_standup_mission();
        if !list.iter().any(|m| m.id == ops.id) {
            list.push(ScheduledMission {
                last_fired_at: Some(now),
                ..ops
            });
        }
        let _ = write_patch(json!({ "missions": list, "opsStandupSeeded": true }));
    }
    let cfg = read_config();
    if cfg.heartbeat_seeded != Some(true) {
        let mut list = cfg.missions.clone().unwrap_or_default();
        let hb = heartbeat_mission();
        if !list.iter().any(|m| m.id == hb.id) {
            list.push(ScheduledMission {
                last_fired_at: Some(now),
                ..hb
            });
        }
        let _ = write_patch(json!({ "missions": list, "heartbeatSeeded": true }));
    }
    let cfg = read_config();
    let list = cfg.missions.clone().unwrap_or_default();
    let retired_id = compact_maintenance_mission().id;
    if let Some(retiring) = list.iter().find(|m| m.id == retired_id).cloned() {
        let mut trigger = cfg
            .context_trigger
            .clone()
            .unwrap_or_else(default_context_trigger);
        trigger.compact.enabled = retiring.enabled;
        if retiring.interval_ms > 0.0 {
            trigger.compact.every_ms = retiring.interval_ms;
        }
        let rest: Vec<_> = list
            .iter()
            .filter(|m| m.id != retired_id)
            .cloned()
            .collect();
        let _ = write_patch(json!({
            "missions": rest,
            "contextTrigger": trigger,
            "compactMaintenanceSeeded": true,
        }));
        if let Some(at) = retiring.last_fired_at.filter(|a| *a > 0.0) {
            stamp_context_run("compact", at);
        }
        log::info!(
            "[triggers] retired the compact-maintenance mission into contextTrigger.compact (enabled: {}, everyMs: {})",
            retiring.enabled,
            retiring.interval_ms
        );
    }
    let list = missions();
    if list.iter().any(|m| m.auto_compact == Some(true)) {
        let stripped: Vec<_> = list
            .into_iter()
            .map(|mut m| {
                m.auto_compact = None;
                m
            })
            .collect();
        write_missions(&stripped);
        log::info!(
            "[triggers] dropped the legacy per-mission autoCompact flag — contextTrigger.compact is now the only schedule that compacts"
        );
    }
}

// ─── Heartbeat ───────────────────────────────────────────────────────────────

fn mtime_ms(p: &Path) -> Option<f64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(m.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as f64)
}

/// Is the floor quiet? From log.jsonl, each agent's inbox + outbox/.sent mtimes, and
/// this hive's live PTYs' last output.
fn is_floor_quiet(rt: &HarnessRuntime, threshold_ms: f64) -> bool {
    let Some(root) = rt.hive.root() else {
        return false;
    };
    let root = Path::new(&root);
    let mut times: Vec<f64> = vec![];
    times.extend(mtime_ms(&root.join("log.jsonl")));
    if let Ok(rd) = std::fs::read_dir(root.join("agents")) {
        for e in rd.flatten() {
            times.extend(mtime_ms(&e.path().join("inbox")));
            times.extend(mtime_ms(&e.path().join("outbox").join(".sent")));
        }
    }
    let homes = PTY_HIVE.lock().clone();
    for t in PTY.list() {
        if homes.get(&t.id) == Some(&rt.home) {
            times.push(t.last_output_at as f64);
        }
    }
    let Some(max) = times.into_iter().reduce(f64::max) else {
        return false;
    };
    now_ms() as f64 - max > threshold_ms
}

/// Newest coordination-file mtime for one agent (files only, no PTY output).
fn last_coordination_at(rt: &HarnessRuntime, agent_id: &str) -> f64 {
    let Some(root) = rt.hive.root() else {
        return 0.0;
    };
    let dir = Path::new(&root).join("agents").join(agent_id);
    [
        dir.join("inbox"),
        dir.join("inbox").join(".done"),
        dir.join("outbox"),
        dir.join("outbox").join(".sent"),
        dir.join("memory.md"),
    ]
    .iter()
    .filter_map(|p| mtime_ms(p))
    .fold(0.0, f64::max)
}

/// Some worker prints while its coordination files have gone stale.
fn looks_stuck(rt: &HarnessRuntime, window_ms: f64) -> bool {
    let reg = rt.hive.registry();
    let now = now_ms() as f64;
    reg.agents.iter().any(|(id, a)| {
        if a.archived == Some(true)
            || a.is_po == Some(true)
            || reg.god_id.as_deref() == Some(id.as_str())
        {
            return false;
        }
        let Some(pty) = pty_for_agent(rt, id) else {
            return false;
        };
        let idle = PTY.idle_for(&pty).map_or(f64::INFINITY, |i| i as f64);
        idle < 15_000.0 && now - last_coordination_at(rt, id) > window_ms
    })
}

/// Bounded digest for god — paths + counts, never full files.
fn build_heartbeat_digest(rt: &HarnessRuntime, quiet_ms: f64, actionable: usize) -> String {
    let reg = rt.hive.registry();
    let active: Vec<_> = reg
        .agents
        .iter()
        .filter(|(id, a)| {
            a.archived != Some(true)
                && a.is_po != Some(true)
                && reg.god_id.as_deref() != Some(id.as_str())
        })
        .collect();
    let names = active
        .iter()
        .map(|(_, a)| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let names = if names.is_empty() {
        "—".to_string()
    } else {
        names
    };
    let board = rt.hive.board();
    let board_head = board.split('\n').take(10).collect::<Vec<_>>().join("\n");
    let board_head = board_head.trim();
    let log = rt
        .hive
        .log_tail(8)
        .iter()
        .map(|e| e.to_string())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let with_inbox: Vec<&str> = active
        .iter()
        .filter(|(id, _)| !rt.hive.inbox(id).is_empty())
        .map(|(_, a)| a.name.as_str())
        .collect();
    let header = if actionable > 0 {
        format!(
            "Floor heartbeat — {actionable} actionable inbox message(s) awaiting you (worker/human mail). Drain your inbox NOW and act on them."
        )
    } else {
        format!(
            "Floor heartbeat — quiet ~{}m.",
            (quiet_ms / 60_000.0).round()
        )
    };
    [
        header,
        format!("Active agents ({}): {names}.", active.len()),
        if with_inbox.is_empty() {
            "No undrained inboxes.".into()
        } else {
            format!("Undrained inbox: {}.", with_inbox.join(", "))
        },
        String::new(),
        "Board (head):".into(),
        if board_head.is_empty() { "(empty)".into() } else { board_head.to_string() },
        String::new(),
        "Recent log:".into(),
        if log.is_empty() { "(none)".into() } else { log },
        String::new(),
        "Re-engage anyone stalled or blocked and keep the board accurate — or rest if the work is genuinely done.".into(),
    ]
    .join("\n")
}

/// The scheduler's own senders: never a reason to wake god.
const SYSTEM_SENDERS: [&str; 4] = ["heartbeat", "scheduler", "breaker", "system"];

fn god_actionable_inbox_count(rt: &HarnessRuntime) -> usize {
    let Some(god) = rt.hive.registry().god_id else {
        return 0;
    };
    let senders: HashSet<&str> = SYSTEM_SENDERS.into_iter().collect();
    rt.hive
        .inbox(&god)
        .iter()
        .filter(|m| !senders.contains(m.from.as_str()))
        .count()
}

fn reengage_god(rt: &HarnessRuntime, digest: &str) {
    if !rt.hive.enabled() {
        return;
    }
    if let Err(e) = rt.hive.send(
        &json!({ "to": "god", "act": "request", "subject": "Heartbeat", "body": digest }),
        "heartbeat",
    ) {
        log::error!("[heartbeat] {e}");
    }
}

/// A native toast, gated on the notifications setting.
pub fn native_toast(title: &str, body: &str) {
    if read_config().notifications == Some(true) {
        crate::platform::notify(title, body);
    }
}

/// The next heartbeat delay: back off after a re-engage, tighten on a wedged agent.
pub fn next_heartbeat_ms(base: f64, reengaged: bool, stuck: bool) -> f64 {
    if reengaged {
        (base * 2.5).round()
    } else if stuck {
        (base / 4.0).round().max(30_000.0)
    } else {
        base
    }
}

fn heartbeat_beat(id: &str, base: f64, quiet: f64) -> f64 {
    let mut reengaged = false;
    let mut stuck = false;
    let all: Vec<Arc<Hive>> = HARNESSES.all();
    for h in &all {
        let actionable = god_actionable_inbox_count(&h.rt);
        if is_floor_quiet(&h.rt, quiet) || actionable > 0 {
            reengage_god(&h.rt, &build_heartbeat_digest(&h.rt, quiet, actionable));
            reengaged = true;
        } else if looks_stuck(&h.rt, quiet) {
            stuck = true;
        }
    }
    stamp_mission(id);
    emit_missions_updated();
    next_heartbeat_ms(base, reengaged, stuck)
}

/// Arm the heartbeat with an adaptive, self-rescheduling cadence.
fn arm_heartbeat(m: ScheduledMission) -> tokio::task::JoinHandle<()> {
    let base = m.interval_ms;
    let quiet = m.quiet_threshold_ms.unwrap_or(300_000.0);
    let remaining = (base - (now_ms() as f64 - m.last_fired_at.unwrap_or(0.0))).max(0.0);
    spawn_task(async move {
        sleep_ms(remaining).await;
        loop {
            let id = m.id.clone();
            let next = tokio::task::spawn_blocking(move || heartbeat_beat(&id, base, quiet))
                .await
                .unwrap_or(base);
            sleep_ms(next).await;
        }
    })
}

// ─── IPC ─────────────────────────────────────────────────────────────────────

/// `missions:save`: merge by id, keeping the newer `lastFiredAt` (the renderer's copy
/// is stale; the scheduler owns the stamp).
pub fn merge_missions(incoming: &Value, persisted: &[ScheduledMission]) -> Vec<Value> {
    let by_id: HashMap<&str, f64> = persisted
        .iter()
        .map(|m| (m.id.as_str(), m.last_fired_at.unwrap_or(0.0)))
        .collect();
    incoming
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|mut m| {
            let id = m
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mine = m.get("lastFiredAt").and_then(Value::as_f64).unwrap_or(0.0);
            let last = mine.max(by_id.get(id.as_str()).copied().unwrap_or(0.0));
            if let Some(o) = m.as_object_mut() {
                if last > 0.0 {
                    o.insert("lastFiredAt".into(), json!(last));
                } else {
                    o.remove("lastFiredAt");
                }
            }
            m
        })
        .collect()
}

/// Clamp one half of the context trigger (the renderer is not trusted with arming maths).
pub fn sanitize_context_rule(patch: Option<&Value>, current: &ContextRule) -> ContextRule {
    let p = patch.filter(|p| p.is_object());
    let get = |k: &str| p.and_then(|p| p.get(k));
    let num = |k: &str, fallback: f64, min: f64, max: f64| {
        get(k)
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
            .map_or(fallback, |n| n.clamp(min, max))
    };
    ContextRule {
        enabled: get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(current.enabled),
        every_ms: num("everyMs", current.every_ms, 60_000.0, 86_400_000.0),
        min_context_pct: num("minContextPct", current.min_context_pct, 0.0, 100.0),
        min_context_pct_large_window: num(
            "minContextPctLargeWindow",
            current.min_context_pct_large_window,
            0.0,
            100.0,
        ),
        message: get("message")
            .and_then(Value::as_str)
            .map_or_else(|| current.message.clone(), str::to_string),
    }
}

pub async fn handle(channel: &str, args: &[Value]) -> Option<IpcResult> {
    Some(match channel {
        "missions:list" => to_ipc(missions()),
        "missions:save" => {
            let merged = merge_missions(arg(args, 0), &missions());
            if let Err(e) = write_patch(json!({ "missions": merged })) {
                return Some(Err(e));
            }
            sync_missions();
            Ok(json!({ "ok": true }))
        }
        "triggers:getContext" => to_ipc(context_trigger()),
        "triggers:setContext" => {
            let current = context_trigger();
            let p = arg(args, 0);
            let next = ContextTriggerConfig {
                compact: sanitize_context_rule(p.get("compact"), &current.compact),
                clear: sanitize_context_rule(p.get("clear"), &current.clear),
            };
            if let Err(e) = write_patch(json!({ "contextTrigger": next })) {
                return Some(Err(e));
            }
            // The timers ARE the setting.
            sync_context_triggers();
            to_ipc(next)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_keeps_newer_last_fired() {
        let persisted = vec![
            ScheduledMission {
                id: "a".into(),
                last_fired_at: Some(500.0),
                ..Default::default()
            },
            ScheduledMission {
                id: "b".into(),
                ..Default::default()
            },
        ];
        let incoming = json!([
            { "id": "a", "lastFiredAt": 100, "label": "x" },
            { "id": "b" },
            { "id": "c", "lastFiredAt": 900 }
        ]);
        let out = merge_missions(&incoming, &persisted);
        assert_eq!(out[0]["lastFiredAt"], json!(500.0));
        assert_eq!(out[0]["label"], json!("x"));
        assert!(out[1].get("lastFiredAt").is_none());
        assert_eq!(out[2]["lastFiredAt"], json!(900.0));
        assert!(merge_missions(&json!(null), &persisted).is_empty());
    }

    #[test]
    fn context_rule_is_clamped() {
        let cur = default_context_trigger().compact;
        let r = sanitize_context_rule(
            Some(&json!({ "everyMs": 5, "minContextPct": 150, "enabled": "yes", "message": "m" })),
            &cur,
        );
        assert_eq!(r.every_ms, 60_000.0);
        assert_eq!(r.min_context_pct, 100.0);
        assert_eq!(r.enabled, cur.enabled);
        assert_eq!(r.message, "m");
        assert_eq!(
            r.min_context_pct_large_window,
            cur.min_context_pct_large_window
        );
        assert_eq!(sanitize_context_rule(None, &cur), cur);
        let r = sanitize_context_rule(Some(&json!({ "everyMs": 1e12 })), &cur);
        assert_eq!(r.every_ms, 86_400_000.0);
    }

    #[test]
    fn heartbeat_cadence() {
        assert_eq!(next_heartbeat_ms(600_000.0, true, true), 1_500_000.0);
        assert_eq!(next_heartbeat_ms(600_000.0, false, true), 150_000.0);
        assert_eq!(next_heartbeat_ms(60_000.0, false, true), 30_000.0);
        assert_eq!(next_heartbeat_ms(60_000.0, false, false), 60_000.0);
    }
}
