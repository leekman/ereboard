//! Ports of the `test/*.test.cjs` files that load `src/main/hive.ts`, one submodule per
//! original file (same name, snake_case). Assertions are kept one for one; anything left
//! out is listed with its reason at the top of the submodule.

use super::*;
use crate::path_util::dirname;
use serde_json::{Value, json};
use tempfile::TempDir;

mod agent_exit_record;
mod agent_gitignore;
mod auto_mode_sandbox;
mod golden;
mod hive_archived_recipient;
mod hive_cwd;
mod hive_generated_docs;
mod hive_hook_node;
mod hive_hop_cap;
mod hive_inbox_lookup;
mod hive_malformed_outbox;
mod hive_prompt_inbox;
mod hive_roster_injection;
mod hive_runtime_path;
mod hive_settings_autoscroll;
mod hive_task_mutation;
mod hive_unknown_recipient;
mod hive_windows_prompt;
mod manager_api;
mod po_agent;
mod project_info;
mod task_ledger;
mod tui_theme_hint;
mod worker_inbox_settle;

/// A throwaway harness home with its hive. The directory lives as long as the value.
pub(super) struct Floor {
    pub _tmp: TempDir,
    pub home: String,
    pub hive: Arc<HiveManager>,
}

impl Floor {
    pub fn new(prefix: &str) -> Self {
        Self::with_emit(prefix, None)
    }

    pub fn with_emit(prefix: &str, emit: Option<EmitFn>) -> Self {
        let tmp = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir()
            .expect("tempdir");
        let home = tmp.path().to_string_lossy().into_owned();
        let h = home.clone();
        let hive = Arc::new(HiveManager::new(Box::new(move || Some(h.clone())), emit));
        // Never touch the real ~/.codex from a test.
        hive.set_user_home(Some(join(&[home.as_str(), "user-home"])));
        Self {
            _tmp: tmp,
            home,
            hive,
        }
    }

    pub fn root(&self) -> String {
        self.hive.root().expect("hive root")
    }

    pub fn agent(&self, id: &str, name: &str, provider: &str) -> SpawnInjection {
        self.spawn(
            meta(id, name, provider, &self.home),
            EnsureAgentOpts::default(),
        )
    }

    pub fn god(&self, id: &str, name: &str) -> SpawnInjection {
        let mut m = meta(id, name, "claude", &self.home);
        m.is_god = Some(true);
        self.spawn(m, EnsureAgentOpts::default())
    }

    pub fn spawn(&self, m: AgentMeta, opts: EnsureAgentOpts) -> SpawnInjection {
        self.hive.ensure_agent(m, opts).expect("ensure_agent")
    }

    pub fn send(&self, partial: Value, from: &str) -> HiveMessage {
        self.hive.send(&partial, from).expect("send")
    }

    pub fn entries(&self, kind: &str) -> Vec<Value> {
        self.hive
            .log_tail(5000)
            .into_iter()
            .filter(|e| e["kind"] == kind)
            .collect()
    }

    pub fn agent_dir(&self, id: &str) -> String {
        join(&[self.root().as_str(), "agents", id])
    }

    pub fn registry_file(&self) -> Value {
        read_json(&join(&[self.root().as_str(), "registry.json"])).expect("registry.json")
    }

    pub fn write_registry(&self, reg: &Value) {
        std::fs::write(join(&[self.root().as_str(), "registry.json"]), pretty(reg))
            .expect("write registry");
    }
}

pub(super) fn meta(id: &str, name: &str, provider: &str, cwd: &str) -> AgentMeta {
    AgentMeta {
        id: id.into(),
        name: name.into(),
        provider: Some(provider.into()),
        cwd: cwd.into(),
        ..Default::default()
    }
}

pub(super) fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

pub(super) fn json_files(dir: &str) -> Vec<String> {
    let mut v: Vec<String> = read_dir_names(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|f| f.ends_with(".json"))
        .collect();
    v.sort();
    v
}

/// Busy-wait past the current millisecond (`created_at` has millisecond resolution).
pub(super) fn later() -> f64 {
    let t = now_ms();
    while now_ms() <= t + 1 {}
    now_ms() as f64
}
