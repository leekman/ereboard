//! Lifecycle-hook bridges of the non-Claude providers (Gemini system settings, Codex
//! isolated CODEX_HOME, OpenCode plugin) and the exposure of Codex rollouts under the
//! user's standard scan roots.

use super::HiveManager;
use super::texts::{GEMINI_HOOK_SHIM, OPENCODE_PLUGIN};
use super::types::Theme;
use super::util::*;
use crate::path_util::{basename, dirname, is_absolute, join, relative};
use serde_json::{Map, Value, json};
use std::path::Path;

fn io_err(e: std::io::Error) -> String {
    e.to_string()
}

impl HiveManager {
    /// Gemini CLI bridge: a per-agent system settings file whose hooks run the translating
    /// shim. Returns the settings path (for `GEMINI_CLI_SYSTEM_SETTINGS_PATH`).
    pub fn install_gemini_hooks(&self, dir: &str) -> String {
        let home = join(&[dir, ".gemini-hive"]);
        let settings_path = join(&[home.as_str(), "system-settings.json"]);
        let res = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(&home)?;
            let shim = join(&[home.as_str(), "gemini-hook.cjs"]);
            std::fs::write(&shim, GEMINI_HOOK_SHIM)?;
            let command = if cfg!(windows) {
                self.node_run_unquoted(&shim)
            } else {
                self.node_run(&shim)
            };
            let hook = |name: &str, matcher: Option<&str>| {
                let mut m = Map::new();
                if let Some(mt) = matcher {
                    m.insert("matcher".into(), json!(mt));
                }
                m.insert("sequential".into(), json!(true));
                m.insert(
                    "hooks".into(),
                    json!([{ "name": format!("ereboard-hive-{name}"), "type": "command", "command": command, "timeout": 30000 }]),
                );
                Value::Object(m)
            };
            let settings = json!({
                "hooksConfig": { "enabled": true, "notifications": false },
                "hooks": {
                    "SessionStart": [hook("session-start", None)],
                    "BeforeAgent": [hook("before-agent", None)],
                    "BeforeTool": [hook("before-tool", Some(".*"))],
                    "AfterTool": [hook("after-tool", Some(".*"))],
                    "AfterAgent": [hook("after-agent", None)]
                }
            });
            std::fs::write(&settings_path, pretty(&settings))
        })();
        if let Err(e) = res {
            log::error!("[hive] installGeminiHooks failed: {e}");
        }
        settings_path
    }

    /// Codex bridge: a per-agent CODEX_HOME (`<dir>/.codex`) with the user's login linked,
    /// their config.toml copied and extended with `[[hooks.<Event>]]` tables running the
    /// Claude shim verbatim, and rollouts exposed under `~/.codex/<kind>/ereboard/`.
    /// Returns the CODEX_HOME path.
    pub fn install_codex_hooks(&self, dir: &str, agent_id: &str) -> String {
        let home = join(&[dir, ".codex"]);
        let res = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(&home)?;
            let user_home = join(&[self.user_home().as_str(), ".codex"]);
            let auth_src = join(&[user_home.as_str(), "auth.json"]);
            let auth_dest = join(&[home.as_str(), "auth.json"]);
            if exists(&auth_src)
                && !exists(&auth_dest)
                && symlink_dir_or_file(Path::new(&auth_src), Path::new(&auth_dest), false).is_err()
            {
                let _ = std::fs::copy(&auth_src, &auth_dest);
            }
            let packages_src = join(&[user_home.as_str(), "packages"]);
            let packages_dest = join(&[home.as_str(), "packages"]);
            if exists(&packages_src) && !exists(&packages_dest) {
                let _ =
                    symlink_dir_or_file(Path::new(&packages_src), Path::new(&packages_dest), true);
            }
            // `timeout` is SECONDS in Codex (0 is floored to 1s): 30 clears cold starts.
            let user_cfg = join(&[user_home.as_str(), "config.toml"]);
            let mut config = if exists(&user_cfg) {
                std::fs::read_to_string(&user_cfg)?
            } else {
                String::new()
            };
            if let Some(shim) = self.shim_path() {
                let events = [
                    "PreToolUse",
                    "PostToolUse",
                    "Stop",
                    "SubagentStop",
                    "SessionStart",
                    "UserPromptSubmit",
                    "PreCompact",
                    "PostCompact",
                ];
                let command = if cfg!(windows) {
                    self.node_run_unquoted(&shim)
                } else {
                    self.node_run(&shim)
                };
                let literal = serde_json::to_string(&command).unwrap_or_default();
                config.push_str(
                    "\n# --- ereboard-hive lifecycle hooks (auto-generated; do not edit) ---\n",
                );
                for ev in events {
                    config.push_str(&format!(
                        "\n[[hooks.{ev}]]\n[[hooks.{ev}.hooks]]\ntype = \"command\"\ncommand = {literal}\ntimeout = 30\n"
                    ));
                }
            }
            std::fs::write(join(&[home.as_str(), "config.toml"]), config)?;
            self.expose_codex_data_dirs(&home, &user_home, agent_id);
            Ok(())
        })();
        if let Err(e) = res {
            log::error!("[hive] installCodexHooks failed: {e}");
        }
        home
    }

    pub(super) fn expose_codex_data_dirs(&self, home: &str, user_home: &str, agent_id: &str) {
        for kind in ["sessions", "archived_sessions"] {
            if let Err(e) = self.expose_codex_data_dir(home, user_home, agent_id, kind) {
                log::error!("[hive] exposeCodexDataDir({kind}) failed: {e}");
            }
        }
    }

    /// `rename`, falling back to copy + remove across devices (EXDEV).
    fn move_codex_data_dir(from: &str, to: &str) -> Result<(), String> {
        match std::fs::rename(from, to) {
            Ok(()) => Ok(()),
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
                copy_tree_no_clobber(Path::new(from), Path::new(to)).map_err(io_err)?;
                let _ = std::fs::remove_dir_all(from);
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// Move `<home>/<kind>` to `<user_home>/<kind>/ereboard/<hiveId>/<agentId>` and leave a
    /// symlink behind. Idempotent; refuses an unsafe agent id or a link pointing elsewhere.
    pub fn expose_codex_data_dir(
        &self,
        home: &str,
        user_home: &str,
        agent_id: &str,
        kind: &str,
    ) -> Result<(), String> {
        let Some(root) = self.root() else {
            return Ok(());
        };
        if agent_id.is_empty()
            || basename(agent_id) != agent_id
            || agent_id == "."
            || agent_id == ".."
        {
            return Err(format!("invalid agent id: {agent_id}"));
        }
        let source = join(&[home, kind]);
        let scan_root = join(&[user_home, kind, "ereboard"]);
        let hive_id = sha1_12(&root);
        let target = join(&[scan_root.as_str(), hive_id.as_str(), agent_id]);

        let mut source_stat = match std::fs::symlink_metadata(&source) {
            Ok(m) => Some(m),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };

        if source_stat
            .as_ref()
            .is_some_and(|m| m.file_type().is_symlink())
        {
            let current = match std::fs::canonicalize(&source) {
                Ok(p) => Some(p.to_string_lossy().into_owned()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    std::fs::remove_file(&source).map_err(io_err)?;
                    source_stat = None;
                    None
                }
                Err(e) => return Err(e.to_string()),
            };
            if let Some(current) = current {
                let real_scan = std::fs::canonicalize(&scan_root).map_err(io_err)?;
                let rel = relative(&real_scan.to_string_lossy(), &current);
                let scope = dirname(&rel);
                if !rel.is_empty()
                    && !rel.starts_with("..")
                    && !is_absolute(&rel)
                    && dirname(&scope) == "."
                    && basename(&rel) == agent_id
                {
                    return Ok(());
                }
                return Err(format!("{source} points outside {scan_root}"));
            }
        }
        if source_stat.as_ref().is_some_and(|m| !m.is_dir()) {
            return Err(format!("{source} is not a directory"));
        }

        std::fs::create_dir_all(dirname(&target)).map_err(io_err)?;
        if source_stat.is_some() {
            if exists(&target) {
                let non_empty = std::fs::read_dir(&target).map_err(io_err)?.next().is_some();
                if non_empty {
                    return Err(format!("{source} and {target} both contain data"));
                }
                let _ = std::fs::remove_dir_all(&target);
            }
            Self::move_codex_data_dir(&source, &target)?;
        } else if !exists(&target) {
            std::fs::create_dir_all(&target).map_err(io_err)?;
        }

        if let Err(e) = symlink_dir_or_file(Path::new(&target), Path::new(&source), true) {
            if !exists(&source) && exists(&target) {
                let _ = Self::move_codex_data_dir(&target, &source);
            }
            return Err(e.to_string());
        }
        Ok(())
    }

    /// Remove rollout directories exposed under the user's Codex scan roots (before a full
    /// hive reset). Only links that point into `<kind>/ereboard/<hive>/<agent>` are followed.
    pub fn remove_exposed_codex_data(&self) {
        let Some(root) = self.root() else { return };
        let agents = join(&[root.as_str(), "agents"]);
        if !exists(&agents) {
            return;
        }
        let user_home = join(&[self.user_home().as_str(), ".codex"]);
        for agent in subdirs(&agents) {
            let name = basename(&agent);
            for kind in ["sessions", "archived_sessions"] {
                let source = join(&[agent.as_str(), ".codex", kind]);
                let res = (|| -> std::io::Result<()> {
                    if !std::fs::symlink_metadata(&source)?.file_type().is_symlink() {
                        return Ok(());
                    }
                    let target = std::fs::canonicalize(&source)?;
                    let scan_root =
                        std::fs::canonicalize(join(&[user_home.as_str(), kind, "ereboard"]))?;
                    let rel = relative(&scan_root.to_string_lossy(), &target.to_string_lossy());
                    let scope = dirname(&rel);
                    if rel.is_empty()
                        || rel.starts_with("..")
                        || is_absolute(&rel)
                        || dirname(&scope) != "."
                        || basename(&rel) != name
                    {
                        return Ok(());
                    }
                    std::fs::remove_dir_all(&target)
                })();
                if let Err(e) = res
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    log::error!("[hive] removeExposedCodexData failed: {e}");
                }
            }
        }
    }

    /// OpenCode bridge: the bundled plugin dropped in BOTH `plugin/` and `plugins/` of a
    /// per-agent config dir, plus the `system` theme. Returns the dir (`OPENCODE_CONFIG_DIR`).
    pub fn install_opencode_plugin(&self, dir: &str, theme: Option<Theme>) -> String {
        let home = join(&[dir, ".opencode"]);
        let res = (|| -> std::io::Result<()> {
            if theme.is_some() {
                std::fs::create_dir_all(&home)?;
                let tui = json!({ "$schema": "https://opencode.ai/tui.json", "theme": "system" });
                let cfg =
                    json!({ "$schema": "https://opencode.ai/config.json", "theme": "system" });
                std::fs::write(join(&[home.as_str(), "tui.json"]), pretty(&tui))?;
                std::fs::write(join(&[home.as_str(), "opencode.json"]), pretty(&cfg))?;
            }
            for name in ["plugin", "plugins"] {
                let plugin_dir = join(&[home.as_str(), name]);
                std::fs::create_dir_all(&plugin_dir)?;
                std::fs::write(
                    join(&[plugin_dir.as_str(), "hive-bridge.js"]),
                    OPENCODE_PLUGIN,
                )?;
            }
            Ok(())
        })();
        if let Err(e) = res {
            log::error!("[hive] installOpenCodePlugin failed: {e}");
        }
        home
    }
}
