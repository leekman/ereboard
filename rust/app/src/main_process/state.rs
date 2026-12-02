//! The module-level state of `src/main/index.ts` (hosts, floors, tabs, persist, the
//! hive registry…) and the hive bookkeeping that does not need a running hive.
//!
//! Lock discipline: `STATE` is a plain `parking_lot::Mutex`. Never call a Tauri window
//! or webview API while holding it: off the main thread those calls wait for the main
//! thread, which may itself be waiting for the lock. Read what you need, drop the
//! guard, then act.
//!
//! API (crate): [`app`], [`set_app`], [`STATE`], [`State`], [`PERSIST`], [`PTY`],
//! [`HARNESSES`], [`HiveRuntime`], [`floor_label`], [`bar_label`], [`floor_sink`],
//! [`floor_alive`], [`harness_parent`], [`attach_floor`], [`runtime_for_sender_ready`],
//! [`sender_home_sync`], [`attach_bound_floors`], [`hive_configured`], [`active_homes`],
//! [`on_next_load`], [`run_load_waiters`].

use super::host_window::HostWindow;
use crate::config::{ensure_harness_home, read_config};
use crate::db::PersistStore;
use crate::events::WebviewSink;
use crate::floors::FloorRegistry;
use crate::harness_key::normalize_home;
use crate::harness_registry::{HarnessRegistry, RuntimeLike};
use crate::hidden_claude::CancelToken;
use crate::platform::SinkRef;
use crate::pty::PtyManager;
use crate::tab_model::TabModel;
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use tauri::{AppHandle, Manager};
use tokio::sync::watch;

/// kv key of the persisted tab layout (FloorLayout), next to `window.bounds`.
pub const FLOOR_LAYOUT_KEY: &str = "floor.layout";
/// How long a closing floor's page may hold its unload before it is forced.
pub const FLOOR_UNLOAD_TIMEOUT_MS: u64 = 2000;

static APP: OnceCell<AppHandle> = OnceCell::new();

pub fn set_app(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

/// The app handle, set once at boot. `None` in unit tests.
pub fn app() -> Option<AppHandle> {
    APP.get().cloned()
}

/// Where new harnesses are created, and where the Storage tab looks for them.
pub fn harness_parent() -> String {
    crate::path_util::join(&[
        crate::platform::home_dir().to_string_lossy().as_ref(),
        "ereboard",
    ])
}

pub fn floor_label(id: u32) -> String {
    format!("floor-{id}")
}

pub fn bar_label(host: u32) -> String {
    format!("tabs-{host}")
}

pub fn host_label(host: u32) -> String {
    format!("host-{host}")
}

/// The host id of a tab bar label (`tabs-<hostId>`).
pub fn host_of_bar_label(label: &str) -> Option<u32> {
    label.strip_prefix("tabs-")?.parse().ok()
}

/// The floor's page as a `Sink` (Electron's `WebContents` for the PTY manager).
pub fn floor_sink(id: u32) -> Option<SinkRef> {
    let app = app()?;
    Some(Arc::new(WebviewSink {
        app,
        label: floor_label(id),
        floor_id: id,
    }))
}

/// `!webContents.isDestroyed()` for a floor.
pub fn floor_alive(id: u32) -> bool {
    app().is_some_and(|a| a.get_webview(&floor_label(id)).is_some())
}

/// The attach in flight per floor, with its normalized target home.
pub struct PendingAttach {
    pub token: u64,
    pub home: String,
    /// `Some(true)` once the floor is bound to a started runtime, `Some(false)` on failure.
    pub done: watch::Receiver<Option<bool>>,
}

/// A hidden claude run in flight (team analysis or agent draft).
#[derive(Clone)]
pub struct HiddenRun {
    pub ctl: CancelToken,
    /// The floor that started it.
    pub owner: u32,
    pub run: u64,
}

/// Everything `index.ts` kept in module variables.
#[derive(Default)]
pub struct State {
    /// window (floor id) → repo. One repo = at most one open window.
    pub floors: FloorRegistry,
    /// Which floor sits in which host window, and the active floor of each host.
    pub tabs: TabModel,
    /// Every open host window, by host id (ids grow: map order = creation order).
    pub hosts: BTreeMap<u32, HostWindow>,
    /// Every open floor (`floorViews`), by floor id (creation order).
    pub floor_views: BTreeSet<u32>,
    /// Pending « ask me » count per floor.
    pub ask_counts: HashMap<u32, u32>,
    /// The sink for process-global events: the active floor of the most recently
    /// focused host.
    pub active_floor: Option<u32>,
    /// The PRIMARY floor: the default PTY sink, holder of `window.bounds`.
    pub primary_floor: Option<u32>,
    /// Hosts whose floors are being unloaded before the host itself closes.
    pub closing_hosts: HashSet<u32>,
    /// Floors closed as a tab, out of their host but still unloading.
    pub unloading_floors: HashSet<u32>,
    /// Floors whose page `close_floor_contents` is closing.
    pub closing_floor_contents: HashSet<u32>,
    /// Floors created with their own data store (not the original primary).
    pub isolated_floors: HashSet<u32>,
    /// Monotonic floor counter → a stable data store per floor (`persist:floor-<n>`).
    pub floor_seq: u32,
    /// `webContents.id` / `BaseWindow.id` stand-ins.
    pub next_floor_id: u32,
    pub next_host_id: u32,
    /// When true, skip the quit interceptor (user already confirmed).
    pub allow_quit: bool,
    /// True once the app is really quitting.
    pub app_quitting: bool,
    /// Windows just bound or released, until their reload finishes.
    pub floor_writes_blocked: HashSet<u32>,
    /// Why a floor bound to a repo has no hive.
    pub hive_errors: HashMap<u32, String>,
    pub pending_attach: HashMap<u32, PendingAttach>,
    pub attach_seq: u64,
    /// Hive homes being moved by config:changeHome.
    pub moving_homes: HashSet<String>,
    /// JSON of the layout last read from / written to the kv store.
    pub last_layout_json: Option<String>,
    pub last_auto_purge: Option<Value>,
    /// One analysis per repo: repo → the run.
    pub team_analyses: HashMap<String, HiddenRun>,
    /// One agent draft per floor.
    pub agent_drafts: HashMap<u32, HiddenRun>,
    /// Identity of hidden runs (the original compares AbortControllers).
    pub run_seq: u64,
    /// Zoom level per floor (Electron's `setZoomLevel` steps).
    pub zoom_levels: HashMap<u32, f64>,
    /// PTY id → the (normalized) home of the hive that spawned it. Filled at spawn,
    /// pruned by teardown (RUNTIME: `pty:spawn` / `teardownPty`, runtime half).
    pub pty_hive: HashMap<String, String>,
}

impl State {
    /// Hosts not already on their way out.
    pub fn open_host_count(&self) -> usize {
        self.hosts.len().saturating_sub(self.closing_hosts.len())
    }

    /// A floor on its way out: closed as a tab and unloading, or held by a closing host.
    pub fn is_floor_leaving(&self, id: u32) -> bool {
        if self.unloading_floors.contains(&id) {
            return true;
        }
        self.tabs
            .host_of(id)
            .is_some_and(|h| self.closing_hosts.contains(&h))
    }

    /// Every open floor, floors on their way out excluded (liveness is the caller's).
    pub fn live_floor_ids(&self) -> Vec<u32> {
        self.floor_views
            .iter()
            .copied()
            .filter(|id| !self.is_floor_leaving(*id))
            .collect()
    }
}

pub static STATE: Lazy<Mutex<State>> = Lazy::new(|| {
    Mutex::new(State {
        next_floor_id: 1,
        next_host_id: 1,
        ..State::default()
    })
});

/// Durable harness state (SQLite): window bounds, tab layout.
pub static PERSIST: Lazy<Mutex<PersistStore>> = Lazy::new(|| Mutex::new(PersistStore::new(None)));

/// `const ptyManager = new PtyManager()`. The pty IPC and its routing are wired by the
/// runtime half; this half reads it (close warnings, busy checks, live cwds).
pub static PTY: Lazy<PtyManager> = Lazy::new(PtyManager::new);

/// The registry's runtime. RUNTIME: replace by `HarnessRuntime` (hive manager, hook
/// socket, reflector, operator control, worker watchdog) once `harness_runtime` is
/// ported; for now a runtime only records its home, so floors ↔ hives bookkeeping
/// (`floors_of`, `by_home`, `runtime_for`) already behaves like the original.
pub struct HiveRuntime {
    home: String,
}

impl HiveRuntime {
    pub fn home(&self) -> &str {
        &self.home
    }
}

impl RuntimeLike for HiveRuntime {
    fn home(&self) -> &str {
        &self.home
    }
    async fn start(&self) -> Result<(), String> {
        // RUNTIME: HarnessRuntime.start() — wireRuntime / armRuntime.
        Ok(())
    }
    async fn stop(&self) -> Result<(), String> {
        // RUNTIME: HarnessRuntime.stop() — releaseRuntimePtys, quiet stops.
        Ok(())
    }
}

pub static HARNESSES: Lazy<HarnessRegistry<HiveRuntime>> = Lazy::new(|| {
    HarnessRegistry::new(|home| HiveRuntime {
        home: home.to_string(),
    })
});

// ─── Page-load waiters (`wc.once('did-finish-load', …)`) ─────────────────────

type LoadWaiter = Box<dyn FnOnce() + Send>;
static LOAD_WAITERS: Lazy<Mutex<HashMap<u32, Vec<LoadWaiter>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Run `f` once the floor's page next finishes loading (or fails to).
pub fn on_next_load(floor_id: u32, f: impl FnOnce() + Send + 'static) {
    LOAD_WAITERS
        .lock()
        .entry(floor_id)
        .or_default()
        .push(Box::new(f));
}

/// Called by the floor webview's page-load hook (and on its close, so nothing waits
/// forever on a page that is gone).
pub fn run_load_waiters(floor_id: u32) {
    let waiters = LOAD_WAITERS.lock().remove(&floor_id).unwrap_or_default();
    for w in waiters {
        w();
    }
}

// ─── Hive bookkeeping (no runtime needed) ────────────────────────────────────

/// Onboarding has configured a home (before that no hive runs).
pub fn hive_configured() -> bool {
    read_config().harness_home.is_some_and(|h| !h.is_empty())
}

/// Homes (normalized) of the hives running right now.
pub fn active_homes() -> Vec<String> {
    HARNESSES
        .all()
        .iter()
        .map(|rt| rt.home().to_string())
        .collect()
}

/// The home a floor's hive lives in, answerable SYNCHRONOUSLY: the in-flight attach's
/// target home, else the home of the runtime the floor is bound to.
pub fn sender_home_sync(floor_id: u32) -> Option<String> {
    if let Some(p) = STATE.lock().pending_attach.get(&floor_id) {
        return Some(p.home.clone());
    }
    HARNESSES
        .runtime_for(floor_id)
        .map(|rt| rt.home().to_string())
}

/// Like `runtimeForSender`, but waits for an attach still in flight for this floor.
/// Returns the home of the floor's runtime.
pub async fn runtime_for_sender_ready(floor_id: u32) -> Option<String> {
    let rx = STATE
        .lock()
        .pending_attach
        .get(&floor_id)
        .map(|p| p.done.clone());
    if let Some(mut rx) = rx {
        let _ = rx.wait_for(Option::is_some).await;
    }
    HARNESSES
        .runtime_for(floor_id)
        .map(|rt| rt.home().to_string())
}

/// Bind a floor to the hive at `home`, starting its runtime if it is the first floor
/// there. The receiver yields `Some(true)` when the floor is bound to a live runtime,
/// `Some(false)` when it was detached meanwhile or the runtime failed to start.
pub fn attach_floor(floor_id: u32, home: &str) -> watch::Receiver<Option<bool>> {
    let (tx, rx) = watch::channel(None);
    // The home exists before the registry normalizes it (a failure is reported by start()).
    let _ = ensure_harness_home(home);
    let target = normalize_home(home);
    // RUNTIME: ensureAppServices() — mission and context-trigger schedulers.
    let token = {
        let mut s = STATE.lock();
        s.hive_errors.remove(&floor_id);
        s.attach_seq += 1;
        let token = s.attach_seq;
        s.pending_attach.insert(
            floor_id,
            PendingAttach {
                token,
                home: target,
                done: rx.clone(),
            },
        );
        token
    };
    let home = home.to_string();
    let run = async move {
        let res = HARNESSES.attach(floor_id, &home).await;
        let ok = match res {
            Ok(rt) => {
                let alive = HARNESSES
                    .by_home(rt.home())
                    .is_some_and(|cur| Arc::ptr_eq(&cur, &rt));
                // RUNTIME: armRuntime(rt) — orphan archive, worker watcher, beats.
                alive
                    && HARNESSES
                        .runtime_for(floor_id)
                        .is_some_and(|cur| Arc::ptr_eq(&cur, &rt))
            }
            Err(e) => {
                log::error!("[hive] runtime start failed for {home}: {e}");
                let mut s = STATE.lock();
                if s.pending_attach.get(&floor_id).map(|p| p.token) == Some(token) {
                    s.hive_errors
                        .insert(floor_id, format!("The hive could not start in {home}: {e}"));
                }
                false
            }
        };
        {
            let mut s = STATE.lock();
            if s.pending_attach.get(&floor_id).map(|p| p.token) == Some(token) {
                s.pending_attach.remove(&floor_id);
            }
        }
        let _ = tx.send(Some(ok));
    };
    tauri::async_runtime::spawn(run);
    rx
}

/// Wait for an attach receiver to settle.
pub async fn attach_result(mut rx: watch::Receiver<Option<bool>>) -> bool {
    match rx.wait_for(Option::is_some).await {
        Ok(v) => v.unwrap_or(false),
        Err(_) => false,
    }
}

/// Attach every floor bound to a repo that has no hive yet to its repo's hive
/// (onboarding: the first home is configured while floors may already exist).
pub fn attach_bound_floors() {
    let candidates: Vec<(u32, String)> = {
        let s = STATE.lock();
        s.floor_views
            .iter()
            .filter_map(|id| {
                let repo = s.floors.repo_of(*id)?;
                if s.pending_attach.contains_key(id) {
                    return None;
                }
                Some((*id, repo))
            })
            .collect()
    };
    for (id, repo) in candidates {
        if !floor_alive(id) || HARNESSES.runtime_for(id).is_some() {
            continue;
        }
        match super::floors::repo_hive(&repo) {
            Ok(home) => {
                let _ = attach_floor(id, &home);
            }
            Err(e) => {
                log::error!("[hive] no hive for {repo}: {e}");
                STATE.lock().hive_errors.insert(id, e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_round_trip() {
        assert_eq!(floor_label(7), "floor-7");
        assert_eq!(host_of_bar_label(&bar_label(3)), Some(3));
        assert_eq!(host_of_bar_label("floor-3"), None);
        assert_eq!(host_of_bar_label("tabs-x"), None);
    }

    #[test]
    fn leaving_floors_are_not_live() {
        let mut s = State::default();
        s.tabs.add_host(1);
        s.tabs.add_host(2);
        for (h, f) in [(1, 10), (1, 11), (2, 20)] {
            s.tabs.add_tab(h, f, Default::default());
            s.floor_views.insert(f);
        }
        s.unloading_floors.insert(11);
        s.closing_hosts.insert(2);
        assert!(s.is_floor_leaving(11));
        assert!(s.is_floor_leaving(20));
        assert_eq!(s.live_floor_ids(), vec![10]);
        s.hosts.clear();
        assert_eq!(s.open_host_count(), 0);
    }
}
