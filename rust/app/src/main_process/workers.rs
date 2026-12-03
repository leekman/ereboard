//! God-triggered ephemeral workers (`HIVE_ROOT/spawn-requests/*.json` → isolated worker
//! → done-scan / idle reap → gated teardown → GC of preserved worktrees), `workers:*`,
//! and each hive's always-on beats: fleet snapshot, worker inbox-wake watchdog, hook
//! socket health.

use super::pty_ipc::{AgentSpawnOptions, spawn_agent_core};
use super::runtime::{
    Hive, inform_god, pty_for_agent, remove_worker_scratch, spawn_task, teardown_pty,
};
use super::state::{PTY, PTY_HIVE, app, floor_alive, floor_label, runtime_ready};
use super::{blocking, to_ipc};
use crate::config::read_config;
use crate::harness_runtime::{HarnessRuntime, WorkerRec};
use crate::ipc::{Ctx, IpcResult, arg};
use crate::path_util;
use crate::pty::SpawnOptions;
use crate::worker_launch::{WorkerLaunchOpts, build_worker_launch};
use crate::worker_wake::{WORKER_WAKE_REPORT_MS, WorkerWakeFacts, now_ms};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Polling cadence — matches the hive router.
const WORKER_TICK_MS: u64 = 1500;
/// Throttle of the GC sweep.
const GC_SWEEP_MS: i64 = 60_000;
/// Cadence of the worker inbox-wake watchdog (#151).
const WORKER_WAKE_POLL_MS: u64 = 15_000;
/// How often the beat verifies the hook socket (#277).
const HOOK_HEALTH_MS: u64 = 15_000;
const FLEET_MS: u64 = 8_000;

fn spawn_requests_dir(rt: &HarnessRuntime) -> Option<String> {
    Some(path_util::join(&[&rt.hive.root()?, "spawn-requests"]))
}

/// Move a processed request out of the queue (delete it as a last resort).
fn archive_request(rt: &HarnessRuntime, file: &str, sub: &str) {
    let moved = spawn_requests_dir(rt)
        .ok_or_else(|| "no hive root".to_string())
        .and_then(|q| {
            let dir = path_util::join(&[&q, sub]);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            std::fs::rename(file, path_util::join(&[&dir, &path_util::basename(file)]))
                .map_err(|e| e.to_string())
        });
    if let Err(e) = moved {
        let _ = std::fs::remove_file(file);
        log::error!("[worker] archiveRequest failed: {e}");
    }
}

fn parse_js_date(s: &str) -> Option<f64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp_millis() as f64)
}

fn mtime_ms(p: &Path) -> Option<f64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(m.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as f64)
}

/// When the worker posted its terminal `act:"done"` (newest one authored AFTER it
/// spawned), scanning its outbox and outbox/.sent. `None` when it has not.
pub fn worker_done_at(root: &str, worker_id: &str, spawned_at: i64) -> Option<i64> {
    let base = Path::new(root)
        .join("agents")
        .join(worker_id)
        .join("outbox");
    let mut done: Option<f64> = None;
    for dir in [base.clone(), base.join(".sent")] {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".json") {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if msg.get("act").and_then(Value::as_str) != Some("done") {
                continue;
            }
            let ts = msg
                .get("created_at")
                .and_then(Value::as_str)
                .and_then(parse_js_date)
                .or_else(|| mtime_ms(&e.path()));
            if let Some(ts) = ts
                && ts > spawned_at as f64
                && done.is_none_or(|d| ts > d)
            {
                done = Some(ts);
            }
        }
    }
    done.map(|d| d as i64)
}

/// The floor of `rt` that owns a god-hired worker: the one whose repo contains the
/// worker's cwd, else the hive's first floor.
fn worker_owner_floor(home: &str, cwd: &str) -> Option<u32> {
    let floors: Vec<u32> = super::state::HARNESSES
        .floors_of(home)
        .into_iter()
        .filter(|f| floor_alive(*f))
        .collect();
    let real = |p: &str| {
        std::fs::canonicalize(p)
            .map(|c| c.to_string_lossy().into_owned())
            .unwrap_or_else(|_| path_util::resolve(&[p]))
    };
    let target = real(cwd);
    let sep = std::path::MAIN_SEPARATOR.to_string();
    for f in &floors {
        let Some(repo) = super::state::STATE.lock().floors.repo_of(*f) else {
            continue;
        };
        let root = real(&repo);
        if target == root || target.starts_with(&(root + &sep)) {
            return Some(*f);
        }
    }
    floors.first().copied()
}

/// Spin up one ephemeral worker from a spawn-request.
async fn process_spawn_request(h: &Arc<Hive>, file: String) {
    let rt = &h.rt;
    let fname = path_util::basename(&file);
    let raw: Value = match std::fs::read_to_string(&file)
        .map_err(|e| e.to_string())
        .and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
    {
        Ok(v) => v,
        Err(e) => {
            log::error!("[worker] unparseable spawn-request: {file} {e}");
            inform_god(
                rt,
                "[worker spawn rejected] unparseable request",
                &format!("Could not parse spawn-request {fname} — {e}"),
            );
            archive_request(rt, &file, ".failed");
            return;
        }
    };
    let fail = |reason: &str| {
        inform_god(
            rt,
            &format!("[worker spawn rejected] {reason}"),
            &format!("Spawn-request {fname} rejected: {reason}."),
        );
        archive_request(rt, &file, ".failed");
    };
    let s = |k: &str| {
        raw.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let Some(objective) = s("objective") else {
        return fail("missing \"objective\"");
    };
    let req_id = super::pty_ipc::worktree_segment(&s("id").unwrap_or_else(|| {
        regex::Regex::new(r"(?i)\.json$")
            .map(|re| re.replace(&fname, "").into_owned())
            .unwrap_or(fname.clone())
    }));
    let worker_id = format!("worker-{req_id}");
    let pty_id = shared_core::port::pty_id_for(rt.key.clone(), worker_id.clone())
        .unwrap_or_else(|_| format!("pty-{}-{worker_id}", rt.key));
    if rt.live_workers.lock().contains_key(&worker_id) {
        return fail(&format!("worker \"{worker_id}\" already running"));
    }
    let cwd = s("cwd")
        .map(|c| crate::fs::expand_tilde(&c))
        .unwrap_or_default();
    if cwd.is_empty() || !Path::new(&cwd).exists() {
        return fail(&format!(
            "\"cwd\" missing or not found ({})",
            if cwd.is_empty() { "unset" } else { &cwd }
        ));
    }
    let cfg = read_config();
    let launch = build_worker_launch(WorkerLaunchOpts {
        request_command: raw.get("command").cloned(),
        request_provider: raw.get("provider").cloned(),
        request_model: raw.get("model").cloned(),
        default_command: Some(cfg.default_command.clone()),
        auto_mode: cfg.auto_mode,
    });
    let bin = launch.bin.clone();
    if !crate::shell_env::is_safe_command_name(&bin) && !Path::new(&bin).is_absolute() {
        return fail(&format!(
            "refusing spawn: engine command \"{bin}\" is not a plain command name or an absolute path"
        ));
    }
    if !PTY.is_command_available(&bin) {
        return fail(&format!("engine CLI \"{bin}\" is not installed"));
    }
    let isolate = raw.get("isolate").and_then(Value::as_bool) != Some(false);
    let c2 = cwd.clone();
    let base_branch = blocking(move || crate::git::get_branch(&c2).ok().and_then(|b| b.current))
        .await
        .flatten()
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "main".into());
    let name = s("name")
        .unwrap_or_else(|| format!("Worker {}", req_id.chars().take(12).collect::<String>()));
    let provider = raw.get("provider").filter(|p| p.is_string()).cloned();
    let mut meta = json!({ "id": worker_id, "name": name, "role": "worker", "cwd": cwd });
    if let Some(p) = &provider {
        meta["provider"] = p.clone();
    }
    let opts = AgentSpawnOptions {
        base: SpawnOptions {
            id: pty_id.clone(),
            cwd: cwd.clone(),
            command: bin.clone(),
            cols: Some(120),
            rows: Some(32),
            args: Some(launch.args.clone()),
            ..SpawnOptions::default()
        },
        hive: Some(meta),
        isolate: Some(isolate),
        provider: provider.clone(),
        ..AgentSpawnOptions::default()
    };
    let owner = worker_owner_floor(&rt.home, &cwd);
    let res = spawn_agent_core(opts, owner, rt).await;
    if res.get("ok").and_then(Value::as_bool) != Some(true) {
        let e = res
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        return fail(&format!("spawn failed — {e}"));
    }
    // A main-initiated spawn: card it on its owning floor (and its roster).
    if let (Some(f), Some(app)) = (owner.filter(|f| floor_alive(*f)), app()) {
        let mut card = json!({
            "id": worker_id,
            "ptyId": pty_id,
            "name": name,
            "provider": provider.clone().unwrap_or(json!("claude")),
            "cwd": res.get("cwd").or(res.get("worktreePath")).cloned().unwrap_or(json!(cwd)),
            "command": launch.command,
            "role": "worker",
            "ephemeral": true,
        });
        if let Some(wt) = res.get("worktreePath") {
            card["worktreePath"] = wt.clone();
        }
        if let Some(a) = raw.get("accent").filter(|a| a.is_string()) {
            card["accent"] = a.clone();
        }
        crate::events::emit_to(&app, &floor_label(f), "hive:agentSpawned", card);
    }
    rt.live_workers.lock().insert(
        worker_id.clone(),
        WorkerRec {
            worker_id: worker_id.clone(),
            pty_id,
            req_id: req_id.clone(),
            name: Some(name.clone()),
            base_branch: base_branch.clone(),
            spawned_at: now_ms(),
            releasing: None,
        },
    );
    let prefix = "[AUTONOMOUS WORKER TASK — no interactive human is watching. Work autonomously; do not ask interactive questions.] The task starts now: ";
    let suffix = "\n\n[CAPABILITIES] Before you start, consult your capability catalog — run the `/capabilities` skill (or read `$AGENT_DIR/.claude/skills/capabilities/SKILL.md`). It lists your temporal date-range skills (`/today`, `/last30Days`, `/lastQuarter`, …) and the other capabilities available to you. For any time-scoped work, resolve the dates with those skills instead of computing them by hand.\n\n[WORKER COMPLETION] When finished, signal done by sending ONE outbox message to god with \"act\":\"done\" and a short result summary — that releases this ephemeral worker (terminal closed; your branch is handed to god). Do NOT push to any remote; god is the sole integrator.";
    if let Err(e) = rt.hive.send(
        &json!({
            "to": worker_id,
            "conversation": format!("worker-{req_id}"),
            "act": "request",
            "subject": name,
            "body": format!("{prefix}{objective}{suffix}"),
        }),
        "god",
    ) {
        log::error!("[worker] dispatch send failed: {e}");
    }
    log::info!("[worker] spawned {worker_id} (cwd={cwd}, base={base_branch})");
    archive_request(rt, &file, ".done");
}

/// Reclaim preserved worker worktrees whose work is integrated (or already gone).
async fn gc_preserved_worktrees(h: &Arc<Hive>) {
    let rt = &h.rt;
    if rt.preserved_worktrees.lock().is_empty() || h.ext.gc_running.swap(true, Ordering::SeqCst) {
        return;
    }
    let entries: Vec<_> = rt
        .preserved_worktrees
        .lock()
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (key, e) in entries {
        if rt.live_workers.lock().contains_key(&e.worker_id) {
            continue;
        }
        if !Path::new(&e.wt_path).exists() {
            remove_worker_scratch(rt, &e.worker_id);
            rt.preserved_worktrees.lock().remove(&key);
            log::info!(
                "[worker gc] {}: worktree already gone — reclaimed scratch",
                e.worker_id
            );
            continue;
        }
        let e2 = e.clone();
        let verdict = blocking(move || {
            if let crate::worktree_deps::DepUnlink::Err { error, .. } =
                crate::worktree_deps::unlink_worktree_deps(
                    &e2.orig_cwd,
                    &e2.wt_path,
                    e2.subdir.as_deref(),
                )
            {
                return Err(format!("dependency unlink failed (keeping): {error}"));
            }
            let safe = crate::git::worktree_is_gc_safe(&e2.wt_path, &e2.base_branch);
            if !safe.gc {
                return Ok(None);
            }
            let r = crate::git::remove_worktree(&e2.orig_cwd, &e2.wt_path);
            if !r.ok {
                return Err(format!(
                    "removeWorktree failed (keeping {}): {:?}",
                    e2.worker_id, r.error
                ));
            }
            Ok(Some(safe.detail))
        })
        .await;
        match verdict {
            Some(Ok(Some(detail))) => {
                remove_worker_scratch(rt, &e.worker_id);
                rt.preserved_worktrees.lock().remove(&key);
                log::info!("[worker gc] reclaimed {} ({detail})", e.worker_id);
                inform_god(
                    rt,
                    &format!("[worker worktree reclaimed] {}", e.worker_id),
                    &format!(
                        "The preserved worktree for {} is now integrated ({detail}), so it and its scratch dir were garbage-collected.\nWorktree: {}",
                        e.worker_id, e.wt_path
                    ),
                );
            }
            Some(Ok(None)) => {}
            Some(Err(msg)) => log::error!("[worker gc] {msg}"),
            None => log::error!("[worker gc] gc-safe check panicked (keeping)"),
        }
    }
    h.ext.gc_running.store(false, Ordering::SeqCst);
}

/// One line per unanswered message, agent-written text kept on one line.
pub fn unanswered_lines(list: &[crate::hive::UnansweredMessage]) -> Vec<String> {
    static NL: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"[\r\n]+").expect("regex"));
    let one = |s: &str| NL.replace_all(s, " ").into_owned();
    list.iter()
        .map(|m| {
            format!(
                "- {} {} from {}: \"{}\"",
                m.act,
                one(&m.id),
                one(&m.from),
                one(&m.subject)
            )
        })
        .collect()
}

/// Release a worker: kill its PTY and run the shared teardown explicitly.
fn release_worker(rt: &Arc<HarnessRuntime>, pty_id: &str) {
    let _ = PTY.kill(pty_id);
    teardown_pty(rt, pty_id, false);
}

/// One controller tick: finish/reap live workers, take new requests up to the cap,
/// then (throttled) GC preserved worktrees.
async fn ephemeral_worker_tick(h: &Arc<Hive>) {
    if h.ext.tick_running.swap(true, Ordering::SeqCst) {
        return;
    }
    let rt = &h.rt;
    let cfg = read_config();
    let max_workers = cfg.max_concurrent_workers.unwrap_or(4.0).max(1.0) as usize;
    let idle_timeout_ms =
        (cfg.worker_idle_timeout_minutes.unwrap_or(20.0).max(1.0) * 60_000.0) as i64;
    let root = rt.hive.root();

    // (1) Finish or reap.
    let workers: Vec<WorkerRec> = rt.live_workers.lock().values().cloned().collect();
    for rec in workers {
        if rec.releasing == Some(true) {
            continue;
        }
        let done = root
            .as_deref()
            .and_then(|r| worker_done_at(r, &rec.worker_id, rec.spawned_at));
        let mark = || {
            if let Some(r) = rt.live_workers.lock().get_mut(&rec.worker_id) {
                r.releasing = Some(true);
            }
        };
        if let Some(done_at) = done {
            mark();
            log::info!("[worker] {} signaled done — releasing", rec.worker_id);
            let settled = rt.hive.settle_inbox(&rec.worker_id, Some(done_at as f64));
            if settled.moved > 0 {
                log::info!(
                    "[worker] {}: filed {} unread inbox message(s) under inbox/.done",
                    rec.worker_id,
                    settled.moved
                );
            }
            if settled.kept > 0 {
                log::info!(
                    "[worker] {}: left {} message(s) that arrived after its done signal pending",
                    rec.worker_id,
                    settled.kept
                );
            }
            let own = format!("worker-{}", rec.req_id);
            let unanswered: Vec<_> = settled
                .unanswered
                .into_iter()
                .filter(|m| m.conversation != own)
                .collect();
            if !unanswered.is_empty() {
                inform_god(
                    rt,
                    &format!("[worker released — mail filed unread] {}", rec.worker_id),
                    &format!(
                        "Worker {} signaled done and was released. These messages were still unread in its inbox and were filed under inbox/.done without an answer:\n{}\nIf one of them is not the order it just completed, nobody is working on it — resend it to another agent or re-hire the worker.",
                        rec.worker_id,
                        unanswered_lines(&unanswered).join("\n")
                    ),
                );
            }
            release_worker(rt, &rec.pty_id);
            continue;
        }
        let Some(idle) = PTY.idle_for(&rec.pty_id) else {
            continue;
        };
        if idle > idle_timeout_ms {
            mark();
            let mins = (idle as f64 / 60_000.0).round();
            log::warn!("[worker] reaping idle {} ({mins}min idle)", rec.worker_id);
            inform_god(
                rt,
                &format!("[worker reaped — idle] {}", rec.worker_id),
                &format!(
                    "Worker {} produced no output for {mins} min (> the {} min cap) and never signaled done, so it was reaped. Any committed work on its branch is preserved for you.",
                    rec.worker_id,
                    (idle_timeout_ms as f64 / 60_000.0).round()
                ),
            );
            release_worker(rt, &rec.pty_id);
        }
    }

    // (2) New requests — only when the operator lets the orchestrator spawn.
    let dir = if read_config().orchestrator_may_spawn {
        spawn_requests_dir(rt)
    } else {
        None
    };
    if let Some(dir) = dir.filter(|d| Path::new(d).exists()) {
        let mut files: Vec<String> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|f| f.ends_with(".json"))
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        for f in files {
            if rt.live_workers.lock().len() >= max_workers {
                break;
            }
            process_spawn_request(h, path_util::join(&[&dir, &f])).await;
        }
    }

    // (3) GC, throttled.
    let now = now_ms();
    if !rt.preserved_worktrees.lock().is_empty()
        && now - h.ext.last_gc_sweep_at.load(Ordering::SeqCst) >= GC_SWEEP_MS
    {
        h.ext.last_gc_sweep_at.store(now, Ordering::SeqCst);
        gc_preserved_worktrees(h).await;
    }
    h.ext.tick_running.store(false, Ordering::SeqCst);
}

/// An interval task registered on the runtime (its stop aborts it).
fn add_interval(
    h: &Arc<Hive>,
    every: Duration,
    f: impl Fn(Arc<Hive>) + Send + Sync + 'static,
) -> Option<crate::harness_runtime::TimerId> {
    let weak = Arc::downgrade(h);
    let task = spawn_task(async move {
        let mut t = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            t.tick().await;
            let Some(h) = weak.upgrade() else { break };
            f(h);
        }
    });
    h.rt.add_timer(task.abort_handle())
}

/// Poll this hive's spawn-requests queue.
pub fn start_worker_watcher(h: &Arc<Hive>) {
    if !h.rt.hive.enabled() {
        return;
    }
    if let Some(dir) = spawn_requests_dir(&h.rt) {
        let _ = std::fs::create_dir_all(dir);
    }
    add_interval(h, Duration::from_millis(WORKER_TICK_MS), |h| {
        spawn_task(async move { ephemeral_worker_tick(&h).await });
    });
}

/// Build + write the live fleet snapshot the orchestrator reads (`<hive>/fleet.json`).
pub fn write_fleet_snapshot(rt: &HarnessRuntime) {
    if !rt.hive.enabled() {
        return;
    }
    let reg = rt.hive.registry();
    let now = now_ms();
    let agents: Vec<Value> = reg
        .agents
        .iter()
        .filter(|(_, a)| a.archived != Some(true) && a.is_po != Some(true))
        .map(|(id, a)| {
            let last = pty_for_agent(rt, id)
                .and_then(|p| PTY.last_output_at(&p))
                .unwrap_or(0);
            let is_god = a.is_god == Some(true);
            json!({
                "id": id,
                "name": a.name,
                "role": a.role.clone().unwrap_or_else(|| if is_god { "orchestrator".into() } else { "agent".into() }),
                "cwd": a.cwd,
                "isGod": is_god,
                "lastActiveSecAgo": if last > 0 { json!(((now - last) as f64 / 1000.0).round() as i64) } else { Value::Null },
                "inboxBacklog": rt.hive.inbox_backlog(id),
                "onHold": a.on_hold == Some(true),
            })
        })
        .collect();
    let mut snap = json!({ "ts": now, "agents": agents, "hooks": rt.hook_server.health() });
    snap = crate::js_value::strip_undefined(snap);
    rt.hive.write_fleet_snapshot(&snap);
}

/// Type the inbox nudge into one worker's PTY: text first, Enter a tick later.
fn nudge_worker(rt: &HarnessRuntime, pty_id: &str, ids: Vec<String>) {
    if PTY_HIVE.lock().get(pty_id) != Some(&rt.home) {
        return;
    }
    let text = shared_core::port::inbox_nudge_text(ids).unwrap_or_default();
    let wrote = PTY.write(pty_id, &text);
    if !wrote.ok {
        log::warn!("[worker-wake] write failed for {pty_id}: {:?}", wrote.error);
        return;
    }
    let pty_id = pty_id.to_string();
    spawn_task(async move {
        tokio::time::sleep(Duration::from_millis(140)).await;
        let r = PTY.write(&pty_id, "\r");
        if !r.ok {
            log::warn!("[worker-wake] submit failed for {pty_id}: {:?}", r.error);
        }
    });
}

/// The renderer-independent inbox-wake beat (#151).
pub fn run_worker_wake_beat(rt: &HarnessRuntime) {
    if !rt.hive.enabled() {
        return;
    }
    let reg = rt.hive.registry();
    let Some(god) = reg.god_id.clone() else {
        return;
    };
    let now = now_ms();
    let mut facts: Vec<WorkerWakeFacts> = vec![];
    for (agent_id, a) in &reg.agents {
        if *agent_id == god || a.archived == Some(true) {
            continue;
        }
        let Some(pty_id) = pty_for_agent(rt, agent_id) else {
            continue;
        };
        let snap = rt.control.snapshot(agent_id);
        let mail = rt.hive.inbox(agent_id);
        let oldest = mail
            .iter()
            .filter_map(|m| parse_js_date(&m.created_at))
            .map(|t| t as i64)
            .min()
            .unwrap_or(0);
        facts.push(WorkerWakeFacts {
            agent_id: agent_id.clone(),
            is_god: false,
            last_output_at: PTY.last_output_at(&pty_id).unwrap_or(0),
            pty_id: Some(pty_id),
            inbox_ids: mail
                .iter()
                .map(|m| m.id.clone())
                .filter(|i| !i.is_empty())
                .collect(),
            auto_delivery_paused: snap.auto_delivery_paused,
            paused: snap.paused,
            halted: snap.halted,
            last_activity_at: None,
            oldest_mail_at: Some(oldest),
        });
    }
    let nudged = rt.worker_wake.lock().decide(&facts, now);
    for agent_id in &nudged {
        let Some(pty_id) = pty_for_agent(rt, agent_id) else {
            continue;
        };
        let ids: Vec<String> = rt
            .hive
            .inbox(agent_id)
            .into_iter()
            .map(|m| m.id)
            .filter(|i| !i.is_empty())
            .collect();
        if ids.is_empty() {
            log::info!("[worker-wake] {agent_id} drained before delivery, skipping");
            continue;
        }
        log::info!(
            "[worker-wake] nudging {agent_id} on {pty_id} ({} pending)",
            ids.len()
        );
        nudge_worker(rt, &pty_id, ids);
    }
    for f in &facts {
        if nudged.contains(&f.agent_id) || f.inbox_ids.is_empty() {
            continue;
        }
        let oldest = f.oldest_mail_at.unwrap_or(0);
        let mail_age = if oldest > 0 { now - oldest } else { 0 };
        if mail_age < WORKER_WAKE_REPORT_MS {
            continue;
        }
        let mut wake = rt.worker_wake.lock();
        if !wake.should_report_hold(&f.agent_id, now) {
            continue;
        }
        let hold = wake
            .explain(f, now)
            .and_then(|h| serde_json::to_value(h).ok())
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "none".into());
        let quiet = if f.last_output_at > 0 {
            format!("{}s", ((now - f.last_output_at) as f64 / 1000.0).round())
        } else {
            "never".into()
        };
        let active_at = f
            .last_activity_at
            .unwrap_or(0)
            .max(wake.turn_hook_at(&f.agent_id));
        let active = if active_at > 0 {
            format!("{}s ago", ((now - active_at) as f64 / 1000.0).round())
        } else {
            "never".into()
        };
        log::warn!(
            "[worker-wake] holding {}: {hold} (mail pending {}s, pty quiet {quiet}, last activity {active})",
            f.agent_id,
            (mail_age as f64 / 1000.0).round()
        );
    }
}

/// (Re)arm one hive's always-on beats: fleet snapshot, worker inbox-wake, hook health.
pub fn arm_runtime_beats(h: &Arc<Hive>) {
    let prev: Vec<_> = std::mem::take(&mut *h.ext.beats.lock());
    for t in prev {
        h.rt.clear_timer(t);
    }
    write_fleet_snapshot(&h.rt);
    let mut beats = vec![];
    beats.extend(add_interval(h, Duration::from_millis(FLEET_MS), |h| {
        write_fleet_snapshot(&h.rt)
    }));
    beats.extend(add_interval(
        h,
        Duration::from_millis(WORKER_WAKE_POLL_MS),
        |h| run_worker_wake_beat(&h.rt),
    ));
    beats.extend(add_interval(
        h,
        Duration::from_millis(HOOK_HEALTH_MS),
        |h| {
            spawn_task(async move {
                let _ = h.rt.hook_server.ensure_listening().await;
            });
        },
    ));
    *h.ext.beats.lock() = beats;
    run_worker_wake_beat(&h.rt);
}

pub async fn handle(ctx: &Ctx, channel: &str, args: &[Value]) -> Option<IpcResult> {
    let floor = ctx.floor_id().unwrap_or(0);
    Some(match channel {
        "workers:list" => {
            let cfg = read_config();
            let h = runtime_ready(floor).await;
            let now = now_ms();
            let (live, preserved) = match &h {
                Some(h) => {
                    let live: Vec<Value> =
                        h.rt.live_workers
                            .lock()
                            .values()
                            .map(|r| {
                                let releasing = r.releasing == Some(true);
                                json!({
                                    "workerId": r.worker_id,
                                    "reqId": r.req_id,
                                    "name": r.name.clone().unwrap_or_else(|| r.worker_id.clone()),
                                    "baseBranch": r.base_branch,
                                    "spawnedAt": r.spawned_at,
                                    "ageMs": (now - r.spawned_at).max(0),
                                    "idleMs": PTY.idle_for(&r.pty_id),
                                    "releasing": releasing,
                                    "status": if releasing { "releasing" } else { "working" },
                                })
                            })
                            .collect();
                    let preserved: Vec<Value> =
                        h.rt.preserved_worktrees
                            .lock()
                            .values()
                            .map(|e| {
                                json!({
                                    "workerId": e.worker_id,
                                    "wtPath": e.wt_path,
                                    "baseBranch": e.base_branch,
                                    "preservedAt": e.preserved_at,
                                })
                            })
                            .collect();
                    (live, preserved)
                }
                None => (vec![], vec![]),
            };
            let max = cfg.max_concurrent_workers.unwrap_or(4.0).max(1.0);
            to_ipc(json!({ "live": live, "preserved": preserved, "maxWorkers": max as i64 }))
        }
        "workers:stop" => {
            let Some(worker_id) = arg(args, 0).as_str().filter(|s| !s.is_empty()) else {
                return Some(Ok(json!({ "ok": false, "error": "invalid worker id" })));
            };
            let Some(h) = runtime_ready(floor).await else {
                return Some(Ok(json!({ "ok": false, "error": "no hive" })));
            };
            let pty = {
                let mut lw = h.rt.live_workers.lock();
                match lw.get_mut(worker_id) {
                    None => {
                        return Some(Ok(json!({ "ok": false, "error": "no such live worker" })));
                    }
                    Some(r) if r.releasing == Some(true) => return Some(Ok(json!({ "ok": true }))),
                    Some(r) => {
                        r.releasing = Some(true);
                        r.pty_id.clone()
                    }
                }
            };
            log::info!("[worker] manual stop requested for {worker_id}");
            release_worker(&h.rt, &pty);
            Ok(json!({ "ok": true }))
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_msg(dir: &Path, name: &str, v: Value) {
        std::fs::create_dir_all(dir).expect("mkdir");
        std::fs::write(dir.join(name), v.to_string()).expect("write");
    }

    #[test]
    fn done_scan_ignores_stale_and_other_acts() {
        let d = tempfile::tempdir().expect("tempdir");
        let root = d.path();
        let out = root.join("agents/worker-a/outbox");
        write_msg(
            &out,
            "1.json",
            json!({ "act": "inform", "created_at": "2026-01-01T00:00:10Z" }),
        );
        write_msg(
            &out,
            "2.json",
            json!({ "act": "done", "created_at": "2026-01-01T00:00:00Z" }),
        );
        let r = root.to_string_lossy();
        let spawned = chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:05Z")
            .expect("date")
            .timestamp_millis();
        assert_eq!(worker_done_at(&r, "worker-a", spawned), None);
        write_msg(
            &out.join(".sent"),
            "3.json",
            json!({ "act": "done", "created_at": "2026-01-01T00:00:20Z" }),
        );
        write_msg(
            &out,
            "4.json",
            json!({ "act": "done", "created_at": "2026-01-01T00:00:15Z" }),
        );
        assert_eq!(
            worker_done_at(&r, "worker-a", spawned),
            Some(spawned + 15_000)
        );
        assert_eq!(worker_done_at(&r, "worker-b", spawned), None);
    }

    #[test]
    fn unanswered_on_one_line() {
        let m = crate::hive::UnansweredMessage {
            id: "m1".into(),
            act: crate::hive::MessageAct::Request,
            from: "god".into(),
            subject: "a\nb".into(),
            conversation: "c".into(),
        };
        assert_eq!(
            unanswered_lines(&[m]),
            vec!["- request m1 from god: \"a b\"".to_string()]
        );
    }
}
