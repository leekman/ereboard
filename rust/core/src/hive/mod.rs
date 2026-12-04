//! Port of `src/main/hive.ts`: the on-disk multi-agent coordination layer.
//!
//! Lives under `<harnessHome>/hive/` as a single git repo that ONLY this process commits to
//! (agents never call git, they write files): per-agent workspaces (identity.md, memory.md,
//! inbox/, outbox/, cursor.json), the hive identity (`registry.json`), the shared board,
//! the task ledger, the append-only event log (`log.jsonl`) and the router that drains each
//! agent's outbox into recipients' inboxes.
//!
//! # Concurrency
//! `HiveManager` is `Send + Sync` and meant to be shared as `Arc<HiveManager>`: every
//! public method takes `&self`. The original ran on Node's single thread, so each method
//! was atomic with respect to the others (read registry → modify → write). That is kept
//! with one re-entrant operation lock (`op`) held for the duration of every public method
//! that touches the hive's files; re-entrant because routing recurses and because an event
//! callback may call back into the manager from the same thread. Configuration (runtime
//! info, flags, observer) sits behind a separate short `parking_lot::Mutex`.
//!
//! # Events
//! The `emit` sink of the original (`webContents.send`) is a callback given to `new`:
//! `Fn(channel, payload) -> bool` (the return value matters for `hive:terminalHandoff`,
//! where `true` means the renderer took the work order). The routed-message observer is
//! `set_routed_observer`. Both are called synchronously, with the operation lock held: they
//! must not block on another thread that is itself waiting for the hive (calling back into
//! the manager from the same thread is fine, the lock is re-entrant; calling `stop_router`
//! from a callback on another thread than the router's would wait on a router blocked on
//! the lock). A panicking observer is caught and never breaks routing, as the original's
//! `try { … } catch {}`.
//!
//! Why callbacks rather than a channel: the original's contract is synchronous and
//! answer-bearing (`emit` returns whether the renderer took a terminal handoff, and the
//! routing decision depends on it). A channel would lose that answer; a callback keeps it,
//! and the host (Tauri) wraps `emit_to` in it.
//!
//! # Router
//! `start_router` runs `route_once` on a std thread every `interval_ms` (the original's
//! `setInterval`); the thread holds a `Weak`, so dropping the last `Arc` ends it.

mod bridges;
pub mod repair;
pub mod texts;
pub mod types;
mod util;

#[cfg(test)]
mod tests;

pub use repair::repair_json_strings;
pub use texts::{COMMAND_GROUPS, GOD_INBOX_REPORT, INBOX_NUDGE_PROTOCOL, MCP_CATALOG, McpTier};
pub use types::*;

use crate::fs::expand_tilde;
use crate::path_util::{is_absolute, join};
use parking_lot::{Mutex, ReentrantMutex};
use serde_json::{Map, Value, json};
use shared_core::port as shared;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;
use util::*;

/// Harness bounces past this count are dropped (relay-loop fuse).
const HOP_CAP: i64 = 12;

/// Files kept out of the hive's git history (one `.gitignore` per agent dir). `.codex/` is
/// the load-bearing line: a Codex worker's CODEX_HOME lives inside its agent dir.
const AGENT_GITIGNORE_LINES: [&str; 5] = [
    "settings.json",
    "cursor.json",
    "inbox/",
    "outbox/",
    ".codex/",
];

/// Crash dumps kept in `<hive>/crashes/`, oldest dropped first.
const MAX_CRASH_LOGS: usize = 50;

/// Lazily resolves the harness home, so the hive follows config changes.
pub type HomeFn = Box<dyn Fn() -> Option<String> + Send + Sync>;
/// Renderer-facing event sink (`webContents.send`); returns whether it was delivered.
pub type EmitFn = Arc<dyn Fn(&str, Value) -> bool + Send + Sync>;
/// Live context-window occupancy of an agent, by id (supplied by the hook server).
pub type CtxOf<'a> = &'a dyn Fn(&str) -> Option<ContextWindow>;
/// Observer of every routed message with its resolved targets (closing time).
pub type RoutedObserver = Arc<dyn Fn(&HiveMessage, &[String]) + Send + Sync>;

/// Idempotently ensure `<agentDir>/.gitignore` excludes the non-memory files. Append-only.
fn ensure_agent_gitignore(agent_dir: &str) {
    let path = join(&[agent_dir, ".gitignore"]);
    let existing = if exists(&path) {
        match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(_) => return,
        }
    } else {
        String::new()
    };
    let have: Vec<&str> = existing.split('\n').map(str::trim).collect();
    let missing: Vec<&str> = AGENT_GITIGNORE_LINES
        .iter()
        .copied()
        .filter(|l| !have.contains(l))
        .collect();
    if missing.is_empty() {
        return;
    }
    let prefix = if !existing.is_empty() && !existing.ends_with('\n') {
        format!("{existing}\n")
    } else {
        existing
    };
    let _ = std::fs::write(&path, format!("{prefix}{}\n", missing.join("\n")));
}

/// Keep the crash directory bounded (file names start with an ISO stamp: sorted = chronological).
fn prune_crash_logs(dir: &str) {
    let Ok(names) = read_dir_names(dir) else {
        return;
    };
    let logs: Vec<&String> = names.iter().filter(|f| f.ends_with(".log")).collect();
    let excess = logs.len().saturating_sub(MAX_CRASH_LOGS);
    for stale in &logs[..excess] {
        let _ = std::fs::remove_file(join(&[dir, stale.as_str()]));
    }
}

#[derive(Default)]
struct Config {
    runtime: Option<RuntimeInfo>,
    may_spawn: bool,
    routed_observer: Option<RoutedObserver>,
    untracked_codex_homes: bool,
    node_exec: Option<String>,
    user_home: Option<String>,
}

struct Router {
    stop: mpsc::Sender<()>,
    handle: JoinHandle<()>,
}

/// The hive of one harness home. See the module docs for threading and events.
pub struct HiveManager {
    get_home: HomeFn,
    emit: Option<EmitFn>,
    op: ReentrantMutex<()>,
    cfg: Mutex<Config>,
    router: Mutex<Option<Router>>,
}

fn s_or(v: Option<&Value>, default: impl FnOnce() -> String) -> String {
    match v {
        None | Some(Value::Null) => default(),
        Some(Value::String(s)) => s.clone(),
        other => js_string(other),
    }
}

fn agents_of(reg: &Value) -> Option<&Map<String, Value>> {
    reg.get("agents").and_then(Value::as_object)
}

fn agent_of<'a>(reg: &'a Value, id: &str) -> Option<&'a Map<String, Value>> {
    agents_of(reg)
        .and_then(|a| a.get(id))
        .and_then(Value::as_object)
}

/// A plan's H1 without its leading `Plan:` (any case, spaces allowed before the colon),
/// so the handoff subject reads `Plan: <title>` and not `Plan: Plan: <title>`.
fn strip_plan_prefix(h1: &str) -> String {
    let t = h1.trim();
    let rest = t
        .get(..4)
        .filter(|p| p.eq_ignore_ascii_case("plan"))
        .and_then(|_| t[4..].trim_start().strip_prefix(':'));
    rest.unwrap_or(t).trim().to_string()
}

/// A plan topic folder name (or agent id): one path segment, no `..`, no leading dot.
fn valid_plan_slug(s: &str) -> bool {
    !s.is_empty() && !s.contains(['/', '\\']) && !s.contains("..") && !s.starts_with('.')
}

fn agent_flag(reg: &Value, id: &str, key: &str) -> bool {
    truthy(agent_of(reg, id).and_then(|a| a.get(key)))
}

fn agent_str(reg: &Value, id: &str, key: &str) -> Option<String> {
    agent_of(reg, id)
        .and_then(|a| a.get(key))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// A registry entry read back as spawn metadata (for identity.md). `cwd` reads `undefined`
/// when absent, as the template literal printed it.
fn meta_from_value(a: &Map<String, Value>) -> AgentMeta {
    let s = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_string);
    AgentMeta {
        id: s("id").unwrap_or_else(|| "undefined".into()),
        name: s("name").unwrap_or_else(|| "undefined".into()),
        role: s("role"),
        capabilities: a
            .get("capabilities")
            .and_then(Value::as_array)
            .map(|c| c.iter().map(|x| js_string(Some(x))).collect()),
        is_god: a.get("isGod").map(|v| truthy(Some(v))),
        is_po: a.get("isPo").map(|v| truthy(Some(v))),
        cwd: s("cwd").unwrap_or_else(|| js_string(a.get("cwd"))),
        provider: s("provider"),
        project: a
            .get("project")
            .and_then(|p| serde_json::from_value(p.clone()).ok()),
    }
}

fn default_registry() -> Value {
    json!({ "godId": null, "agents": {} })
}

impl HiveManager {
    /// `new HiveManager(getHome, emit?)`.
    pub fn new(get_home: HomeFn, emit: Option<EmitFn>) -> Self {
        Self {
            get_home,
            emit,
            op: ReentrantMutex::new(()),
            cfg: Mutex::new(Config::default()),
            router: Mutex::new(None),
        }
    }

    /// Convenience for a fixed home (tests, tools).
    pub fn with_home(home: impl Into<String>) -> Self {
        let home = home.into();
        Self::new(Box::new(move || Some(home.clone())), None)
    }

    // — configuration —

    pub fn set_runtime_info(&self, info: Option<RuntimeInfo>) {
        self.cfg.lock().runtime = info;
    }
    pub fn runtime_info(&self) -> Option<RuntimeInfo> {
        self.cfg.lock().runtime.clone()
    }
    pub fn set_orchestrator_may_spawn(&self, on: bool) {
        self.cfg.lock().may_spawn = on;
    }
    pub fn orchestrator_may_spawn(&self) -> bool {
        self.cfg.lock().may_spawn
    }

    /// The node runtime the hive's `.cjs` shims run on, baked into `bin/hive-node` and
    /// `bin/runtime/node`. The original baked Electron's own binary (`process.execPath`
    /// with `ELECTRON_RUN_AS_NODE=1`); the Tauri binary is not a Node runtime, so the host
    /// supplies one (bundled or system node). Unset: the launchers are not written and every
    /// command falls back to bare `node`, the original's documented fallback.
    pub fn set_node_exec_path(&self, path: Option<String>) {
        self.cfg.lock().node_exec = path;
    }

    /// The user's home (`os.homedir()`), where `~/.codex` lives. Defaults to
    /// `platform::home_dir()`; overridable so tests never touch the real one.
    pub fn set_user_home(&self, home: Option<String>) {
        self.cfg.lock().user_home = home;
    }

    fn user_home(&self) -> String {
        self.cfg
            .lock()
            .user_home
            .clone()
            .unwrap_or_else(|| crate::platform::home_dir().to_string_lossy().into_owned())
    }

    /// Observer invoked for EVERY routed message with its resolved targets.
    pub fn set_routed_observer(&self, cb: Option<RoutedObserver>) {
        self.cfg.lock().routed_observer = cb;
    }

    fn emit(&self, channel: &str, payload: Value) -> bool {
        self.emit.as_ref().is_some_and(|e| e(channel, payload))
    }

    // — paths —

    pub fn root(&self) -> Option<String> {
        (self.get_home)()
            .filter(|h| !h.is_empty())
            .map(|h| join(&[h.as_str(), "hive"]))
    }

    pub fn enabled(&self) -> bool {
        self.root().is_some()
    }

    fn agent_dir_in(root: &str, id: &str) -> String {
        join(&[root, "agents", id])
    }

    /// IPC endpoint the hook shim talks to: `<root>/hooks.sock`, or a per-root named pipe on
    /// Windows. A root too deep for a UNIX socket path (bind fails with "path must be
    /// shorter than SUN_LEN") gets a per-root socket in the temp dir instead.
    pub fn sock_path(&self) -> Option<String> {
        let root = self.root()?;
        if cfg!(windows) {
            return Some(format!("\\\\.\\pipe\\ereboard-{}", sha1_12(&root)));
        }
        Some(unix_sock_path(
            &root,
            &std::env::temp_dir().to_string_lossy(),
        ))
    }

    fn shim_path(&self) -> Option<String> {
        self.root()
            .map(|r| join(&[r.as_str(), "bin", "cth-hook.cjs"]))
    }

    fn node_launcher_path(&self) -> Option<String> {
        let root = self.root()?;
        Some(join(&[
            root.as_str(),
            "bin",
            if cfg!(windows) {
                "hive-node.cmd"
            } else {
                "hive-node"
            },
        ]))
    }

    fn launcher_body(exec: &str) -> String {
        if cfg!(windows) {
            format!("@echo off\r\nset ELECTRON_RUN_AS_NODE=1\r\n\"{exec}\" %*\r\n")
        } else {
            format!("#!/bin/sh\nELECTRON_RUN_AS_NODE=1 exec \"{exec}\" \"$@\"\n")
        }
    }

    fn write_node_launcher(&self) {
        let Some(p) = self.node_launcher_path() else {
            return;
        };
        let Some(exec) = self.cfg.lock().node_exec.clone() else {
            // No runtime: a launcher left by an earlier build (e.g. the Electron one,
            // baking a binary that no longer exists) would make every hook exit 126.
            // Remove it so the hooks fall back to bare `node`.
            remove_stale(&p);
            return;
        };
        let res = std::fs::write(&p, Self::launcher_body(&exec)).and_then(|_| chmod_755(&p));
        if let Err(e) = res {
            log::error!("[hive] writeNodeLauncher failed: {e}");
        }
    }

    fn node_launcher(&self) -> Option<String> {
        self.node_launcher_path().filter(|p| exists(p))
    }

    /// The absolute bundled-node command to bake into agent-facing text, else bare `node`.
    pub fn node_command(&self) -> String {
        self.node_launcher().unwrap_or_else(|| "node".into())
    }

    /// `<root>/bin/runtime`: a dir holding a shim NAMED `node`, APPENDED to agents' PATH.
    pub fn runtime_bin_dir(&self) -> Option<String> {
        self.root().map(|r| join(&[r.as_str(), "bin", "runtime"]))
    }

    fn write_runtime_shims(&self) {
        let Some(dir) = self.runtime_bin_dir() else {
            return;
        };
        let Some(exec) = self.cfg.lock().node_exec.clone() else {
            remove_stale(&join(&[
                dir.as_str(),
                if cfg!(windows) { "node.cmd" } else { "node" },
            ]));
            return;
        };
        let res = std::fs::create_dir_all(&dir).and_then(|_| {
            let p = join(&[
                dir.as_str(),
                if cfg!(windows) { "node.cmd" } else { "node" },
            ]);
            std::fs::write(&p, Self::launcher_body(&exec))?;
            chmod_755(&p)
        });
        if let Err(e) = res {
            log::error!("[hive] writeRuntimeShims failed: {e}");
        }
    }

    /// Hook command running `script` under the guaranteed node, double-quoted.
    fn node_run(&self, script: &str) -> String {
        let launcher = self
            .node_launcher()
            .map(|l| format!("\"{l}\""))
            .unwrap_or_else(|| "node".into());
        format!("{launcher} \"{script}\"")
    }

    /// Same, unquoted (Windows-only configs).
    fn node_run_unquoted(&self, script: &str) -> String {
        format!("{} {script}", self.node_command())
    }

    // — bootstrap —

    /// Create the hive skeleton + git repo if missing. Idempotent.
    pub fn ensure_hive(&self) -> Result<(), String> {
        let _g = self.op.lock();
        let Some(root) = self.root() else {
            return Ok(());
        };
        let io = |p: &str, e: std::io::Error| format!("{p}: {e}");
        let agents = join(&[root.as_str(), "agents"]);
        std::fs::create_dir_all(&agents).map_err(|e| io(&agents, e))?;

        for (filename, contents) in texts::generated_hive_docs() {
            let path = join(&[root.as_str(), filename]);
            if !exists(&path) {
                std::fs::write(&path, contents).map_err(|e| io(&path, e))?;
            }
        }

        let registry = join(&[root.as_str(), "registry.json"]);
        if !exists(&registry) {
            write_json(&registry, &default_registry())?;
        }
        let user_codex_home = join(&[self.user_home().as_str(), ".codex"]);
        let reg = self.read_registry();
        if let Some(agents) = agents_of(&reg) {
            for (id, agent) in agents {
                let codex_home = join(&[root.as_str(), "agents", id, ".codex"]);
                if agent.get("provider").and_then(Value::as_str) == Some("codex")
                    && exists(&codex_home)
                {
                    self.expose_codex_data_dirs(&codex_home, &user_codex_home, id);
                }
            }
        }
        let board = join(&[root.as_str(), "board.md"]);
        if !exists(&board) {
            std::fs::write(
                &board,
                "# Hive board\n\n_Shared plans live here. The god agent is the scribe._\n",
            )
            .map_err(|e| io(&board, e))?;
        }
        let tasks = join(&[root.as_str(), "tasks.json"]);
        if !exists(&tasks) {
            write_json(&tasks, &json!({ "tasks": [] }))?;
        }
        let log = join(&[root.as_str(), "log.jsonl"]);
        if !exists(&log) {
            std::fs::write(&log, "").map_err(|e| io(&log, e))?;
        }

        // Keep the churny/ephemeral live files out of the hive git repo. `crashes/` holds
        // raw PTY output (may carry secrets): never committed.
        let gitignore = join(&[root.as_str(), ".gitignore"]);
        let want = [
            "fleet.json",
            "hooks.sock",
            "cost-ledger.jsonl",
            "crashes/",
            ".DS_Store",
        ];
        let lines: Vec<String> = if exists(&gitignore) {
            std::fs::read_to_string(&gitignore)
                .map(|s| s.split('\n').map(str::to_string).collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let missing: Vec<&str> = want
            .iter()
            .copied()
            .filter(|w| !lines.iter().any(|l| l == w))
            .collect();
        if !missing.is_empty() {
            let mut all: Vec<&str> = lines
                .iter()
                .map(String::as_str)
                .filter(|l| !l.is_empty())
                .collect();
            all.extend(missing);
            std::fs::write(&gitignore, format!("{}\n", all.join("\n")))
                .map_err(|e| io(&gitignore, e))?;
        }

        let bin = join(&[root.as_str(), "bin"]);
        std::fs::create_dir_all(&bin).map_err(|e| io(&bin, e))?;
        if let Some(shim) = self.shim_path() {
            std::fs::write(&shim, texts::HOOK_SHIM).map_err(|e| io(&shim, e))?;
        }
        // MUST precede any hook installer (they probe for it).
        self.write_node_launcher();
        self.write_runtime_shims();

        if !exists(&join(&[root.as_str(), ".git"])) {
            git(&["init", "-q"], &root);
            self.commit("hive: init");
        }
        Ok(())
    }

    /// Deliberately replace generated hive docs with the bundled versions.
    pub fn refresh_generated_docs(&self) -> Result<(), String> {
        let _g = self.op.lock();
        let Some(root) = self.root() else {
            return Ok(());
        };
        for (filename, contents) in texts::generated_hive_docs() {
            let p = join(&[root.as_str(), filename]);
            std::fs::write(&p, contents).map_err(|e| format!("{p}: {e}"))?;
        }
        Ok(())
    }

    /// Validate a cwd the way a spawn does: an ABSOLUTE path that exists as a directory.
    pub fn cwd_validity(&self, cwd: Option<&str>) -> CwdValidity {
        let bad = |issue: &str| CwdValidity {
            valid: false,
            issue: Some(issue.into()),
        };
        let Some(cwd) = cwd.filter(|c| !c.is_empty()) else {
            return bad("missing");
        };
        let cwd = expand_tilde(cwd);
        if !is_absolute(&cwd) {
            return bad("not-absolute");
        }
        match std::fs::metadata(&cwd) {
            Ok(m) if m.is_dir() => CwdValidity {
                valid: true,
                issue: None,
            },
            Ok(_) => bad("not-a-directory"),
            Err(_) => bad("missing-dir"),
        }
    }

    /// Ensure an agent's workspace + registry entry, returning the spawn injection
    /// (provider-specific args + env) that makes the process hive-aware.
    pub fn ensure_agent(
        &self,
        meta: AgentMeta,
        opts: EnsureAgentOpts,
    ) -> Result<SpawnInjection, String> {
        let _g = self.op.lock();
        let Some(root) = self.root() else {
            return Ok(SpawnInjection::default());
        };
        self.ensure_hive()?;
        let io = |p: &str, e: std::io::Error| format!("{p}: {e}");

        let dir = Self::agent_dir_in(&root, &meta.id);
        for sub in [
            join(&[dir.as_str(), "inbox", ".done"]),
            join(&[dir.as_str(), "outbox", ".sent"]),
        ] {
            std::fs::create_dir_all(&sub).map_err(|e| io(&sub, e))?;
        }

        // Resolve role BEFORE writing identity.md: a restart may pass a status caption.
        let mut reg = self.read_registry();
        let prev: Option<Map<String, Value>> = agent_of(&reg, &meta.id).cloned();
        let mut meta = meta;
        if !meta.cwd.is_empty() {
            meta.cwd = expand_tilde(&meta.cwd);
        }
        let prev_role = prev
            .as_ref()
            .and_then(|p| p.get("role"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let role = shared::preferred_agent_role(meta.role.clone(), prev_role, Some(meta.is_god()))?;
        meta.role = Some(role.clone());

        let identity = join(&[dir.as_str(), "identity.md"]);
        std::fs::write(&identity, texts::identity_text(&meta)).map_err(|e| io(&identity, e))?;

        if let Some(src) = opts.skills_dir.as_deref() {
            Self::copy_bundled_skills(src, &join(&[dir.as_str(), ".claude", "skills"]));
        }

        let memory = join(&[dir.as_str(), "memory.md"]);
        if !exists(&memory) {
            let text = format!(
                "# Memory — {} ({})\n\n_Append durable facts, decisions, and context below._\n",
                meta.name, meta.id
            );
            std::fs::write(&memory, text).map_err(|e| io(&memory, e))?;
        }
        ensure_agent_gitignore(&dir);
        let cursor = join(&[dir.as_str(), "cursor.json"]);
        if !exists(&cursor) {
            write_json(&cursor, &json!({ "lastProcessed": null }))?;
        }

        // Upsert: the PRIOR entry first, so a respawn keeps `sessionId` & co.
        let cwd = self.cwd_validity(Some(&meta.cwd));
        let mut entry = prev.clone().unwrap_or_default();
        if let Ok(Value::Object(m)) = serde_json::to_value(&meta) {
            for (k, v) in m {
                entry.insert(k, v);
            }
        }
        if meta.project.is_none() {
            entry.remove("project");
        }
        let caps = match &meta.capabilities {
            Some(c) => json!(c),
            None => prev
                .as_ref()
                .and_then(|p| p.get("capabilities"))
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or_else(|| json!([])),
        };
        entry.insert("capabilities".into(), caps);
        entry.insert("role".into(), json!(role));
        entry.insert("status".into(), json!("idle"));
        entry.insert("cwdValid".into(), json!(cwd.valid));
        entry.insert("archived".into(), json!(false));
        entry.insert("lastSeen".into(), json!(now_ms()));
        if let Some(agents) = reg.get_mut("agents").and_then(Value::as_object_mut) {
            agents.insert(meta.id.clone(), Value::Object(entry));
        }
        if meta.is_god() {
            reg["godId"] = json!(meta.id);
        }
        atomic_write_json(&join(&[root.as_str(), "registry.json"]), &reg)?;

        self.append_log(json!({ "kind": "spawn", "agentId": meta.id, "name": meta.name, "isGod": meta.is_god() }));
        if !cwd.valid {
            self.append_log(json!({ "kind": "cwd_invalid", "agentId": meta.id, "cwd": meta.cwd, "issue": cwd.issue }));
        }
        self.commit(&format!("hive: register {}", meta.id));

        let mut inj = SpawnInjection::default();
        let env = &mut inj.env;
        env.insert("AGENT_ID".into(), meta.id.clone());
        env.insert("AGENT_NAME".into(), meta.name.clone());
        env.insert("HIVE_ROOT".into(), root.clone());
        env.insert("AGENT_DIR".into(), dir.clone());
        env.insert("HIVE_NODE".into(), self.node_command());
        if let Some(theme) = opts.theme {
            env.insert(
                "COLORFGBG".into(),
                if theme == Theme::Dark { "15;0" } else { "0;15" }.into(),
            );
        }

        let provider = meta.provider.clone().unwrap_or_else(|| "claude".into());
        let claude_provider = shared::is_claude_provider(Some(provider.clone()))?;

        if !shared::is_hive_aware_provider(meta.provider.clone())? {
            let preset = crate::js_value::strip_undefined(shared::provider_preset(provider)?);
            let flag = preset
                .get("initialPromptFlag")
                .and_then(Value::as_str)
                .filter(|f| !f.is_empty());
            let prompt = self.injected_prompt_for(&meta, &dir, &root)?;
            let mut pre_args: Vec<String> = Vec::new();
            let desc =
                shared::bridge_of(meta.provider.clone())?.map(crate::js_value::strip_undefined);
            if let (Some(desc), Some(sock)) = (desc, self.sock_path()) {
                inj.env.insert("HIVE_SOCK".into(), sock);
                if desc.get("kind").and_then(Value::as_str) == Some("hooks") {
                    match desc.get("shim").and_then(Value::as_str) {
                        Some("codex") => {
                            let home = self.install_codex_hooks(&dir, &meta.id);
                            inj.env.insert("CODEX_HOME".into(), home);
                            pre_args.push("--dangerously-bypass-hook-trust".into());
                            for d in Self::sandbox_writable_dirs(
                                &dir,
                                &root,
                                opts.extra_writable_dirs.as_deref(),
                            ) {
                                pre_args.push("--add-dir".into());
                                pre_args.push(d);
                            }
                        }
                        Some("opencode") => {
                            let home = self.install_opencode_plugin(&dir, opts.theme);
                            inj.env.insert("OPENCODE_CONFIG_DIR".into(), home);
                        }
                        Some("gemini") => {
                            let p = self.install_gemini_hooks(&dir);
                            inj.env.insert("GEMINI_CLI_SYSTEM_SETTINGS_PATH".into(), p);
                        }
                        _ => {}
                    }
                }
            }
            if preset.get("seedDelivery").and_then(Value::as_str) == Some("type-into-tui") {
                inj.args = pre_args;
                inj.seed_prompt = Some(prompt);
                return Ok(inj);
            }
            inj.args = pre_args;
            if let Some(flag) = flag {
                inj.args.push(flag.to_string());
                inj.args.push(prompt);
            } else if truthy(preset.get("positionalInitialPrompt")) {
                inj.args.push(prompt);
            }
            return Ok(inj);
        }

        if !claude_provider {
            return Ok(inj);
        }
        inj.args.push("--append-system-prompt".into());
        inj.args.push(self.injected_prompt_for(&meta, &dir, &root)?);

        if let (Some(sock), Some(shim)) = (self.sock_path(), self.shim_path()) {
            inj.env.insert("HIVE_SOCK".into(), sock);
            let settings_path = join(&[dir.as_str(), "settings.json"]);
            let writable =
                Self::sandbox_writable_dirs(&dir, &root, opts.extra_writable_dirs.as_deref());
            let settings = self.hook_settings(
                &shim,
                &meta.cwd,
                opts.mcp_defaults.as_ref(),
                opts.theme,
                &writable,
            );
            write_json(&settings_path, &settings)?;
            inj.args.push("--settings".into());
            inj.args.push(settings_path);
        }
        Ok(inj)
    }

    /// Update the durable job string without respawning (registry.json + identity.md).
    pub fn patch_agent_role(&self, id: &str, role: &str) -> OpResult {
        let _g = self.op.lock();
        let err = |e: &str| OpResult {
            ok: false,
            error: Some(e.into()),
        };
        let Some(root) = self.root() else {
            return err("hive disabled");
        };
        let next = role.trim();
        if next.is_empty() {
            return err("empty role");
        }
        let mut reg = self.read_registry();
        let Some(agent) = reg
            .get_mut("agents")
            .and_then(|a| a.get_mut(id))
            .and_then(Value::as_object_mut)
        else {
            return err("unknown agent");
        };
        if agent.get("role").and_then(Value::as_str) == Some(next) {
            return OpResult {
                ok: true,
                error: None,
            };
        }
        agent.insert("role".into(), json!(next));
        agent.insert("lastSeen".into(), json!(now_ms()));
        let meta = meta_from_value(agent);
        let res = write_json(&join(&[root.as_str(), "registry.json"]), &reg).and_then(|_| {
            let p = join(&[Self::agent_dir_in(&root, id).as_str(), "identity.md"]);
            std::fs::write(&p, texts::identity_text(&meta)).map_err(|e| e.to_string())
        });
        if let Err(e) = res {
            return err(&e);
        }
        self.append_log(json!({ "kind": "role", "agentId": id, "role": next }));
        self.commit(&format!("hive: role {id}"));
        OpResult {
            ok: true,
            error: None,
        }
    }

    /// Flip an agent's archived flag (closing its tab archives it; a respawn clears it).
    /// Best-effort, never fails.
    pub fn set_archived(&self, id: &str, archived: bool) {
        let _g = self.op.lock();
        let Some(root) = self.root() else { return };
        let mut reg = self.read_registry();
        let Some(agent) = reg
            .get_mut("agents")
            .and_then(|a| a.get_mut(id))
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        if agent.get("archived").and_then(Value::as_bool) == Some(archived) {
            return;
        }
        agent.insert("archived".into(), json!(archived));
        agent.insert("lastSeen".into(), json!(now_ms()));
        if atomic_write_json(&join(&[root.as_str(), "registry.json"]), &reg).is_err() {
            return;
        }
        self.append_log(json!({ "kind": "archive", "agentId": id, "archived": archived }));
        self.commit(&format!(
            "hive: {} {id}",
            if archived { "archive" } else { "unarchive" }
        ));
    }

    /// File every unread message created up to `before` (ms; `None` = everything) under
    /// inbox/.done, reporting the filed requests/queries. Best-effort.
    pub fn settle_inbox(&self, id: &str, before: Option<f64>) -> SettledInbox {
        let _g = self.op.lock();
        let before = before.unwrap_or(f64::INFINITY);
        let mut out = SettledInbox::default();
        let Some(root) = self.root() else { return out };
        let inbox = join(&[root.as_str(), "agents", id, "inbox"]);
        if !exists(&inbox) {
            return out;
        }
        let Ok(names) = read_dir_names(&inbox) else {
            return out;
        };
        let files: Vec<String> = names.into_iter().filter(|f| f.ends_with(".json")).collect();
        if files.is_empty() {
            return out;
        }
        let done = join(&[inbox.as_str(), ".done"]);
        if std::fs::create_dir_all(&done).is_err() {
            return out;
        }
        for f in files {
            let fp = join(&[inbox.as_str(), f.as_str()]);
            let msg: Value = std::fs::read_to_string(&fp)
                .ok()
                .and_then(|r| serde_json::from_str(&r).ok())
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({}));
            let created = msg.get("created_at").and_then(Value::as_str).unwrap_or("");
            let at = parse_date_ms(created)
                .or_else(|| mtime_ms(&fp))
                .unwrap_or(0.0);
            if at > before {
                out.kept += 1;
                continue;
            }
            if std::fs::rename(&fp, join(&[done.as_str(), f.as_str()])).is_err() {
                continue;
            }
            out.moved += 1;
            let act = msg.get("act").and_then(Value::as_str).unwrap_or("");
            if act == "request" || act == "query" {
                let s = |k: &str, d: &str| s_or(msg.get(k), || d.to_string());
                out.unanswered.push(UnansweredMessage {
                    id: s("id", &f),
                    act: MessageAct::parse(act),
                    from: s("from", "unknown"),
                    subject: s("subject", ""),
                    conversation: s("conversation", ""),
                });
            }
        }
        if out.moved > 0 {
            self.append_log(json!({ "kind": "inbox-settled", "agentId": id, "count": out.moved }));
            self.commit(&format!(
                "hive: settle inbox of {id} ({} unread)",
                out.moved
            ));
        }
        out
    }

    /// Patch the `fleet.json` row of `id` (cache; the registry is the record).
    fn patch_fleet_row(root: &str, id: &str, key: &str, value: Value) {
        let fleet_path = join(&[root, "fleet.json"]);
        if !exists(&fleet_path) {
            return;
        }
        let Some(mut fleet) = read_json(&fleet_path) else {
            return;
        };
        let Some(rows) = fleet.get_mut("agents").and_then(Value::as_array_mut) else {
            return;
        };
        let Some(row) = rows
            .iter_mut()
            .find(|r| r.get("id").and_then(Value::as_str) == Some(id))
        else {
            return;
        };
        if let Some(obj) = row.as_object_mut() {
            obj.insert(key.into(), value);
            let _ = write_json(&fleet_path, &fleet);
        }
    }

    /// Put an agent on hold (1:1 with the human), or take it off.
    pub fn set_agent_hold(&self, id: &str, hold: bool) -> HoldResult {
        let _g = self.op.lock();
        let err = |e: String| HoldResult {
            ok: false,
            on_hold: None,
            error: Some(e),
        };
        let Some(root) = self.root() else {
            return err("hive disabled (no harnessHome)".into());
        };
        let mut reg = self.read_registry();
        let Some(agent) = reg
            .get_mut("agents")
            .and_then(|a| a.get_mut(id))
            .and_then(Value::as_object_mut)
        else {
            return err("Agent not found".into());
        };
        if truthy(agent.get("onHold")) == hold {
            return HoldResult {
                ok: true,
                on_hold: Some(hold),
                error: None,
            };
        }
        agent.insert("onHold".into(), json!(hold));
        if let Err(e) = write_json(&join(&[root.as_str(), "registry.json"]), &reg) {
            return err(e);
        }
        Self::patch_fleet_row(&root, id, "onHold", json!(hold));
        self.append_log(json!({ "kind": "agent-hold", "id": id, "onHold": hold }));
        HoldResult {
            ok: true,
            on_hold: Some(hold),
            error: None,
        }
    }

    /// Change an agent's display name (its id, directory and mailboxes stay).
    pub fn rename_agent(&self, id: &str, name: &str) -> RenameResult {
        let _g = self.op.lock();
        let err = |e: &str| RenameResult {
            ok: false,
            name: None,
            error: Some(e.into()),
        };
        let Some(root) = self.root() else {
            return err("hive disabled (no harnessHome)");
        };
        let next = name.trim();
        if next.is_empty() {
            return err("Name is required");
        }
        let mut reg = self.read_registry();
        let Some(agent) = reg
            .get_mut("agents")
            .and_then(|a| a.get_mut(id))
            .and_then(Value::as_object_mut)
        else {
            return err("Agent not found");
        };
        if agent.get("name").and_then(Value::as_str) == Some(next) {
            return RenameResult {
                ok: true,
                name: Some(next.into()),
                error: None,
            };
        }
        let previous = agent.get("name").cloned().unwrap_or(Value::Null);
        agent.insert("name".into(), json!(next));
        if write_json(&join(&[root.as_str(), "registry.json"]), &reg).is_err() {
            return err("Could not rename agent");
        }
        Self::patch_fleet_row(&root, id, "name", json!(next));
        self.append_log(
            json!({ "kind": "rename", "agentId": id, "previousName": previous, "name": next }),
        );
        self.commit(&format!("hive: rename {id}"));
        RenameResult {
            ok: true,
            name: Some(next.into()),
            error: None,
        }
    }

    /// Persist the agent's session id (the `--resume` key) when it changes. Best-effort.
    pub fn record_session(&self, agent_id: &str, session_id: &str) {
        let _g = self.op.lock();
        let Some(root) = self.root() else { return };
        if session_id.is_empty() {
            return;
        }
        let mut reg = self.read_registry();
        let Some(agent) = reg
            .get_mut("agents")
            .and_then(|a| a.get_mut(agent_id))
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        if agent.get("sessionId").and_then(Value::as_str) == Some(session_id) {
            return;
        }
        agent.insert("sessionId".into(), json!(session_id));
        agent.insert("lastSeen".into(), json!(now_ms()));
        if atomic_write_json(&join(&[root.as_str(), "registry.json"]), &reg).is_err() {
            return;
        }
        self.append_log(json!({ "kind": "session", "agentId": agent_id, "sessionId": session_id }));
        self.commit(&format!("hive: session {agent_id}"));
    }

    /// The last known session id of an agent.
    pub fn last_session(&self, agent_id: &str) -> Option<String> {
        let _g = self.op.lock();
        agent_str(&self.read_registry(), agent_id, "sessionId")
    }

    /// Directories a sandboxed agent may write besides its cwd: its agent folder and the
    /// hive root (+ caller extras), deduped in order.
    fn sandbox_writable_dirs(dir: &str, root: &str, extra: Option<&[String]>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for d in [dir.to_string(), root.to_string()]
            .into_iter()
            .chain(extra.unwrap_or(&[]).iter().cloned())
        {
            if !d.is_empty() && !out.contains(&d) {
                out.push(d);
            }
        }
        out
    }

    /// The per-session Claude Code settings: hooks through the shim, status line, sandbox,
    /// default MCP bundle. Key order is the original's.
    fn hook_settings(
        &self,
        shim: &str,
        cwd: &str,
        cfg: Option<&McpDefaultsMap>,
        theme: Option<Theme>,
        writable: &[String],
    ) -> Value {
        let cmd = self.node_run(shim);
        let entry = |matcher: Option<&str>| {
            let mut m = Map::new();
            if let Some(mt) = matcher {
                m.insert("matcher".into(), json!(mt));
            }
            m.insert(
                "hooks".into(),
                json!([{ "type": "command", "command": cmd }]),
            );
            Value::Object(m)
        };
        let mcp = Self::build_default_mcp_servers(cwd, cfg);
        let mut s = Map::new();
        if theme.is_some() {
            s.insert("theme".into(), json!("auto"));
        }
        if !mcp.is_empty() {
            s.insert("mcpServers".into(), Value::Object(mcp));
        }
        s.insert(
            "statusLine".into(),
            json!({ "type": "command", "command": format!("{cmd} --status"), "padding": 0 }),
        );
        if !writable.is_empty() {
            s.insert(
                "sandbox".into(),
                json!({ "enabled": true, "filesystem": { "allowWrite": writable } }),
            );
            s.insert(
                "permissions".into(),
                json!({ "additionalDirectories": writable }),
            );
        }
        s.insert(
            "hooks".into(),
            json!({
                "Stop": [entry(None)],
                "SubagentStop": [entry(None)],
                "PreToolUse": [entry(Some("*"))],
                "PostToolUse": [entry(Some("*"))],
                "UserPromptSubmit": [entry(None)],
                "Notification": [entry(None)],
                "SessionStart": [entry(None)],
                "PreCompact": [entry(None)],
                "PostCompact": [entry(None)]
            }),
        );
        Value::Object(s)
    }

    /// The per-agent `mcpServers` map: catalog ∩ consent, filesystem/git scoped to the cwd,
    /// ids namespaced `ereboard-<id>`; write/secret servers only on explicit consent.
    fn build_default_mcp_servers(cwd: &str, cfg: Option<&McpDefaultsMap>) -> Map<String, Value> {
        let mut out = Map::new();
        for e in MCP_CATALOG {
            let consented = cfg.and_then(|c| c.get(e.id)).map(|c| c.enabled);
            if !consented.unwrap_or(e.default_enabled) {
                continue;
            }
            if e.tier != McpTier::SafeReadonly && consented != Some(true) {
                continue;
            }
            let args: Vec<&str> = e
                .args
                .iter()
                .map(|a| if *a == "<cwd>" { cwd } else { a })
                .collect();
            let mut srv = Map::new();
            srv.insert("command".into(), json!(e.command));
            srv.insert("args".into(), json!(args));
            if let Some(env) = e.env {
                let m: Map<String, Value> =
                    env.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
                srv.insert("env".into(), Value::Object(m));
            }
            out.insert(format!("ereboard-{}", e.id), Value::Object(srv));
        }
        out
    }

    /// Refresh an agent's bundled skills from the app-resources `skills/` dir. Best-effort.
    fn copy_bundled_skills(src: &str, dest: &str) {
        fn copy_tree(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
            let entries: Vec<_> = std::fs::read_dir(from)?.collect::<Result<_, _>>()?;
            if entries.is_empty() {
                return Ok(());
            }
            std::fs::create_dir_all(to)?;
            for ent in entries {
                let ft = ent.file_type()?;
                let (s, d) = (ent.path(), to.join(ent.file_name()));
                if ft.is_dir() {
                    copy_tree(&s, &d)?;
                } else if ft.is_file() {
                    std::fs::copy(&s, &d)?;
                }
            }
            Ok(())
        }
        if !exists(src) {
            return;
        }
        if let Err(e) = copy_tree(std::path::Path::new(src), std::path::Path::new(dest)) {
            log::error!("[hive] copyBundledSkills failed: {e}");
        }
    }

    /// Drain an agent's inbox for the Stop hook (cursor-based: each message surfaces once).
    pub fn drain_for_stop(&self, agent_id: &str) -> Result<StopDrain, String> {
        let _g = self.op.lock();
        let no = StopDrain {
            block: false,
            reason: None,
        };
        let Some(root) = self.root() else {
            return Ok(no);
        };
        let dir = Self::agent_dir_in(&root, agent_id);
        if !exists(&dir) {
            return Ok(no);
        }
        let cursor_path = join(&[dir.as_str(), "cursor.json"]);
        let mut cursor = read_json(&cursor_path)
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({ "lastProcessed": null }));
        let last = cursor
            .get("lastProcessed")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let mut fresh: Vec<HiveMessage> = self
            .inbox(agent_id)
            .into_iter()
            .filter(|m| last.as_ref().is_none_or(|l| m.id.as_str() > l.as_str()))
            .collect();
        fresh.sort_by(|a, b| a.id.cmp(&b.id));
        let Some(newest) = fresh.last() else {
            return Ok(no);
        };
        cursor["lastProcessed"] = json!(newest.id);
        atomic_write_json(&cursor_path, &cursor)?;
        self.append_log(json!({ "kind": "drain", "agentId": agent_id, "count": fresh.len() }));

        let lines: Vec<String> = fresh
            .iter()
            .map(|m| format!("- [from {}, {}] {}: {}", m.from, m.act, m.subject, m.body))
            .collect();
        let reason = [
            format!("You have {} new hive message(s) in your inbox. Address them before finishing:", fresh.len()),
            lines.join("\n"),
            format!(
                "Open the files in {} for full detail, act on each, then move handled ones to {}. Reply via your outbox if a message requires it.",
                join(&[dir.as_str(), "inbox"]),
                join(&[dir.as_str(), "inbox", ".done"])
            ),
        ]
        .join("\n");
        Ok(StopDrain {
            block: true,
            reason: Some(reason),
        })
    }

    /// The system-prompt prefix of a spawn (see `texts::injected_prompt`).
    fn injected_prompt_for(
        &self,
        meta: &AgentMeta,
        dir: &str,
        root: &str,
    ) -> Result<String, String> {
        let god_name = if meta.is_po() {
            let reg = self.read_registry();
            let god_id = reg
                .get("godId")
                .and_then(Value::as_str)
                .unwrap_or("god")
                .to_string();
            shared::resolve_god_name(agent_str(&reg, &god_id, "name"))?
        } else {
            String::new()
        };
        let (rt, may) = {
            let c = self.cfg.lock();
            (c.runtime.clone(), c.may_spawn)
        };
        Ok(texts::injected_prompt(
            meta,
            dir,
            root,
            &god_name,
            rt.as_ref(),
            may,
        ))
    }

    // — messaging —

    /// Normalize a partial message (any JSON object) into a full `HiveMessage`.
    fn normalize(partial: &Value, from: &str) -> HiveMessage {
        let get = |k: &str| partial.get(k).filter(|v| !v.is_null());
        let act = MessageAct::parse(&s_or(get("act"), || "inform".into()));
        let hops = get("hops")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .clamp(0.0, HOP_CAP as f64) as i64;
        let requires_reply = match get("requires_reply") {
            Some(v) => truthy(Some(v)),
            None => matches!(
                act,
                MessageAct::Request | MessageAct::Query | MessageAct::Propose
            ),
        };
        HiveMessage {
            id: s_or(get("id"), || format!("{}-{}", stamp(), short_rand())),
            conversation: s_or(get("conversation"), || format!("conv-{}", short_rand())),
            in_reply_to: get("in_reply_to").map(|v| s_or(Some(v), String::new)),
            from: s_or(get("from"), || from.to_string()),
            to: s_or(get("to"), || "god".into()),
            act,
            subject: s_or(get("subject"), String::new),
            body: s_or(get("body"), String::new),
            hops,
            requires_reply,
            needs_human: get("needs_human").is_some_and(|v| truthy(Some(v))),
            created_at: s_or(get("created_at"), iso_now),
            kind: get("kind").and_then(Value::as_str).map(str::to_string),
        }
    }

    /// Atomically deliver into a recipient's inbox; `false` when it has none.
    fn deliver(&self, root: &str, msg: &HiveMessage, to_id: &str) -> Result<bool, String> {
        let inbox = join(&[Self::agent_dir_in(root, to_id).as_str(), "inbox"]);
        if !exists(&inbox) {
            return Ok(false);
        }
        atomic_write_json(&join(&[inbox.as_str(), &format!("{}.json", msg.id)]), msg)?;
        Ok(true)
    }

    /// One harness bounce to god: hop +1, subject rewritten, dropped past `HOP_CAP`.
    fn bounce_to_god(
        &self,
        root: &str,
        msg: &HiveMessage,
        god_id: &str,
        subject: String,
    ) -> Result<(), String> {
        let hops = msg.hops + 1;
        if hops > HOP_CAP {
            self.append_log(json!({ "kind": "drop", "reason": "hop-cap", "from": msg.from, "to": msg.to, "id": msg.id }));
            return Ok(());
        }
        let bounced = HiveMessage {
            hops,
            to: god_id.to_string(),
            subject,
            ..msg.clone()
        };
        self.deliver(root, &bounced, god_id)?;
        Ok(())
    }

    /// Inject a message directly (orchestrator / UI / tests). `partial` is a JSON object
    /// with any subset of the `HiveMessage` fields.
    pub fn send(&self, partial: &Value, from: &str) -> Result<HiveMessage, String> {
        let _g = self.op.lock();
        let msg = Self::normalize(partial, from);
        self.route_message(&msg)?;
        self.commit(&format!("hive: msg {}→{} ({})", msg.from, msg.to, msg.act));
        Ok(msg)
    }

    /// Plan topics of a PO, newest slug first.
    pub fn po_plans(&self, po_id: &str) -> Vec<PoPlan> {
        if !valid_plan_slug(po_id) {
            return vec![];
        }
        let Some(root) = self.root() else {
            return vec![];
        };
        let dir = join(&[Self::agent_dir_in(&root, po_id).as_str(), "plans"]);
        let Ok(rd) = std::fs::read_dir(&dir) else {
            return vec![];
        };
        let mut slugs: Vec<String> = rd
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|s| valid_plan_slug(s))
            .collect();
        slugs.sort_by(|a, b| b.cmp(a));
        slugs
            .into_iter()
            .map(|slug| {
                let d = join(&[dir.as_str(), slug.as_str()]);
                let spec = join(&[d.as_str(), "spec.md"]);
                let plan = join(&[d.as_str(), "plan.md"]);
                let title_of = |p: &str| {
                    std::fs::read_to_string(p).ok().and_then(|t| {
                        t.lines()
                            .find_map(|l| l.strip_prefix("# "))
                            .map(strip_plan_prefix)
                            .filter(|l| !l.is_empty())
                    })
                };
                let title = title_of(&plan)
                    .or_else(|| title_of(&spec))
                    .unwrap_or_else(|| slug.clone());
                let sent_at = read_json(&join(&[d.as_str(), "handoff.json"]))
                    .and_then(|v| v.get("sentAt").and_then(Value::as_str).map(str::to_string));
                PoPlan {
                    title,
                    spec_path: exists(&spec).then_some(spec),
                    plan_path: exists(&plan).then_some(plan),
                    sent_at,
                    slug,
                }
            })
            .collect()
    }

    /// Content of a plan topic's `spec.md` / `plan.md`; `None` on a forged slug or name.
    pub fn po_plan_file(&self, po_id: &str, slug: &str, which: &str) -> Option<String> {
        if !valid_plan_slug(po_id) || !valid_plan_slug(slug) || !matches!(which, "spec" | "plan") {
            return None;
        }
        let root = self.root()?;
        let p = join(&[
            Self::agent_dir_in(&root, po_id).as_str(),
            "plans",
            slug,
            &format!("{which}.md"),
        ]);
        std::fs::read_to_string(p).ok()
    }

    /// Send the approved plan to god, then record the handoff next to the plan.
    pub fn send_plan_handoff(&self, po_id: &str, slug: &str) -> Result<HiveMessage, String> {
        let root = self.root().ok_or_else(|| "hive disabled".to_string())?;
        if !agent_flag(&self.read_registry(), po_id, "isPo") {
            return Err("not a PO".into());
        }
        if !valid_plan_slug(slug) {
            return Err("invalid plan slug".into());
        }
        let d = join(&[Self::agent_dir_in(&root, po_id).as_str(), "plans", slug]);
        let plan = join(&[d.as_str(), "plan.md"]);
        let spec = join(&[d.as_str(), "spec.md"]);
        if !exists(&plan) {
            return Err("no plan.md for this topic".into());
        }
        let title = self
            .po_plans(po_id)
            .into_iter()
            .find(|p| p.slug == slug)
            .map(|p| p.title)
            .unwrap_or_else(|| slug.to_string());
        let spec_line = if exists(&spec) { spec } else { "none".into() };
        let body = format!(
            "PLAN HANDOFF from the PO, approved by the human.\nPlan: {plan}\nSpec: {spec_line}\nApply your plan-handoff rule: review it against the live floor, keep its split by default, then create the cards and dispatch."
        );
        let msg = self.send(
            &json!({"to": "god", "act": "request", "requires_reply": false,
                "kind": "plan-handoff", "subject": format!("Plan: {title}"), "body": body}),
            po_id,
        )?;
        // The message is already out: a failed record must not look like a failed send.
        match write_json(
            &join(&[d.as_str(), "handoff.json"]),
            &json!({"sentAt": iso_now(), "messageId": msg.id}),
        ) {
            Ok(()) => self.commit(&format!("hive: plan handoff {po_id}/{slug}")),
            Err(e) => self.append_log(
                json!({ "kind": "handoff-record-failed", "agentId": po_id, "slug": slug, "error": e }),
            ),
        }
        Ok(msg)
    }

    fn route_message(&self, msg: &HiveMessage) -> Result<(), String> {
        let Some(root) = self.root() else {
            // The original would throw on `this.root()!`; there is no hive to route into.
            return Err("hive disabled".into());
        };
        let reg = self.read_registry();
        let god_id = reg
            .get("godId")
            .and_then(Value::as_str)
            .unwrap_or("god")
            .to_string();
        let resolve_to = |to: &str| {
            if to == "human" || to == "god" {
                god_id.clone()
            } else {
                to.to_string()
            }
        };
        let targets: Vec<String> = if msg.to == "broadcast" {
            let agents = reg.get("agents").cloned().unwrap_or_else(|| json!({}));
            shared::select_broadcast_targets(agents, msg.from.clone())?
        } else {
            vec![resolve_to(&msg.to)]
                .into_iter()
                .filter(|t| *t != msg.from)
                .collect()
        };
        let mut delivered: Vec<String> = Vec::new();
        for t in &targets {
            if agent_flag(&reg, t, "isPo") {
                let subject = format!(
                    "[bounced — \"{t}\" is the PO (design partner, not a worker); route work to a real agent] {}",
                    msg.subject
                );
                self.bounce_to_god(&root, msg, &god_id, subject)?;
                continue;
            }
            if *t != god_id && agent_flag(&reg, t, "archived") {
                if self.deliver(&root, msg, t)? {
                    delivered.push(t.clone());
                }
                self.append_log(json!({ "kind": "archived-recipient", "from": msg.from, "to": t, "id": msg.id, "act": msg.act }));
                let sender_live =
                    agent_of(&reg, &msg.from).is_some() && !agent_flag(&reg, &msg.from, "archived");
                if msg.requires_reply && sender_live {
                    let notice = Self::normalize(
                        &json!({
                            "to": msg.from,
                            "act": "inform",
                            "in_reply_to": msg.id,
                            "conversation": msg.conversation,
                            "hops": msg.hops + 1,
                            "requires_reply": false,
                            "subject": format!("[no one is there to answer — \"{t}\" is archived] {}", msg.subject),
                            "body": format!(
                                "Your {} to {t} was filed in its inbox, but {t} has no live terminal (archived), so it will only be read if {t} is restored or re-hired under the same id. If you need this done now, route it to an agent on the live roster or hire one.",
                                msg.act
                            )
                        }),
                        "system",
                    );
                    self.route_message(&notice)?;
                }
                continue;
            }
            let provider = agent_str(&reg, t, "provider");
            if *t != god_id && !shared::can_receive_inbox(provider.clone())? {
                if self.emit_terminal_handoff(msg, t) {
                    delivered.push(t.clone());
                } else {
                    let engine = provider.unwrap_or_else(|| "a hookless CLI".into());
                    let subject = format!(
                        "[undeliverable — \"{t}\" runs {engine} and the terminal handoff failed (renderer unavailable); relay this to it] {}",
                        msg.subject
                    );
                    self.bounce_to_god(&root, msg, &god_id, subject)?;
                }
                continue;
            }
            if self.deliver(&root, msg, t)? {
                delivered.push(t.clone());
                continue;
            }
            self.append_log(json!({ "kind": "drop", "reason": "no-inbox", "from": msg.from, "to": t, "id": msg.id }));
            if *t != god_id {
                let subject = format!(
                    "[undeliverable — no agent \"{t}\" on this floor; check the id against the roster] {}",
                    msg.subject
                );
                self.bounce_to_god(&root, msg, &god_id, subject)?;
            }
        }
        self.append_log(json!({
            "kind": "message", "from": msg.from, "to": msg.to, "act": msg.act,
            "subject": msg.subject, "id": msg.id, "delivered": delivered
        }));
        self.emit(
            "hive:message",
            json!({
                "id": msg.id, "from": msg.from, "to": msg.to, "act": msg.act, "subject": msg.subject,
                "targets": targets, "needsHuman": msg.to == "human"
            }),
        );
        let observer = self.cfg.lock().routed_observer.clone();
        if let Some(cb) = observer {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cb(msg, &targets)));
        }
        Ok(())
    }

    /// Hand direct mail for a hookless provider to the renderer as a terminal work order.
    fn emit_terminal_handoff(&self, msg: &HiveMessage, target_id: &str) -> bool {
        let delivered = self.emit(
            "hive:terminalHandoff",
            json!({
                "id": msg.id, "from": msg.from, "to": target_id, "act": msg.act, "subject": msg.subject,
                "body": msg.body, "requiresReply": msg.requires_reply, "createdAt": msg.created_at
            }),
        );
        self.append_log(json!({
            "kind": "terminal-handoff", "from": msg.from, "to": target_id, "act": msg.act,
            "subject": msg.subject, "id": msg.id, "delivered": delivered
        }));
        delivered
    }

    // — router: drain outboxes → inboxes —

    /// Poll-based router on a background thread (cheap and robust vs fs watchers).
    /// A std thread rather than a tokio task: it must run whether or not the caller is
    /// inside a runtime, and `route_once` is blocking file + git work anyway.
    pub fn start_router(self: &Arc<Self>, interval_ms: u64) {
        let mut slot = self.router.lock();
        if slot.is_some() || !self.enabled() {
            return;
        }
        let (tx, rx) = mpsc::channel::<()>();
        let weak = Arc::downgrade(self);
        let handle = std::thread::spawn(move || {
            loop {
                match rx.recv_timeout(Duration::from_millis(interval_ms)) {
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    _ => return,
                }
                let Some(hive) = weak.upgrade() else { return };
                let _ =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hive.route_once()));
            }
        });
        *slot = Some(Router { stop: tx, handle });
    }

    pub fn stop_router(&self) {
        if let Some(r) = self.router.lock().take() {
            let _ = r.stop.send(());
            if r.handle.thread().id() != std::thread::current().id() {
                let _ = r.handle.join();
            }
        }
    }

    /// One router pass: every agent's outbox `.json` is routed and archived to `.sent/`.
    pub fn route_once(&self) -> Result<usize, String> {
        let _g = self.op.lock();
        let Some(root) = self.root() else {
            return Ok(0);
        };
        let agents_dir = join(&[root.as_str(), "agents"]);
        if !exists(&agents_dir) {
            return Ok(0);
        }
        let mut routed = 0;
        let reg = self.read_registry();
        for id in read_dir_names(&agents_dir).map_err(|e| e.to_string())? {
            let outbox = join(&[agents_dir.as_str(), id.as_str(), "outbox"]);
            if !exists(&outbox) {
                continue;
            }
            let is_po = agent_flag(&reg, &id, "isPo");
            for f in read_dir_names(&outbox).map_err(|e| e.to_string())? {
                if !f.ends_with(".json") {
                    continue;
                }
                let full = join(&[outbox.as_str(), f.as_str()]);
                let sent = |name: &str| join(&[outbox.as_str(), ".sent", name]);
                if is_po {
                    // The PO is a design partner: its mail is never delivered.
                    let _ = std::fs::rename(&full, sent(&format!("refused-{f}")));
                    self.append_log(json!({ "kind": "po-outbox-refused", "from": id, "file": f }));
                    continue;
                }
                let quarantine = || {
                    let _ = std::fs::rename(&full, sent(&format!("bad-{f}")));
                };
                let step = (|| -> Result<bool, String> {
                    let raw = std::fs::read_to_string(&full).map_err(|e| e.to_string())?;
                    let partial: Value = match serde_json::from_str(&raw) {
                        Ok(v) => v,
                        Err(_) => {
                            let repaired = repair_json_strings(&raw);
                            let parsed = if repaired.changed {
                                serde_json::from_str::<Value>(&repaired.text).ok()
                            } else {
                                None
                            };
                            let Some(parsed) = parsed else {
                                self.append_log(json!({ "kind": "drop", "reason": "malformed-json", "from": id, "file": f }));
                                quarantine();
                                self.notify_undeliverable(&id, &f);
                                return Ok(false);
                            };
                            let tags: Vec<&str> =
                                repaired.repairs.iter().map(OutboxRepair::as_str).collect();
                            self.append_log(json!({ "kind": "outbox-repair", "from": id, "file": f, "repair": tags.join("+") }));
                            parsed
                        }
                    };
                    // `null` made the original's normalize throw (`null.act`): quarantined
                    // silently, like any other throw in this loop.
                    if partial.is_null() {
                        return Err("null message".into());
                    }
                    let mut msg = Self::normalize(&partial, &id);
                    msg.from = id.clone(); // sender is authoritative: the owning directory
                    self.route_message(&msg)?;
                    std::fs::rename(&full, sent(&f)).map_err(|e| e.to_string())?;
                    Ok(true)
                })();
                match step {
                    Ok(true) => routed += 1,
                    Ok(false) => {}
                    Err(_) => quarantine(),
                }
            }
        }
        if routed > 0 {
            self.commit(&format!("hive: routed {routed} message(s)"));
        }
        Ok(routed)
    }

    /// Tell an agent one of its outbox files was quarantined (lands in its own inbox).
    fn notify_undeliverable(&self, agent_id: &str, file: &str) {
        if agent_of(&self.read_registry(), agent_id).is_none() {
            return;
        }
        let body = [
            format!("Your outbox file `{file}` could not be parsed as JSON, so it was NOT delivered to anyone."),
            format!("It was moved to `outbox/.sent/bad-{file}`."),
            "Write the message again as a NEW file in your outbox. Generate it with a JSON serializer".into(),
            "(e.g. `node -e \"fs.writeFileSync(p, JSON.stringify(msg))\"` or `ConvertTo-Json`) rather than by hand,".into(),
            "and write file paths with forward slashes (C:/Users/...) or doubled backslashes.".into(),
        ]
        .join("\n");
        let notice = Self::normalize(
            &json!({
                "to": agent_id,
                "act": "inform",
                "subject": format!("Message NOT delivered: outbox/{file} is not valid JSON"),
                "body": body,
                "requires_reply": false
            }),
            "system",
        );
        let _ = self.route_message(&notice);
    }

    // — read helpers (for IPC / UI) —

    /// `registry.json` as raw JSON (`{ godId, agents }`), the default when unreadable.
    fn read_registry(&self) -> Value {
        let Some(root) = self.root() else {
            return default_registry();
        };
        let mut v = read_json(&join(&[root.as_str(), "registry.json"]))
            .filter(Value::is_object)
            .unwrap_or_else(default_registry);
        if !v.get("agents").is_some_and(Value::is_object) {
            v["agents"] = json!({});
        }
        v
    }

    /// `registry.json` as JSON, exactly as on disk (what the renderer gets).
    pub fn registry_json(&self) -> Value {
        let _g = self.op.lock();
        self.read_registry()
    }

    /// Typed view of `registry.json`.
    pub fn registry(&self) -> Registry {
        let reg = self.registry_json();
        let agents = agents_of(&reg)
            .map(|a| {
                a.iter()
                    .filter_map(|(k, v)| {
                        serde_json::from_value::<RegistryAgent>(v.clone())
                            .ok()
                            .map(|ra| (k.clone(), ra))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Registry {
            god_id: reg.get("godId").and_then(Value::as_str).map(str::to_string),
            agents,
        }
    }

    pub fn board(&self) -> String {
        let _g = self.op.lock();
        self.root()
            .and_then(|r| std::fs::read_to_string(join(&[r.as_str(), "board.md"])).ok())
            .unwrap_or_default()
    }

    /// The raw task ledger (`{ tasks: [...] }`).
    pub fn tasks(&self) -> Value {
        let _g = self.op.lock();
        let fallback = || json!({ "tasks": [] });
        match self.root() {
            Some(r) => read_json(&join(&[r.as_str(), "tasks.json"])).unwrap_or_else(fallback),
            None => fallback(),
        }
    }

    /// Persist the ledger, MERGING by card id (unmentioned fields keep their disk value;
    /// membership is the incoming list).
    pub fn write_tasks(&self, tasks: &[Value]) -> Result<(), String> {
        let _g = self.op.lock();
        let Some(root) = self.root() else {
            return Ok(());
        };
        self.ensure_hive()?;
        let path = join(&[root.as_str(), "tasks.json"]);
        let current = read_json(&path).unwrap_or_else(|| json!({ "tasks": [] }));
        let existing = current.get("tasks").cloned().unwrap_or(Value::Null);
        let merged: Vec<Value> = shared::merge_task_ledger(existing, Value::Array(tasks.to_vec()))?
            .into_iter()
            .map(crate::js_value::strip_undefined)
            .collect();
        let count = merged.len();
        write_json(&path, &json!({ "tasks": merged }))?;
        self.append_log(json!({ "kind": "tasks", "count": count }));
        self.commit(&format!("hive: tasks ({count})"));
        Ok(())
    }

    fn task_list(&self) -> Vec<Value> {
        self.tasks()
            .get("tasks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    /// Patch one card against the latest on-disk ledger. `false` for an unknown card.
    pub fn patch_task(&self, id: &str, patch: &Value) -> Result<bool, String> {
        let _g = self.op.lock();
        let tasks = self.task_list();
        let Some(index) = tasks
            .iter()
            .position(|t| t.get("id").and_then(Value::as_str) == Some(id))
        else {
            return Ok(false);
        };
        let mut next = tasks.clone();
        let mut card = tasks[index].as_object().cloned().unwrap_or_default();
        if let Some(p) = patch.as_object() {
            for (k, v) in p {
                card.insert(k.clone(), v.clone());
            }
        }
        card.insert("id".into(), json!(id));
        next[index] = Value::Object(card);
        self.write_tasks(&next)?;
        Ok(true)
    }

    /// Delete only the named card. `false` when absent.
    pub fn delete_task(&self, id: &str) -> Result<bool, String> {
        let _g = self.op.lock();
        let tasks = self.task_list();
        let next: Vec<Value> = tasks
            .iter()
            .filter(|t| t.get("id").and_then(Value::as_str) != Some(id))
            .cloned()
            .collect();
        if next.len() == tasks.len() {
            return Ok(false);
        }
        self.write_tasks(&next)?;
        Ok(true)
    }

    pub fn memory(&self, id: &str) -> String {
        let _g = self.op.lock();
        self.root()
            .and_then(|r| {
                std::fs::read_to_string(join(&[Self::agent_dir_in(&r, id).as_str(), "memory.md"]))
                    .ok()
            })
            .unwrap_or_default()
    }

    /// Pending inbox messages (sorted by file name). Files that do not parse as a message
    /// are skipped.
    pub fn inbox(&self, id: &str) -> Vec<HiveMessage> {
        let _g = self.op.lock();
        match self.root() {
            Some(r) => Self::list_messages(&join(&[Self::agent_dir_in(&r, id).as_str(), "inbox"])),
            None => Vec::new(),
        }
    }

    /// Messages the agent authored (live outbox files; sent ones sit in outbox/.sent).
    pub fn outbox(&self, id: &str) -> Vec<HiveMessage> {
        let _g = self.op.lock();
        match self.root() {
            Some(r) => Self::list_messages(&join(&[Self::agent_dir_in(&r, id).as_str(), "outbox"])),
            None => Vec::new(),
        }
    }

    /// Count undrained inbox messages.
    pub fn inbox_backlog(&self, id: &str) -> usize {
        let _g = self.op.lock();
        let Some(r) = self.root() else { return 0 };
        read_dir_names(&join(&[Self::agent_dir_in(&r, id).as_str(), "inbox"]))
            .map(|n| n.iter().filter(|f| f.ends_with(".json")).count())
            .unwrap_or(0)
    }

    /// Look up messages of an agent's inbox by id, pending or handled, widening step by step:
    /// the inbox and its sub-folders, every outbox/.sent, every inbox/outbox, then the log
    /// (title only). Returns the messages as found on disk (JSON), in the order asked.
    pub fn inbox_messages_by_id(&self, agent_id: &str, ids: &[String]) -> Vec<Value> {
        let _g = self.op.lock();
        let token = regex::Regex::new(r"^[A-Za-z0-9_.:-]{1,200}$").ok();
        let mut wanted: Vec<String> = Vec::new();
        for x in ids {
            if !wanted.contains(x) {
                wanted.push(x.clone());
            }
        }
        let mut wanted: Vec<String> = wanted
            .into_iter()
            .filter(|x| token.as_ref().is_some_and(|re| re.is_match(x)))
            .collect();
        wanted.truncate(50);
        let Some(root) = self.root() else {
            return Vec::new();
        };
        if wanted.is_empty() {
            return Vec::new();
        }
        let mut found: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
        let read = |fp: &str| -> Option<Value> {
            std::fs::read_to_string(fp)
                .ok()
                .and_then(|r| serde_json::from_str(&r).ok())
        };
        fn keep(found: &mut std::collections::HashMap<String, Value>, m: Option<Value>, id: &str) {
            if let Some(m) = m
                && !found.contains_key(id)
            {
                let mut obj = m.as_object().cloned().unwrap_or_default();
                obj.insert("id".into(), json!(id));
                found.insert(id.to_string(), Value::Object(obj));
            }
        }
        let missing = |found: &std::collections::HashMap<String, Value>| -> Vec<String> {
            wanted
                .iter()
                .filter(|x| !found.contains_key(*x))
                .cloned()
                .collect()
        };
        let search = |found: &mut std::collections::HashMap<String, Value>, dirs: &[String]| {
            for id in missing(found) {
                for d in dirs {
                    let fp = join(&[d.as_str(), &format!("{id}.json")]);
                    if exists(&fp) {
                        keep(found, read(&fp), &id);
                        if found.contains_key(&id) {
                            break;
                        }
                    }
                }
            }
            for d in dirs {
                let mut left: Vec<String> = missing(found);
                if left.is_empty() {
                    return;
                }
                let Ok(names) = read_dir_names(d) else {
                    continue;
                };
                let files: Vec<String> =
                    names.into_iter().filter(|f| f.ends_with(".json")).collect();
                let start = files.len().saturating_sub(1000);
                for f in &files[start..] {
                    let m = read(&join(&[d.as_str(), f.as_str()]));
                    let mid = m
                        .as_ref()
                        .and_then(|v| v.get("id"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    if let Some(mid) = mid.filter(|i| !i.is_empty() && left.contains(i)) {
                        keep(found, m, &mid);
                        left.retain(|x| *x != mid);
                        if left.is_empty() {
                            break;
                        }
                    }
                }
            }
        };

        let inbox = join(&[Self::agent_dir_in(&root, agent_id).as_str(), "inbox"]);
        let mut dirs = vec![inbox.clone()];
        dirs.extend(subdirs(&inbox));
        search(&mut found, &dirs);
        let agents_root = join(&[root.as_str(), "agents"]);
        if !missing(&found).is_empty() {
            let sent: Vec<String> = subdirs(&agents_root)
                .into_iter()
                .map(|a| join(&[a.as_str(), "outbox", ".sent"]))
                .filter(|d| exists(d))
                .collect();
            search(&mut found, &sent);
        }
        if !missing(&found).is_empty() {
            let agents = subdirs(&agents_root);
            let ib: Vec<String> = agents
                .iter()
                .map(|a| join(&[a.as_str(), "inbox"]))
                .collect();
            let mut all: Vec<String> = ib.clone();
            all.extend(ib.iter().flat_map(|d| subdirs(d)));
            all.extend(agents.iter().map(|a| join(&[a.as_str(), "outbox"])));
            let all: Vec<String> = all.into_iter().filter(|d| exists(d)).collect();
            search(&mut found, &all);
        }
        if !missing(&found).is_empty() {
            let mut left = missing(&found);
            if let Ok(text) = std::fs::read_to_string(join(&[root.as_str(), "log.jsonl"])) {
                for line in text.split('\n').rev() {
                    if left.is_empty() {
                        break;
                    }
                    if line.is_empty() || !line.contains("\"message\"") {
                        continue;
                    }
                    let Ok(ev) = serde_json::from_str::<Value>(line) else {
                        continue;
                    };
                    let id = ev
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if ev.get("kind").and_then(Value::as_str) != Some("message")
                        || !left.contains(&id)
                    {
                        continue;
                    }
                    left.retain(|x| *x != id);
                    let st = |k: &str| match ev.get(k) {
                        None | Some(Value::Null) => String::new(),
                        v => js_string(v),
                    };
                    let mut m = Map::new();
                    m.insert("id".into(), json!(id));
                    m.insert("from".into(), json!(st("from")));
                    m.insert("to".into(), json!(st("to")));
                    if let Some(act) = ev.get("act") {
                        m.insert("act".into(), act.clone());
                    }
                    m.insert("subject".into(), json!(st("subject")));
                    m.insert("body".into(), json!(""));
                    let created = ev
                        .get("ts")
                        .and_then(Value::as_f64)
                        .map(|t| iso_of_ms(t as i64))
                        .unwrap_or_default();
                    m.insert("created_at".into(), json!(created));
                    keep(&mut found, Some(Value::Object(m)), &id);
                }
            }
        }
        wanted
            .iter()
            .filter_map(|x| found.get(x).cloned())
            .collect()
    }

    /// Write the live fleet snapshot the orchestrator reads (`fleet.json`). Best-effort.
    pub fn write_fleet_snapshot(&self, snapshot: &Value) {
        let _g = self.op.lock();
        if let Some(r) = self.root() {
            let _ = std::fs::write(join(&[r.as_str(), "fleet.json"]), pretty(snapshot));
        }
    }

    /// Is this agent the hive's god/orchestrator?
    pub fn is_god(&self, agent_id: &str) -> bool {
        let reg = self.registry_json();
        reg.get("godId").and_then(Value::as_str) == Some(agent_id)
            || agent_flag(&reg, agent_id, "isGod")
    }

    /// One-line LIVE ROSTER built from `fleet.json`, injected into god's context. `ctx_of`
    /// layers the live context-window occupancy. `None` when there is nothing to say.
    pub fn roster_context(&self, ctx_of: Option<CtxOf<'_>>) -> Option<String> {
        let _g = self.op.lock();
        let root = self.root()?;
        let fleet_path = join(&[root.as_str(), "fleet.json"]);
        let raw = std::fs::read_to_string(&fleet_path).ok()?;
        let snap: Value = serde_json::from_str(&raw).ok()?;
        let agents: Vec<Value> = snap
            .get("agents")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if agents.is_empty() {
            return None;
        }
        let ago = |s: Option<f64>| -> String {
            match s {
                None => "unknown".into(),
                Some(s) if s < 90.0 => format!("{}s ago", js_number(s)),
                Some(s) if s < 5400.0 => format!("{}m ago", js_number(js_round(s / 60.0))),
                Some(s) => format!("{}h ago", js_number(js_round(s / 3600.0))),
            }
        };
        const MAX: usize = 24;
        let shown = &agents[..agents.len().min(MAX)];
        let mut any_ctx = false;
        let mut any_hold = false;
        let mut rows: Vec<String> = Vec::new();
        for a in shown {
            // A non-object row made the original throw → no injection.
            let a = a.as_object()?;
            let id = js_string(a.get("id"));
            let role = match a.get("role") {
                None | Some(Value::Null) => "agent".to_string(),
                v => js_string(v),
            };
            let last = a.get("lastActiveSecAgo").and_then(Value::as_f64);
            let mut bits = vec![
                role,
                match last {
                    Some(s) => format!("active {}", ago(Some(s))),
                    None => "no activity yet".into(),
                },
            ];
            if truthy(a.get("inboxBacklog")) {
                bits.push(format!("inbox {}", js_string(a.get("inboxBacklog"))));
            }
            if truthy(a.get("isGod")) {
                bits.push("you".into());
            }
            if truthy(a.get("onHold")) {
                bits.push("ON HOLD — 1:1 with the human".into());
                any_hold = true;
            }
            if let Some(cw) = ctx_of.and_then(|f| f(&id))
                && cw.limit > 0.0
            {
                let pct = js_round(cw.tokens / cw.limit * 100.0).clamp(0.0, 100.0);
                bits.push(format!("ctx {}%", js_number(pct)));
                any_ctx = true;
            }
            let name = if truthy(a.get("name")) {
                format!(" \"{}\"", js_string(a.get("name")))
            } else {
                String::new()
            };
            rows.push(format!("{id}{name} ({})", bits.join(", ")));
        }
        let more = if agents.len() > shown.len() {
            format!(" +{} more", agents.len() - shown.len())
        } else {
            String::new()
        };
        let age = match snap.get("ts").and_then(Value::as_f64) {
            Some(ts) => ago(Some(js_round((now_ms() as f64 - ts) / 1000.0))),
            None => "unknown".into(),
        };
        let mut out = format!(
            "[LIVE ROSTER — auto-injected from {fleet_path}, snapshot {age}] {} ACTIVE agent(s): {}.{more} ",
            agents.len(),
            rows.join("; ")
        );
        out.push_str("This is the CURRENT floor and it SUPERSEDES any roster earlier in this conversation — ");
        out.push_str("agents you remember that are absent here have been archived or killed, so do not message them. ");
        if any_ctx {
            out.push_str("`ctx NN%` = live window occupancy; absent = not yet reported (unknown, not empty). ");
        }
        if any_hold {
            out.push_str("An agent marked `ON HOLD — 1:1 with the human` is UNAVAILABLE: the human is working ");
            out.push_str("with them directly. Do NOT message them, do NOT dispatch to them, and do NOT count ");
            out.push_str("them when picking an owner. Route to someone else, or say the work is waiting. They ");
            out.push_str("are still running and their terminal is alive, so this is not a reason to archive ");
            out.push_str(
                "them or spawn a replacement. The human flips it off when they are done. ",
            );
        }
        out.push_str("Route work to someone on this list before spawning anyone new.");
        Some(out)
    }

    /// The last `n` log events (unparseable lines come back as `{ raw }`).
    pub fn log_tail(&self, n: usize) -> Vec<Value> {
        let _g = self.op.lock();
        let Some(root) = self.root() else {
            return Vec::new();
        };
        let Ok(text) = std::fs::read_to_string(join(&[root.as_str(), "log.jsonl"])) else {
            return Vec::new();
        };
        let lines: Vec<&str> = text.trim().split('\n').filter(|l| !l.is_empty()).collect();
        let start = lines.len().saturating_sub(n);
        lines[start..]
            .iter()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|_| json!({ "raw": l })))
            .collect()
    }

    fn list_messages(dir: &str) -> Vec<HiveMessage> {
        let Ok(names) = read_dir_names(dir) else {
            return Vec::new();
        };
        names
            .iter()
            .filter(|f| f.ends_with(".json"))
            .filter_map(|f| {
                let raw = std::fs::read_to_string(join(&[dir, f.as_str()])).ok()?;
                serde_json::from_str::<HiveMessage>(&raw).ok()
            })
            .collect()
    }

    /// Record an abnormal process exit: structured fields in log.jsonl, the raw tail in a
    /// gitignored 0600 file under crashes/. A clean exit records nothing.
    pub fn record_agent_exit(&self, agent_id: &str, info: &AgentExitInfo) {
        let _g = self.op.lock();
        let Some(root) = self.root() else { return };
        let abnormal =
            info.signal.is_some_and(|s| s != 0) || info.exit_code.is_some_and(|c| c != 0);
        if !abnormal {
            return;
        }
        let mut tail_path: Option<String> = None;
        if let Some(tail) = info.tail.as_deref().filter(|t| !t.is_empty()) {
            let dir = join(&[root.as_str(), "crashes"]);
            if std::fs::create_dir_all(&dir).is_ok() {
                let stamp = iso_now().replace([':', '.'], "-");
                let safe_id: String = agent_id
                    .chars()
                    .flat_map(|c| {
                        let ok = c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
                        // The JS regex replaced per UTF-16 unit: an astral char became "__".
                        let n = if ok { 0 } else { c.len_utf16() };
                        std::iter::repeat_n('_', n).chain(if ok { Some(c) } else { None })
                    })
                    .collect();
                let p = join(&[dir.as_str(), &format!("{stamp}-{safe_id}.log")]);
                let opt = |v: Option<i64>| {
                    v.map(|x| x.to_string())
                        .unwrap_or_else(|| "undefined".into())
                };
                let mut header = vec![
                    format!("agent:    {agent_id}"),
                    format!("exitCode: {}", opt(info.exit_code)),
                    format!("signal:   {}", opt(info.signal)),
                ];
                if let Some(cmd) = info.command.as_deref().filter(|c| !c.is_empty()) {
                    header.push(format!("command:  {cmd}"));
                }
                header.push(format!("captured: {}", iso_now()));
                header.push(format!(
                    "--- last {} bytes of pty output ---",
                    tail.encode_utf16().count()
                ));
                // The trailing '' of the original was dropped by its filter(Boolean): the tail
                // follows the header with no newline (kept as is).
                let text = format!("{}{tail}", header.join("\n"));
                if write_private(&p, &text).is_ok() {
                    tail_path = Some(p);
                    prune_crash_logs(&dir);
                }
            }
        }
        self.append_log(json!({
            "kind": "agent-exit", "agentId": agent_id, "exitCode": info.exit_code,
            "signal": info.signal, "abnormal": true, "tailPath": tail_path
        }));
    }

    // — log —

    /// Append `{ ts, ...event }` to log.jsonl. Best-effort.
    pub fn append_log(&self, event: Value) {
        let Some(root) = self.root() else { return };
        let mut line = Map::new();
        line.insert("ts".into(), json!(now_ms()));
        if let Value::Object(m) = event {
            for (k, v) in m {
                line.insert(k, v);
            }
        }
        let text = format!(
            "{}\n",
            serde_json::to_string(&Value::Object(line)).unwrap_or_default()
        );
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(join(&[root.as_str(), "log.jsonl"]))
        {
            let _ = f.write_all(text.as_bytes());
        }
    }

    // — git (single committer, retry + stale-lock recovery) —

    /// Once per instance: refresh every agent's .gitignore and drop tracked `.codex` paths
    /// from the index (files stay on disk).
    fn untrack_codex_homes(&self, root: &str) {
        {
            let mut c = self.cfg.lock();
            if c.untracked_codex_homes {
                return;
            }
            c.untracked_codex_homes = true;
        }
        let agents_dir = join(&[root, "agents"]);
        if !exists(&agents_dir) {
            return;
        }
        if let Ok(ids) = read_dir_names(&agents_dir) {
            for id in ids {
                ensure_agent_gitignore(&join(&[agents_dir.as_str(), id.as_str()]));
            }
        }
        let tracked = git(&["ls-files", "--", "agents/*/.codex"], root);
        if !tracked.ok || tracked.out.trim().is_empty() {
            return;
        }
        git(
            &[
                "rm",
                "-r",
                "--cached",
                "-q",
                "--ignore-unmatch",
                "--",
                "agents/*/.codex",
            ],
            root,
        );
        log::warn!("[hive] untracked previously-committed Codex homes from the hive repo");
    }

    /// Commit all hive changes. No-op if there is nothing staged.
    pub fn commit(&self, message: &str) {
        let _g = self.op.lock();
        let Some(root) = self.root() else { return };
        if !exists(&join(&[root.as_str(), ".git"])) {
            return;
        }
        self.untrack_codex_homes(&root);
        for attempt in 0..5u64 {
            Self::clear_stale_lock(&root);
            let add = git(&["add", "-A"], &root);
            let commit = git(&["commit", "-q", "-m", message], &root);
            if commit.ok {
                return;
            }
            let all = format!("{}{}", commit.out, commit.err).to_lowercase();
            if all.contains("nothing to commit") {
                return;
            }
            if !add.ok || commit.err.to_lowercase().contains("index.lock") {
                std::thread::sleep(Duration::from_millis(50 * (attempt + 1)));
                continue;
            }
            let why = if commit.err.is_empty() {
                &commit.out
            } else {
                &commit.err
            };
            log::warn!(
                "[hive] commit gave up after {} attempts: {why}",
                attempt + 1
            );
            return;
        }
        log::warn!("[hive] commit gave up after 5 attempts");
    }

    fn clear_stale_lock(root: &str) {
        const STALE_THRESHOLD_MS: f64 = 10_000.0;
        for lock in ["index.lock", "HEAD.lock"] {
            let path = join(&[root, ".git", lock]);
            if exists(&path)
                && mtime_ms(&path).is_some_and(|m| now_ms() as f64 - m > STALE_THRESHOLD_MS)
            {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

impl Drop for HiveManager {
    fn drop(&mut self) {
        if let Some(r) = self.router.get_mut().take() {
            let _ = r.stop.send(());
        }
    }
}

/// Delete a generated file that must not outlive its source; a missing one is fine.
fn remove_stale(path: &str) {
    match std::fs::remove_file(path) {
        Ok(()) => log::info!("[hive] removed stale {path}"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::error!("[hive] could not remove stale {path}: {e}"),
    }
}
