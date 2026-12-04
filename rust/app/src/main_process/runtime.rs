//! The hive runtimes of `src/main/index.ts`: one [`HarnessRuntime`] per hive home, the
//! index-side wiring around it (PTY release on stop, closing time, arming), the PTY ↔
//! hive bookkeeping, the per-PTY lifecycle teardown and keep-awake.
//!
//! API (crate): [`Hive`] (the registry's runtime: a `HarnessRuntime` + [`HiveExt`]),
//! [`make_runtime`], [`arm_runtime`], [`ensure_app_services`], [`install_pty_hooks`],
//! [`runtime_for_pty`], [`runtime_for_home`], [`sender_pty_runtime`], [`is_current`],
//! [`floor_sinks`], [`teardown_pty`], [`inform_god`], [`pty_for_agent`],
//! [`worker_of_pty`], [`sync_keep_awake`], [`stop_all_runtimes_quietly`],
//! [`stop_runtimes_for_quit`], [`cancel_closing_times`], [`start_closing_time`].
//!
//! Keep-awake: Electron's `powerSaveBlocker` has no Tauri counterpart. On macOS the
//! blocker is a `caffeinate -i -w <our pid>` child (`-di` for `strongKeepalive`, the
//! `prevent-display-sleep` mode), killed when no agent PTY is left; `-w` makes it exit
//! with the app even on a crash. Other platforms hold no blocker.

use super::state::{HARNESSES, PTY, PTY_HIVE, STATE, app, floor_alive, floor_label, floor_sink};
use crate::closing_time::ClosingTimeController;
use crate::config::read_config;
use crate::git::remove_worktree;
use crate::harness_registry::RuntimeLike;
use crate::harness_runtime::{
    AppRuntimeInfo, HarnessRuntime, PreservedWorktree, RuntimeDeps, TimerId, WorkerRec,
};
use crate::hive::AgentExitInfo;
use crate::platform::SinkRef;
use crate::pty_teardown::{WorktreeFate, teardown_plan};
use crate::worktree_deps::{DepUnlink, unlink_worktree_deps};
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::Duration;

// ─── The registry's runtime ──────────────────────────────────────────────────

/// What `index.ts` kept in WeakMaps / WeakSets keyed by runtime.
#[derive(Default)]
pub struct HiveExt {
    /// `quietStops`: the stop kills PTYs wholesale (no archive, worktrees kept).
    pub quiet: AtomicBool,
    /// `armedRuntimes`.
    pub armed: AtomicBool,
    /// `closingTimes`.
    pub closing: OnceCell<Arc<ClosingTimeController>>,
    /// `closingTimeDone`.
    pub closing_done: AtomicBool,
    /// `runtimeBeats`: the always-on beat timers registered on the runtime.
    pub beats: Mutex<Vec<TimerId>>,
    /// `workerWatch`: tick re-entrancy guard and GC sweep throttle.
    pub tick_running: AtomicBool,
    pub gc_running: AtomicBool,
    pub last_gc_sweep_at: AtomicI64,
}

/// One running hive: the `HarnessRuntime` plus the index-side state attached to it.
pub struct Hive {
    pub rt: Arc<HarnessRuntime>,
    pub ext: Arc<HiveExt>,
}

impl std::ops::Deref for Hive {
    type Target = HarnessRuntime;
    fn deref(&self) -> &HarnessRuntime {
        &self.rt
    }
}

impl Hive {
    pub fn home(&self) -> &str {
        &self.rt.home
    }
}

impl RuntimeLike for Hive {
    fn home(&self) -> &str {
        &self.rt.home
    }
    fn start(&self) -> impl Future<Output = Result<(), String>> + Send {
        let rt = self.rt.clone();
        async move { rt.start().await }
    }
    fn stop(&self) -> impl Future<Output = Result<(), String>> + Send {
        let rt = self.rt.clone();
        async move { rt.stop().await }
    }
}

/// Live sinks of the floors bound to `home`.
pub fn floor_sinks(home: &str) -> Vec<SinkRef> {
    HARNESSES
        .floors_of(home)
        .into_iter()
        .filter(|id| floor_alive(*id))
        .filter_map(floor_sink)
        .collect()
}

/// Standing goal of an agent of the hive at `home`, from its rosters (the LAST match
/// wins: a migrated agent's current goal lives in its repo roster).
pub fn standing_goal_from_roster(home: &str, agent_id: &str) -> Option<String> {
    let mut goal: Option<Option<String>> = None;
    for entry in crate::roster::read_all_roster_agents(home) {
        let Some(o) = entry.as_object() else { continue };
        if o.get("id").and_then(Value::as_str) != Some(agent_id) {
            continue;
        }
        goal = Some(
            o.get("goal")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|g| !g.is_empty())
                .map(str::to_string),
        );
    }
    goal.flatten()
}

fn app_info() -> AppRuntimeInfo {
    let version = app()
        .map(|a| a.package_info().version.to_string())
        .unwrap_or_default();
    let app_path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_string_lossy().into_owned()));
    AppRuntimeInfo {
        version,
        packaged: crate::platform::is_packaged(),
        app_path,
    }
}

/// Absolute path of the user's `node` (login-shell PATH, then the usual install dirs),
/// resolved once; `None` when there is none, so hooks fall back to bare `node`.
fn node_exec_path() -> Option<String> {
    static NODE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NODE.get_or_init(|| {
        let p = crate::shell_env::resolve_command("node");
        std::path::Path::new(&p).is_absolute().then_some(p)
    })
    .clone()
}

/// The registry's factory: a fresh runtime, wired before it starts.
pub fn make_runtime(home: &str) -> Hive {
    let h = home.to_string();
    let rt = Arc::new(HarnessRuntime::new(
        home,
        RuntimeDeps {
            sinks: Arc::new(move || floor_sinks(&h)),
            get_config: Arc::new(read_config),
            standing_goal: Some(Arc::new(standing_goal_from_roster)),
            app_info: Some(Arc::new(app_info)),
        },
    ));
    // The hive's hook shims are `.cjs`: bake the user's node into `bin/hive-node`.
    // Without it a launcher left by an earlier build could survive and break every hook.
    rt.hive.set_node_exec_path(node_exec_path());
    let ext = Arc::new(HiveExt::default());
    wire_runtime(&rt, &ext);
    Hive { rt, ext }
}

/// Index-side wiring of a fresh runtime: PTY release on stop, the closing-time
/// controller fed by its router.
fn wire_runtime(rt: &Arc<HarnessRuntime>, ext: &Arc<HiveExt>) {
    let weak = Arc::downgrade(rt);
    let stop_ext = ext.clone();
    rt.on_stop(move || async move {
        if let Some(rt) = weak.upgrade() {
            release_runtime_ptys(&rt, &stop_ext);
        }
        Ok(())
    });
    let live_rt = Arc::downgrade(rt);
    let done_ext = Arc::downgrade(ext);
    let ct = ClosingTimeController::new(
        rt.hive.clone(),
        // Agents with a live PTY right now (ptyToAgent is pruned on every teardown).
        Arc::new(move || {
            let Some(rt) = live_rt.upgrade() else {
                return vec![];
            };
            let mut ids: Vec<String> = vec![];
            for a in rt.pty_to_agent.lock().values() {
                if !ids.contains(a) {
                    ids.push(a.clone());
                }
            }
            ids
        }),
        Arc::new(|| super::windows::live_web_contents().and_then(floor_sink)),
        Arc::new(move || {
            if let Some(ext) = done_ext.upgrade() {
                on_closing_time_concluded(&ext);
            }
        }),
        Some(rt.control.clone()),
    );
    let observer = Arc::downgrade(&ct);
    let _ = ext.closing.set(ct);
    rt.hive
        .set_routed_observer(Some(Arc::new(move |msg, targets| {
            if let Some(ct) = observer.upgrade() {
                ct.on_routed(msg, targets);
            }
        })));
}

/// Per-hive work started once a runtime is up (and registered): the startup orphan
/// archive, the ephemeral-worker watcher, the always-on beats.
pub fn arm_runtime(h: &Arc<Hive>) {
    if h.ext.armed.swap(true, Ordering::SeqCst) {
        return;
    }
    archive_orphaned_agents(&h.rt);
    super::workers::start_worker_watcher(h);
    super::workers::arm_runtime_beats(h);
}

static APP_SERVICES: AtomicBool = AtomicBool::new(false);

/// App-global services, started once the first hive starts: the mission and
/// context-trigger schedulers.
pub fn ensure_app_services() {
    if APP_SERVICES.swap(true, Ordering::SeqCst) {
        return;
    }
    super::schedule::ensure_default_missions();
    super::schedule::sync_missions();
    super::schedule::sync_context_triggers();
}

/// Startup migration (#57/#58): archive every `archived:false` agent with no live PTY
/// (stale carry-overs of a session that quit without archiving). God is never archived.
fn archive_orphaned_agents(rt: &Arc<HarnessRuntime>) {
    if !rt.hive.enabled() {
        return;
    }
    let reg = rt.hive.registry();
    for (id, a) in &reg.agents {
        if a.archived == Some(true) || reg.god_id.as_deref() == Some(id.as_str()) {
            continue;
        }
        if pty_for_agent(rt, id).is_some() {
            continue;
        }
        rt.hive.set_archived(id, true);
        log::info!("[migration] archived orphaned agent (no live PTY): {id}");
    }
}

// ─── PTY ↔ hive ──────────────────────────────────────────────────────────────

/// The runtime that spawned a PTY, or `None` once it is gone.
pub fn runtime_for_pty(pty_id: &str) -> Option<Arc<Hive>> {
    let home = PTY_HIVE.lock().get(pty_id).cloned()?;
    HARNESSES.by_home(&home)
}

/// The live runtime of a hive home.
pub fn runtime_for_home(home: &str) -> Option<Arc<Hive>> {
    HARNESSES.by_home(home)
}

/// `runtimeForHome(rt.home) === rt`: the runtime has not stopped meanwhile.
pub fn is_current(rt: &Arc<HarnessRuntime>) -> bool {
    HARNESSES
        .by_home(&rt.home)
        .is_some_and(|h| Arc::ptr_eq(&h.rt, rt))
}

/// The runtime owning PTY `id`, if it is the sending floor's hive.
pub fn sender_pty_runtime(floor_id: u32, id: &str) -> Option<Arc<Hive>> {
    let mine = HARNESSES.runtime_for(floor_id)?;
    let owner = runtime_for_pty(id)?;
    Arc::ptr_eq(&mine, &owner).then_some(mine)
}

/// PTY id owning a given agent id.
pub fn pty_for_agent(rt: &HarnessRuntime, agent_id: &str) -> Option<String> {
    rt.pty_to_agent
        .lock()
        .iter()
        .find(|(_, a)| a.as_str() == agent_id)
        .map(|(p, _)| p.clone())
}

/// The live ephemeral worker running on this PTY id.
pub fn worker_of_pty(rt: &HarnessRuntime, pty_id: &str) -> Option<WorkerRec> {
    rt.live_workers
        .lock()
        .values()
        .find(|r| r.pty_id == pty_id)
        .cloned()
}

/// Forget a PTY's hive record when it belongs to `home`.
pub fn forget_pty_hive(id: &str, home: &str) {
    let mut ph = PTY_HIVE.lock();
    if ph.get(id).map(String::as_str) == Some(home) {
        ph.remove(id);
    }
}

/// Spawn on the app's async runtime and keep the tokio handle (abortable).
pub fn spawn_task<F>(fut: F) -> tokio::task::JoinHandle<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    tauri::async_runtime::handle().inner().spawn(fut)
}

/// PTY routing and lifecycle hooks (module load of `index.ts`).
pub fn install_pty_hooks() {
    // A hive's god PTY is shared by the floors of THAT hive only.
    PTY.set_broadcast_sinks(Arc::new(|pty_id| {
        runtime_for_pty(pty_id)
            .map(|rt| floor_sinks(&rt.rt.home))
            .unwrap_or_default()
    }));
    PTY.set_exit_handler(Arc::new(on_pty_exit));
}

/// A natural PTY exit runs the same teardown as an explicit kill — except after a
/// clean missing-CLI install, which re-runs the same spawn in the same PTY.
fn on_pty_exit(id: &str, exit_code: Option<i32>, info: crate::pty::PtyExitInfo) {
    let rt = runtime_for_pty(id);
    if let Some(rt) = &rt {
        let dying = rt.pty_to_agent.lock().get(id).cloned();
        if let Some(agent) = dying {
            rt.hive.record_agent_exit(
                &agent,
                &AgentExitInfo {
                    exit_code: exit_code.map(i64::from),
                    signal: info.signal.map(i64::from),
                    tail: info.tail.clone(),
                    command: info.command.clone(),
                },
            );
        }
    }
    if let Some(pending) = super::pty_ipc::take_pending_relaunch(id)
        && exit_code == Some(0)
        && let Some(rt) = rt.clone()
    {
        let target = pending
            .owner
            .filter(|f| floor_alive(*f))
            .or_else(super::windows::live_web_contents);
        if let (Some(f), Some(app)) = (target, app()) {
            crate::events::emit_to(
                &app,
                &floor_label(f),
                &format!("pty:relaunch:{id}"),
                Value::Null,
            );
        }
        let mut opts = pending.opts;
        opts.no_auto_install = Some(true);
        let owner = pending.owner;
        spawn_task(async move {
            let _ = super::pty_ipc::spawn_agent_core(opts, owner, &rt.rt).await;
        });
        return;
    }
    match rt {
        Some(rt) => teardown_pty(&rt.rt, id, false),
        None => {
            PTY_HIVE.lock().remove(id);
            sync_keep_awake();
        }
    }
}

/// The shared per-PTY lifecycle teardown: archive the agent, remove (or gate, or keep)
/// its isolated worktree, drop the maps. Idempotent.
pub fn teardown_pty(rt: &Arc<HarnessRuntime>, id: &str, keep_worktree: bool) {
    let worker = worker_of_pty(rt, id);
    let agent = rt.pty_to_agent.lock().remove(id);
    if let Some(agent) = agent {
        rt.worker_wake.lock().forget(&agent, Some(id));
        if rt.hive.enabled() {
            rt.hive.set_archived(&agent, true);
        }
    }
    let wt = rt.worktree_paths.lock().get(id).cloned();
    let plan = teardown_plan(wt.is_some(), worker.is_some(), keep_worktree);
    if let Some(wt) = wt {
        rt.worktree_paths.lock().remove(id);
        let orig = rt.worktree_origins.lock().remove(id);
        let subdir = rt.worktree_subdirs.lock().remove(id);
        match (plan.worktree, &worker) {
            (WorktreeFate::Keep, _) => {}
            (WorktreeFate::Gated, Some(w)) => {
                rt.live_workers.lock().remove(&w.worker_id);
                let (rt, w) = (rt.clone(), w.clone());
                let orig = orig.unwrap_or_else(|| wt.clone());
                spawn_task(async move {
                    finalize_worker_worktree(rt, wt, orig, w, subdir).await;
                });
            }
            _ => {
                let orig = orig.unwrap_or_else(|| wt.clone());
                tauri::async_runtime::spawn_blocking(move || {
                    let r = remove_worktree(&orig, &wt);
                    if !r.ok {
                        log::error!("[worktree] removeWorktree failed: {:?}", r.error);
                    }
                });
            }
        }
    }
    if let Some(w) = &worker {
        rt.live_workers.lock().remove(&w.worker_id);
    }
    if plan.archive_card {
        rt.emit("hive:agentArchived", json!({ "id": id }));
    }
    forget_pty_hive(id, &rt.home);
    sync_keep_awake();
}

/// Send an inform to the god agent (the human's proxy).
pub fn inform_god(rt: &HarnessRuntime, subject: &str, body: &str) {
    if let Err(e) = rt.hive.send(
        &json!({ "to": "god", "act": "inform", "subject": subject, "body": body }),
        "ephemeral-worker",
    ) {
        log::error!("[worker] informGod failed: {e}");
    }
}

/// The hive scratch dir of a worker: `HIVE_ROOT/agents/<id>`.
pub fn worker_scratch_dir(rt: &HarnessRuntime, worker_id: &str) -> Option<String> {
    let root = rt.hive.root()?;
    Some(crate::path_util::join(&[&root, "agents", worker_id]))
}

/// Path-safe removal of a worker's scratch dir (never a live worker's).
pub fn remove_worker_scratch(rt: &HarnessRuntime, worker_id: &str) {
    if rt.live_workers.lock().contains_key(worker_id) {
        return;
    }
    let (Some(dir), Some(root)) = (worker_scratch_dir(rt, worker_id), rt.hive.root()) else {
        return;
    };
    if !scratch_dir_is_safe(&root, &dir, worker_id) {
        return;
    }
    if let Err(e) = std::fs::remove_dir_all(&dir)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::error!("[worker] removeWorkerScratch failed: {e}");
    }
}

/// The dir sits directly under `<root>/agents` and is named exactly `worker_id`.
pub fn scratch_dir_is_safe(root: &str, dir: &str, worker_id: &str) -> bool {
    let agents = crate::path_util::resolve(&[root.to_string(), "agents".into()]);
    let resolved = crate::path_util::resolve(&[dir.to_string()]);
    let base = std::path::Path::new(&resolved)
        .file_name()
        .map(|b| b.to_string_lossy().into_owned())
        .unwrap_or_default();
    !worker_id.is_empty()
        && base == worker_id
        && resolved == crate::path_util::join(&[&agents, &base])
}

/// Gated worktree teardown of an ephemeral worker: removed ONLY without unintegrated
/// work; otherwise kept (and god informed). Any doubt keeps it.
pub async fn finalize_worker_worktree(
    rt: Arc<HarnessRuntime>,
    wt: String,
    orig: String,
    worker: WorkerRec,
    subdir: Option<String>,
) {
    let (o, w, s, base) = (
        orig.clone(),
        wt.clone(),
        subdir.clone(),
        worker.base_branch.clone(),
    );
    let checked = super::blocking(move || {
        if let DepUnlink::Err { error, .. } = unlink_worktree_deps(&o, &w, s.as_deref()) {
            log::error!("[worktree] dependency unlink failed: {error}");
        }
        crate::git::worktree_has_unintegrated_work(&w, &base)
    })
    .await;
    let Some(work) = checked else {
        log::error!("[worker] finalizeWorkerWorktree failed (worktree left in place)");
        return;
    };
    let preserved = PreservedWorktree {
        worker_id: worker.worker_id.clone(),
        wt_path: wt.clone(),
        orig_cwd: orig.clone(),
        subdir: subdir.clone(),
        base_branch: worker.base_branch.clone(),
        scratch_dir: worker_scratch_dir(&rt, &worker.worker_id),
        preserved_at: crate::worker_wake::now_ms(),
    };
    if work.keep {
        log::warn!(
            "[worker] PRESERVING worktree with unintegrated work: {wt} ({})",
            work.detail
        );
        rt.preserved_worktrees.lock().insert(wt.clone(), preserved);
        inform_god(
            &rt,
            &format!("[worker worktree preserved] {}", worker.worker_id),
            &format!(
                "Ephemeral worker {id} ended but its worktree holds unintegrated work, so it was NOT auto-removed (you are the sole integrator).\nWorktree: {wt}\nBranch: {branch}\nState: {detail}\nReview/merge it — it will be auto-reclaimed once its work lands in {base}, or remove it now with: git -C \"{orig}\" worktree remove \"{wt}\"",
                id = worker.worker_id,
                branch = work.branch,
                detail = work.detail,
                base = worker.base_branch,
            ),
        );
        return;
    }
    let (o, w) = (orig.clone(), wt.clone());
    let removed = super::blocking(move || remove_worktree(&o, &w)).await;
    match removed {
        Some(r) if r.ok => {
            // The scratch dir (memory.md) outlives the worker for a while: the GC
            // sweep reclaims it once the worktree path is gone.
            rt.preserved_worktrees.lock().insert(wt, preserved);
        }
        Some(r) => log::error!("[worker] removeWorktree failed: {:?}", r.error),
        None => log::error!("[worker] removeWorktree panicked"),
    }
}

/// A stopping runtime takes its PTYs with it: full teardown per PTY on a normal stop,
/// a wholesale quiet kill on quit / home switch / reset.
fn release_runtime_ptys(rt: &Arc<HarnessRuntime>, ext: &HiveExt) {
    let ids: Vec<String> = PTY_HIVE
        .lock()
        .iter()
        .filter(|(_, h)| **h == rt.home)
        .map(|(id, _)| id.clone())
        .collect();
    let quitting = STATE.lock().app_quitting;
    if ext.quiet.load(Ordering::SeqCst) || quitting {
        PTY.kill_quietly(&ids);
        for id in &ids {
            super::pty_ipc::take_pending_relaunch(id);
        }
        rt.pty_to_agent.lock().clear();
        rt.worktree_paths.lock().clear();
        rt.worktree_origins.lock().clear();
        rt.worktree_subdirs.lock().clear();
        rt.live_workers.lock().clear();
    } else {
        for id in &ids {
            super::pty_ipc::take_pending_relaunch(id);
            let _ = PTY.kill(id);
            // Agents keep their worktrees (uncommitted work); workers keep their gate.
            let keep = worker_of_pty(rt, id).is_none();
            teardown_pty(rt, id, keep);
        }
    }
    for id in &ids {
        forget_pty_hive(id, &rt.home);
    }
    sync_keep_awake();
}

/// Mark every running hive's stop as quiet (see [`HiveExt::quiet`]).
pub fn mark_all_quiet() {
    for h in HARNESSES.all() {
        h.ext.quiet.store(true, Ordering::SeqCst);
    }
}

/// Stop every runtime quietly and forget all floor bindings.
pub async fn stop_all_runtimes_quietly() {
    mark_all_quiet();
    STATE.lock().pending_attach.clear();
    if let Err(e) = HARNESSES.stop_all().await {
        log::error!("[hive] stopAll: {e}");
    }
}

/// Stop every hive for an app exit, waiting a bounded time (the hook sockets, routers
/// and reflectors stop; PTYs are killed quietly). Callable from any thread.
pub fn stop_runtimes_for_quit() {
    if HARNESSES.all().is_empty() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tauri::async_runtime::block_on(stop_all_runtimes_quietly());
        let _ = tx.send(());
    });
    if rx.recv_timeout(Duration::from_secs(3)).is_err() {
        log::warn!("[quit] runtimes still stopping after 3s — quitting anyway");
    }
}

// ─── Closing time ────────────────────────────────────────────────────────────

fn on_closing_time_concluded(ext: &HiveExt) {
    ext.closing_done.store(true, Ordering::SeqCst);
    let pending = HARNESSES.all().iter().any(|h| {
        h.ext.closing.get().is_some_and(|c| c.is_active())
            && !h.ext.closing_done.load(Ordering::SeqCst)
    });
    if !pending {
        // Off the controller's timer thread: the teardown waits for the runtimes.
        std::thread::spawn(super::windows::teardown_and_quit);
    }
}

/// `app:cancelClosingTime`, and a hard quit overriding a closing time.
pub fn cancel_closing_times() {
    for h in HARNESSES.all() {
        if let Some(c) = h.ext.closing.get() {
            c.cancel();
        }
    }
}

/// `app:startClosingTime`: every hive's god runs the protocol, or none does.
pub fn start_closing_time() -> Value {
    let runtimes = HARNESSES.all();
    if runtimes.is_empty() {
        return json!({ "ok": false, "error": "No orchestrator is running — nightfall needs the god agent to collect the reports." });
    }
    let mut started: Vec<Arc<Hive>> = vec![];
    for h in runtimes {
        let Some(ct) = h.ext.closing.get() else {
            continue;
        };
        if let Err(e) = ct.start() {
            for r in &started {
                if let Some(c) = r.ext.closing.get() {
                    c.cancel();
                }
            }
            return json!({ "ok": false, "error": e });
        }
        h.ext.closing_done.store(false, Ordering::SeqCst);
        started.push(h);
    }
    json!({ "ok": true })
}

// ─── Keep-awake ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepAwakeMode {
    /// `prevent-app-suspension`: no idle system sleep (`caffeinate -i`).
    AppSuspension,
    /// `prevent-display-sleep` (`strongKeepalive`): `caffeinate -di`.
    DisplaySleep,
}

/// The blocker wanted for `live` agents and the `strongKeepalive` setting.
pub fn desired_keep_awake(live: bool, strong: bool) -> Option<KeepAwakeMode> {
    live.then_some(if strong {
        KeepAwakeMode::DisplaySleep
    } else {
        KeepAwakeMode::AppSuspension
    })
}

struct KeepAwake {
    mode: Option<KeepAwakeMode>,
    child: Option<std::process::Child>,
}

static KEEP_AWAKE: Lazy<Mutex<KeepAwake>> = Lazy::new(|| {
    Mutex::new(KeepAwake {
        mode: None,
        child: None,
    })
});

fn start_blocker(mode: KeepAwakeMode) -> Option<std::process::Child> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let flags = match mode {
        KeepAwakeMode::AppSuspension => "-i",
        KeepAwakeMode::DisplaySleep => "-di",
    };
    std::process::Command::new("/usr/bin/caffeinate")
        .args([flags, "-w", &std::process::id().to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| log::warn!("[power] caffeinate failed: {e}"))
        .ok()
}

/// Hold the keep-awake blocker while at least one PTY is alive; re-evaluated on every
/// call so toggling `strongKeepalive` swaps the mode live.
pub fn sync_keep_awake() {
    let live = !PTY.list().is_empty();
    let desired = desired_keep_awake(live, read_config().strong_keepalive == Some(true));
    let mut k = KEEP_AWAKE.lock();
    if k.mode == desired {
        return;
    }
    if let Some(mut c) = k.child.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    k.mode = desired;
    match desired {
        Some(mode) => {
            k.child = start_blocker(mode);
            log::info!("[power] keep-awake ON ({mode:?}) — agents running");
        }
        None => log::info!("[power] keep-awake off — no agents"),
    }
}

/// Every live PTY id of the hive at `home`.
pub fn hive_pty_ids(home: &str) -> Vec<String> {
    let homes: HashMap<String, String> = PTY_HIVE.lock().clone();
    PTY.list()
        .into_iter()
        .filter(|p| homes.get(&p.id).map(String::as_str) == Some(home))
        .map(|p| p.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_awake_mode() {
        assert_eq!(desired_keep_awake(false, true), None);
        assert_eq!(
            desired_keep_awake(true, false),
            Some(KeepAwakeMode::AppSuspension)
        );
        assert_eq!(
            desired_keep_awake(true, true),
            Some(KeepAwakeMode::DisplaySleep)
        );
    }

    #[test]
    fn scratch_dir_safety() {
        assert!(scratch_dir_is_safe("/h", "/h/agents/worker-a", "worker-a"));
        assert!(!scratch_dir_is_safe("/h", "/h/agents/../x", "x"));
        assert!(!scratch_dir_is_safe("/h", "/h/agents/worker-a", "worker-b"));
        assert!(!scratch_dir_is_safe("/h", "/h/other/worker-a", "worker-a"));
        assert!(!scratch_dir_is_safe("/h", "/h/agents", ""));
    }

    #[test]
    fn standing_goal_last_match_wins() {
        let d = tempfile::tempdir().expect("tempdir");
        let home = d.path().to_string_lossy().into_owned();
        std::fs::write(
            crate::roster::roster_path(&home),
            r#"{"version":1,"savedAt":"x","agents":[{"id":"a","goal":" old "}],"archived":[],"restorable":[]}"#,
        )
        .expect("write");
        // Legacy only.
        assert_eq!(
            standing_goal_from_roster(&home, "a").as_deref(),
            Some("old")
        );
        assert_eq!(standing_goal_from_roster(&home, "b"), None);
    }
}
