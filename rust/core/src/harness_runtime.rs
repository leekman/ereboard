//! Port of `src/main/harnessRuntime.ts`: everything that belongs to ONE hive (one harness
//! home). The hive manager, its hook socket, the memory reflector loop, operator control,
//! the worker-wake watchdog and the per-hive bookkeeping maps. Several runtimes run side by
//! side, one per home; each emits only to the floors bound to it.
//!
//! # Public API
//! - [`WorkerRec`], [`PreservedWorktree`], [`AppRuntimeInfo`] (= `hive::RuntimeInfo`),
//!   [`RuntimeDeps`] (`sinks`, `get_config`, optional `standing_goal`, optional `app_info`),
//!   [`reflect_settings_from`].
//! - [`HarnessRuntime::new`]`(home, deps)`: creates the home, normalizes it, builds the
//!   services (no runtime needed). Public fields: `home`, `key`, `hive: Arc<HiveManager>`,
//!   `hook_server: Arc<HookServer>`, `reflector: Mutex<MemoryReflector>`,
//!   `control: Arc<ControlRegistry>`, `worker_wake: Arc<Mutex<WorkerWakeWatchdog>>`, and the
//!   maps `pty_to_agent`, `worktree_paths`, `worktree_origins`, `worktree_subdirs`,
//!   `live_workers`, `preserved_worktrees` (each a `Mutex<HashMap<…>>`).
//! - `emit(channel, payload) -> bool`: to this hive's floors only.
//! - `add_timer(AbortHandle) -> Option<TimerId>` (None, and aborted, once stopping),
//!   `clear_timer(TimerId)`, `timer_count()`: per-hive timers are tokio tasks.
//! - `on_stop(f)`: async cleanup run once by `stop()` after the runtime's own services.
//! - `async start() -> Result<(), String>` (needs a tokio runtime: the hook socket binds on
//!   it), `async stop() -> Result<(), String>` (idempotent: later calls wait for the first).
//! - implements [`RuntimeLike`] for `HarnessRegistry<HarnessRuntime>`.
//!
//! Differences: the `app-start` log line carries no `electron` version; `platform` is
//! mapped to Node's names (`darwin`, `win32`, `linux`).

use crate::agent_keys::paused_agents_of_hive;
use crate::config::HarnessConfig;
use crate::control::ControlRegistry;
use crate::fs::expand_tilde;
use crate::harness_key::{harness_key, normalize_home};
use crate::harness_registry::RuntimeLike;
use crate::hive::HiveManager;
use crate::hooks::HookServer;
use crate::platform::SinkRef;
use crate::reflect::{MemoryReflector, ReflectSettings};
use crate::worker_wake::{WorkerWakeWatchdog, now_ms};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::task::AbortHandle;

/// A live god-triggered ephemeral worker, tracked from spawn to teardown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerRec {
    /// hive agent id (`worker-<reqId>`)
    pub worker_id: String,
    /// hive-qualified PTY id (`pty-<key>-worker-<reqId>`)
    pub pty_id: String,
    /// the spawn-request id
    pub req_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// the branch its worktree was cut from
    pub base_branch: String,
    /// epoch ms
    pub spawned_at: i64,
    /// kill issued; awaiting teardownPty
    #[serde(skip_serializing_if = "Option::is_none")]
    pub releasing: Option<bool>,
}

/// A worker worktree that teardown PRESERVED because it held unintegrated work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreservedWorktree {
    pub worker_id: String,
    pub wt_path: String,
    /// the parent repo to run `git worktree remove` from
    pub orig_cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subdir: Option<String>,
    pub base_branch: String,
    /// HIVE_ROOT/agents/<workerId>, removed alongside the worktree
    pub scratch_dir: Option<String>,
    pub preserved_at: i64,
}

/// What the app running a hive is (`HiveManager::set_runtime_info`, `app-start` log line).
pub type AppRuntimeInfo = crate::hive::RuntimeInfo;

pub type SinksFn = Arc<dyn Fn() -> Vec<SinkRef> + Send + Sync>;
pub type GetConfigFn = Arc<dyn Fn() -> HarnessConfig + Send + Sync>;
/// `(home, agent_id) -> standing goal`.
pub type StandingGoalOfHomeFn = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;
pub type AppInfoFn = Arc<dyn Fn() -> AppRuntimeInfo + Send + Sync>;

/// App-global state a hive runtime needs, injected by the main process.
#[derive(Clone)]
pub struct RuntimeDeps {
    /// The floors bound to THIS hive. Events never go anywhere else.
    pub sinks: SinksFn,
    /// The app config, read live.
    pub get_config: GetConfigFn,
    /// Standing goal of an agent of this hive. Without it no goal is injected.
    pub standing_goal: Option<StandingGoalOfHomeFn>,
    /// App identity for the runtime info and `app-start`. Omitted in tests.
    pub app_info: Option<AppInfoFn>,
}

/// Reflect tunables from config (defaults baked in).
pub fn reflect_settings_from(c: &HarnessConfig) -> ReflectSettings {
    ReflectSettings {
        enabled: c.reflect_enabled != Some(false),
        interval_ms: c.reflect_interval_ms.unwrap_or(1_800_000.0) as u64,
        byte_trigger_pct: c.reflect_byte_trigger_pct.unwrap_or(50.0),
        section_trigger: c.reflect_section_trigger.unwrap_or(50.0) as usize,
        recent_keep: c.reflect_recent_keep.unwrap_or(12.0) as usize,
        min_bytes: c.reflect_min_bytes.unwrap_or(16_384.0) as u64,
    }
}

/// Send to the given floors only. True when at least one floor received it.
fn emit_to(sinks: &SinksFn, channel: &str, payload: Value) -> bool {
    let Ok(list) = catch_unwind(AssertUnwindSafe(|| sinks())) else {
        return false;
    };
    let mut delivered = false;
    for wc in list {
        let sent = catch_unwind(AssertUnwindSafe(|| {
            if wc.is_destroyed() {
                return false;
            }
            wc.send(channel, payload.clone());
            true
        }));
        if matches!(sent, Ok(true)) {
            delivered = true;
        }
    }
    delivered
}

fn node_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

pub type TimerId = u64;
type StopFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
type StopCallback = Box<dyn FnOnce() -> StopFuture + Send>;

pub struct HarnessRuntime {
    pub home: String,
    pub key: String,
    pub hive: Arc<HiveManager>,
    pub hook_server: Arc<HookServer>,
    pub reflector: Mutex<MemoryReflector>,
    pub control: Arc<ControlRegistry>,
    pub worker_wake: Arc<Mutex<WorkerWakeWatchdog>>,
    /// Live PTY id → its hive agent id, recorded at spawn.
    pub pty_to_agent: Mutex<HashMap<String, String>>,
    /// Agent/pty id → its isolated git worktree path.
    pub worktree_paths: Mutex<HashMap<String, String>>,
    /// id → the original repo cwd the worktree was created from.
    pub worktree_origins: Mutex<HashMap<String, String>>,
    /// id → sub-project (relative POSIX) carrying a node_modules link to unlink.
    pub worktree_subdirs: Mutex<HashMap<String, String>>,
    /// Live ephemeral workers by id.
    pub live_workers: Mutex<HashMap<String, WorkerRec>>,
    /// Preserved worker worktrees awaiting integration, keyed by worktree path.
    pub preserved_worktrees: Mutex<HashMap<String, PreservedWorktree>>,
    deps: RuntimeDeps,
    timers: Mutex<HashMap<TimerId, AbortHandle>>,
    timer_seq: AtomicU64,
    stop_callbacks: Mutex<Vec<StopCallback>>,
    stopping: AtomicBool,
    stopped: tokio::sync::OnceCell<Result<(), String>>,
}

impl HarnessRuntime {
    pub fn new(home: &str, deps: RuntimeDeps) -> Self {
        // Create the home first so normalize_home resolves symlinks the same way the
        // registry and harness_key do once it exists.
        let _ = std::fs::create_dir_all(crate::path_util::resolve(&[expand_tilde(home)])); // surfaced by start()
        let home = normalize_home(home);
        let key = harness_key(&home);

        let h = home.clone();
        let sinks = deps.sinks.clone();
        let hive = Arc::new(HiveManager::new(
            Box::new(move || Some(h.clone())),
            Some(Arc::new(move |channel: &str, payload: Value| {
                emit_to(&sinks, channel, payload)
            })),
        ));
        let control = Arc::new(ControlRegistry::new());
        let worker_wake = Arc::new(Mutex::new(WorkerWakeWatchdog::new()));

        let sinks = deps.sinks.clone();
        let cfg = deps.get_config.clone();
        let goal_home = home.clone();
        let goal_of = deps.standing_goal.clone();
        let wake = worker_wake.clone();
        let hook_server = HookServer::new(
            hive.clone(),
            Arc::new(move |channel, payload| {
                emit_to(&sinks, channel, payload);
            }),
            Arc::new(move || cfg()),
            Some(control.clone()),
            Some(Arc::new(move |agent_id: &str| {
                goal_of.as_ref().and_then(|g| g(&goal_home, agent_id))
            })),
            Some(Arc::new(move |agent_id, event, message| {
                wake.lock()
                    .note_hook(agent_id, Some(event), message, now_ms())
            })),
        );

        let reflect_home = home.clone();
        let cmd_cfg = deps.get_config.clone();
        let set_cfg = deps.get_config.clone();
        let log_hive = hive.clone();
        let reflector = MemoryReflector::new(
            Arc::new(move || Some(reflect_home.clone())),
            Arc::new(move || cmd_cfg().default_command),
            Arc::new(move || reflect_settings_from(&set_cfg())),
            Arc::new(move |event| {
                let _ = catch_unwind(AssertUnwindSafe(|| log_hive.append_log(event)));
            }),
        );

        HarnessRuntime {
            home,
            key,
            hive,
            hook_server,
            reflector: Mutex::new(reflector),
            control,
            worker_wake,
            pty_to_agent: Mutex::new(HashMap::new()),
            worktree_paths: Mutex::new(HashMap::new()),
            worktree_origins: Mutex::new(HashMap::new()),
            worktree_subdirs: Mutex::new(HashMap::new()),
            live_workers: Mutex::new(HashMap::new()),
            preserved_worktrees: Mutex::new(HashMap::new()),
            deps,
            timers: Mutex::new(HashMap::new()),
            timer_seq: AtomicU64::new(0),
            stop_callbacks: Mutex::new(Vec::new()),
            stopping: AtomicBool::new(false),
            stopped: tokio::sync::OnceCell::new(),
        }
    }

    /// Send to this hive's floors only. True when at least one floor received it.
    pub fn emit(&self, channel: &str, payload: Value) -> bool {
        emit_to(&self.deps.sinks, channel, payload)
    }

    /// Register a per-hive timer (a tokio task); `stop()` aborts it. Once stopping, the
    /// timer is aborted at once and `None` is returned.
    pub fn add_timer(&self, t: AbortHandle) -> Option<TimerId> {
        if self.stopping.load(Ordering::SeqCst) {
            t.abort();
            return None;
        }
        let id = self.timer_seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.timers.lock().insert(id, t);
        Some(id)
    }

    /// Abort a timer registered with `add_timer` and forget it.
    pub fn clear_timer(&self, id: TimerId) {
        if let Some(t) = self.timers.lock().remove(&id) {
            t.abort();
        }
    }

    /// Number of live timers registered on this runtime.
    pub fn timer_count(&self) -> usize {
        self.timers.lock().len()
    }

    /// Register a cleanup run once by `stop()` (after the runtime's own services).
    pub fn on_stop<F, Fut>(&self, f: F)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), String>> + Send + 'static,
    {
        self.stop_callbacks
            .lock()
            .push(Box::new(move || Box::pin(f()) as StopFuture));
    }

    /// Bootstrap the hive and start its per-hive services (router, hook socket, reflector).
    pub async fn start(&self) -> Result<(), String> {
        let c = (self.deps.get_config)();
        self.hive.ensure_hive()?;
        self.hive.refresh_generated_docs()?;
        let info = self.deps.app_info.as_ref().map(|f| f());
        if let Some(info) = &info {
            self.hive.set_runtime_info(Some(info.clone()));
        }
        self.hive
            .set_orchestrator_may_spawn(c.orchestrator_may_spawn);
        if let Some(info) = &info {
            let exe = std::env::current_exe()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut ev = json!({
                "kind": "app-start",
                "version": info.version,
                "packaged": info.packaged,
            });
            if let Some(o) = ev.as_object_mut() {
                if let Some(p) = &info.app_path {
                    o.insert("appPath".into(), json!(p));
                }
                o.insert("exePath".into(), json!(exe));
                o.insert("platform".into(), json!(node_platform()));
            }
            self.hive.append_log(ev);
        }
        self.control
            .replace_auto_delivery_pauses(paused_agents_of_hive(
                &self.key,
                c.auto_delivery_paused_agents.as_deref().unwrap_or(&[]),
            ));
        self.hive.start_router(1500);
        self.hook_server.start();
        self.reflector.lock().start();
        Ok(())
    }

    /// Stop everything this runtime owns. Idempotent: a second call waits for (and
    /// returns) the first call's outcome. Each step is best-effort.
    pub async fn stop(&self) -> Result<(), String> {
        self.stopping.store(true, Ordering::SeqCst);
        self.stopped.get_or_init(|| self.do_stop()).await.clone()
    }

    async fn do_stop(&self) -> Result<(), String> {
        let step = |label: &str, f: &dyn Fn()| {
            if catch_unwind(AssertUnwindSafe(f)).is_err() {
                log::error!("[runtime {}] {label}: panicked", self.key);
            }
        };
        for (_, t) in self.timers.lock().drain() {
            t.abort();
        }
        // stop_router joins the router thread (a route pass is blocking file + git work).
        let hive = self.hive.clone();
        if tokio::task::spawn_blocking(move || hive.stop_router())
            .await
            .is_err()
        {
            log::error!("[runtime {}] stopRouter: panicked", self.key);
        }
        step("hookServer.stop", &|| self.hook_server.stop());
        step("reflector.stop", &|| self.reflector.lock().stop());
        let callbacks: Vec<StopCallback> = std::mem::take(&mut *self.stop_callbacks.lock());
        for cb in callbacks {
            let fut = match catch_unwind(AssertUnwindSafe(cb)) {
                Ok(fut) => fut,
                Err(_) => {
                    log::error!("[runtime {}] onStop: panicked", self.key);
                    continue;
                }
            };
            match tokio::spawn(fut).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => log::error!("[runtime {}] onStop: {e}", self.key),
                Err(e) => log::error!("[runtime {}] onStop: {e}", self.key),
            }
        }
        Ok(())
    }
}

impl RuntimeLike for HarnessRuntime {
    fn home(&self) -> &str {
        &self.home
    }
    fn start(&self) -> impl Future<Output = Result<(), String>> + Send {
        HarnessRuntime::start(self)
    }
    fn stop(&self) -> impl Future<Output = Result<(), String>> + Send {
        HarnessRuntime::stop(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hive::{AgentMeta, EnsureAgentOpts};
    use crate::platform::Sink;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn config() -> HarnessConfig {
        // No Haiku calls from tests: reflection off.
        HarnessConfig {
            harness_home: None,
            notifications: Some(false),
            reflect_enabled: Some(false),
            ..HarnessConfig::default()
        }
    }

    #[derive(Default)]
    struct FakeWc {
        sent: Mutex<Vec<(String, Value)>>,
        destroyed: bool,
        boom: bool,
    }

    impl Sink for FakeWc {
        fn id(&self) -> u32 {
            0
        }
        fn send(&self, channel: &str, payload: Value) {
            if self.boom || self.destroyed {
                panic!("Object has been destroyed");
            }
            self.sent.lock().push((channel.to_string(), payload));
        }
        fn is_destroyed(&self) -> bool {
            self.destroyed
        }
    }

    fn deps(sinks: Vec<SinkRef>) -> RuntimeDeps {
        RuntimeDeps {
            sinks: Arc::new(move || sinks.clone()),
            get_config: Arc::new(config),
            standing_goal: None,
            app_info: None,
        }
    }

    fn tmp_home() -> TempDir {
        tempfile::Builder::new()
            .prefix("mdr-")
            .tempdir()
            .expect("tempdir")
    }

    fn path_of(t: &TempDir) -> String {
        t.path().to_string_lossy().into_owned()
    }

    fn make_runtime(home: &str, sinks: Vec<SinkRef>) -> HarnessRuntime {
        let rt = HarnessRuntime::new(home, deps(sinks));
        rt.hive.set_user_home(Some(crate::path_util::join(&[
            rt.home.as_str(),
            "user-home",
        ])));
        rt
    }

    fn sock_of(rt: &HarnessRuntime) -> String {
        crate::path_util::join(&[rt.home.as_str(), "hive", "hooks.sock"])
    }

    fn exists(p: &str) -> bool {
        std::path::Path::new(p).exists()
    }

    async fn wait_for(mut pred: impl FnMut() -> bool, ms: u64) -> bool {
        let end = std::time::Instant::now() + Duration::from_millis(ms);
        while std::time::Instant::now() < end {
            if pred() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        pred()
    }

    fn realpath(p: &str) -> String {
        std::fs::canonicalize(p)
            .expect("realpath")
            .to_string_lossy()
            .into_owned()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn start_creates_the_registry_and_binds_the_hook_socket() {
        let h = tmp_home();
        let rt = make_runtime(&path_of(&h), vec![]);
        rt.start().await.expect("start");
        assert!(exists(&crate::path_util::join(&[
            rt.home.as_str(),
            "hive",
            "registry.json"
        ])));
        assert!(
            wait_for(|| exists(&sock_of(&rt)), 2000).await,
            "hooks.sock bound"
        );
        rt.stop().await.expect("stop");
    }

    #[test]
    fn home_is_normalized_and_key_derives_from_it() {
        let h = tmp_home();
        let p = path_of(&h);
        let rt = make_runtime(&format!("{p}/"), vec![]);
        assert_eq!(rt.home, realpath(&p));
        assert_eq!(rt.key, harness_key(&p));
        assert!(
            regex::Regex::new("^[0-9a-f]{8}$")
                .expect("re")
                .is_match(&rt.key)
        );
    }

    #[test]
    fn a_missing_home_is_created_before_normalization() {
        let t = tmp_home();
        let h = crate::path_util::join(&[path_of(&t).as_str(), "nested", "home"]);
        let rt = make_runtime(&h, vec![]);
        assert!(exists(&h));
        assert_eq!(rt.home, realpath(&h));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn two_runtimes_on_two_homes_run_together() {
        let (ha, hb) = (tmp_home(), tmp_home());
        let a = make_runtime(&path_of(&ha), vec![]);
        let b = make_runtime(&path_of(&hb), vec![]);
        a.start().await.expect("a");
        b.start().await.expect("b");
        assert_ne!(a.key, b.key);
        assert_ne!(sock_of(&a), sock_of(&b));
        assert!(wait_for(|| exists(&sock_of(&a)) && exists(&sock_of(&b)), 2000).await);
        assert!(!Arc::ptr_eq(&a.hive, &b.hive));
        assert!(!std::ptr::eq(&a.pty_to_agent, &b.pty_to_agent));
        a.stop().await.expect("stop a");
        b.stop().await.expect("stop b");
    }

    #[test]
    fn emit_only_reaches_the_runtimes_own_sinks() {
        let (a1, a2, b1, b2) = (
            Arc::new(FakeWc::default()),
            Arc::new(FakeWc::default()),
            Arc::new(FakeWc::default()),
            Arc::new(FakeWc::default()),
        );
        let (ha, hb) = (tmp_home(), tmp_home());
        let a = make_runtime(&path_of(&ha), vec![a1.clone(), a2.clone()]);
        let _b = make_runtime(&path_of(&hb), vec![b1.clone(), b2.clone()]);
        assert!(a.emit("hive:test", json!({ "n": 1 })));
        assert_eq!(
            *a1.sent.lock(),
            vec![("hive:test".to_string(), json!({ "n": 1 }))]
        );
        assert_eq!(
            *a2.sent.lock(),
            vec![("hive:test".to_string(), json!({ "n": 1 }))]
        );
        assert_eq!(b1.sent.lock().len() + b2.sent.lock().len(), 0);
    }

    #[test]
    fn emit_false_with_no_sinks_and_skips_destroyed_or_throwing_ones() {
        let h1 = tmp_home();
        assert!(!make_runtime(&path_of(&h1), vec![]).emit("x", json!(1)));
        let dead = Arc::new(FakeWc {
            destroyed: true,
            ..Default::default()
        });
        let boom = Arc::new(FakeWc {
            boom: true,
            ..Default::default()
        });
        let h2 = tmp_home();
        assert!(!make_runtime(&path_of(&h2), vec![dead, boom.clone()]).emit("x", json!(1)));
        let ok = Arc::new(FakeWc::default());
        let h3 = tmp_home();
        assert!(make_runtime(&path_of(&h3), vec![boom, ok.clone()]).emit("x", json!(1)));
        assert_eq!(ok.sent.lock().len(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn hook_events_from_a_hive_socket_reach_only_that_hives_sinks() {
        let a_sink = Arc::new(FakeWc::default());
        let b_sink = Arc::new(FakeWc::default());
        let (ha, hb) = (tmp_home(), tmp_home());
        let a = make_runtime(&path_of(&ha), vec![a_sink.clone()]);
        let b = make_runtime(&path_of(&hb), vec![b_sink.clone()]);
        a.start().await.expect("a");
        b.start().await.expect("b");
        a.hive
            .ensure_agent(
                AgentMeta {
                    id: "balin-1".into(),
                    name: "Balin".into(),
                    provider: Some("claude".into()),
                    cwd: a.home.clone(),
                    ..Default::default()
                },
                EnsureAgentOpts::default(),
            )
            .expect("ensure_agent");
        assert!(wait_for(|| exists(&sock_of(&a)), 2000).await);
        let sock = sock_of(&a);
        tokio::time::timeout(Duration::from_secs(3), async {
            let mut c = tokio::net::UnixStream::connect(&sock).await.expect("connect");
            c.write_all(
                format!(
                    "{}\n",
                    json!({ "hook_event_name": "Notification", "agent_id": "balin-1", "message": "hi" })
                )
                .as_bytes(),
            )
            .await
            .expect("write");
            let mut out = Vec::new();
            let _ = c.read_to_end(&mut out).await;
        })
        .await
        .expect("round trip in time");
        assert!(
            wait_for(
                || a_sink
                    .sent
                    .lock()
                    .iter()
                    .any(|(ch, _)| ch == "hive:hookEvent"),
                2000
            )
            .await,
            "own floor got the hook event"
        );
        assert_eq!(
            b_sink
                .sent
                .lock()
                .iter()
                .filter(|(ch, _)| ch == "hive:hookEvent")
                .count(),
            0
        );
        a.stop().await.expect("stop a");
        b.stop().await.expect("stop b");
    }

    fn ticking(counter: Arc<AtomicUsize>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(5)).await;
                counter.fetch_add(1, Ordering::SeqCst);
            }
        })
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stop_removes_the_socket_clears_timers_runs_on_stop_once_idempotent() {
        let h = tmp_home();
        let rt = make_runtime(&path_of(&h), vec![]);
        rt.start().await.expect("start");
        assert!(wait_for(|| exists(&sock_of(&rt)), 2000).await);
        let ticks = Arc::new(AtomicUsize::new(0));
        let timer = ticking(ticks.clone());
        rt.add_timer(timer.abort_handle());
        let stops = Arc::new(AtomicUsize::new(0));
        let s1 = stops.clone();
        rt.on_stop(move || async move {
            s1.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        let s2 = stops.clone();
        rt.on_stop(move || async move {
            tokio::time::sleep(Duration::from_millis(1)).await;
            s2.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        rt.stop().await.expect("stop");
        tokio::time::sleep(Duration::from_millis(10)).await;
        let after = ticks.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            ticks.load(Ordering::SeqCst),
            after,
            "interval no longer fires"
        );
        assert!(!exists(&sock_of(&rt)), "socket removed");
        assert_eq!(stops.load(Ordering::SeqCst), 2);
        rt.stop().await.expect("stop again");
        assert_eq!(stops.load(Ordering::SeqCst), 2, "second stop is a no-op");
        // Once stopping, a new timer is refused and aborted.
        let late = ticking(Arc::new(AtomicUsize::new(0)));
        assert_eq!(rt.add_timer(late.abort_handle()), None);
        assert!(wait_for(|| late.is_finished(), 1000).await);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failing_on_stop_callback_does_not_prevent_the_rest() {
        let h = tmp_home();
        let rt = make_runtime(&path_of(&h), vec![]);
        rt.start().await.expect("start");
        let ran = Arc::new(AtomicBool::new(false));
        rt.on_stop(|| async { Err("boom".to_string()) });
        rt.on_stop(|| async { panic!("boom") });
        let r = ran.clone();
        rt.on_stop(move || async move {
            r.store(true, Ordering::SeqCst);
            Ok(())
        });
        rt.stop().await.expect("stop");
        assert!(ran.load(Ordering::SeqCst));
        assert!(!exists(&sock_of(&rt)));
    }

    #[tokio::test]
    async fn clear_timer_stops_a_registered_timer_and_forgets_it() {
        let h = tmp_home();
        let rt = make_runtime(&path_of(&h), vec![]);
        let ticks = Arc::new(AtomicUsize::new(0));
        let t = ticking(ticks.clone());
        let id = rt.add_timer(t.abort_handle()).expect("registered");
        assert_eq!(rt.timer_count(), 1);
        rt.clear_timer(id);
        assert_eq!(rt.timer_count(), 0, "a cleared timer is not kept");
        tokio::time::sleep(Duration::from_millis(10)).await;
        let before = ticks.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(ticks.load(Ordering::SeqCst), before, "no longer fires");
        rt.stop().await.expect("stop");
    }

    #[test]
    fn reflect_settings_defaults_and_overrides() {
        let mut c = HarnessConfig {
            reflect_enabled: None,
            reflect_interval_ms: None,
            reflect_byte_trigger_pct: None,
            reflect_section_trigger: None,
            reflect_recent_keep: None,
            reflect_min_bytes: None,
            ..HarnessConfig::default()
        };
        let s = reflect_settings_from(&c);
        assert!(s.enabled);
        assert_eq!(s.interval_ms, 1_800_000);
        assert_eq!(s.section_trigger, 50);
        assert_eq!(s.recent_keep, 12);
        assert_eq!(s.min_bytes, 16_384);
        c.reflect_enabled = Some(false);
        c.reflect_recent_keep = Some(3.0);
        let s = reflect_settings_from(&c);
        assert!(!s.enabled);
        assert_eq!(s.recent_keep, 3);
    }

    #[tokio::test]
    async fn the_runtime_works_behind_the_registry() {
        use crate::harness_registry::HarnessRegistry;
        let h = tmp_home();
        let reg = HarnessRegistry::new(|home: &str| {
            let rt = HarnessRuntime::new(home, deps(vec![]));
            rt.hive
                .set_user_home(Some(crate::path_util::join(&[home, "user-home"])));
            rt
        });
        let rt = reg.attach(1, &path_of(&h)).await.expect("attach");
        assert_eq!(rt.home, realpath(&path_of(&h)));
        reg.stop_all().await.expect("stop_all");
    }
}
