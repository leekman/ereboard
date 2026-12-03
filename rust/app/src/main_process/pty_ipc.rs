//! `pty:*` and `session:resolveCwd`, and the shared agent spawn core (`spawnAgentCore`):
//! provider inference, the missing-CLI installer short-circuit, git-worktree isolation,
//! hive provisioning, model/resume flags, Codex Remote, and the final PTY spawn.
//!
//! Every `pty:*` acts only on a PTY of the SENDING floor's hive.

use super::runtime::{
    forget_pty_hive, is_current, runtime_for_pty, sender_pty_runtime, sync_keep_awake, teardown_pty,
};
use super::state::{PTY, PTY_HIVE, STATE, floor_sink, runtime_ready};
use super::{blocking, to_ipc};
use crate::cli_install::{
    InstallRungKind, ProviderInstallInfo, build_missing_cli_script, choose_install_rung,
};
use crate::config::{RoleHint, model_for_role, read_config};
use crate::fs::expand_tilde;
use crate::harness_runtime::HarnessRuntime;
use crate::hive::{AgentMeta, EnsureAgentOpts};
use crate::ipc::{Ctx, IpcResult, arg};
use crate::path_util;
use crate::pty::SpawnOptions;
use crate::worktree_deps::{DepLink, link_worktree_deps, unlink_worktree_deps};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use shared_core::port as sc;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Spawn options shared by `pty:spawn` and the ephemeral-worker watcher.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSpawnOptions {
    #[serde(flatten)]
    pub base: SpawnOptions,
    /// `AgentMeta` as the renderer sent it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hive: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolate: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reuse_worktree: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub require_resume: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_session_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_auto_install: Option<bool>,
}

/// A missing-CLI install running in a PTY: re-run this spawn once it exits cleanly.
pub struct PendingRelaunch {
    pub opts: AgentSpawnOptions,
    pub owner: Option<u32>,
    pub bin: String,
    pub rung: InstallRungKind,
}

static PENDING_RELAUNCH: Lazy<Mutex<HashMap<String, PendingRelaunch>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Consume the pending install relaunch of a PTY.
pub fn take_pending_relaunch(id: &str) -> Option<PendingRelaunch> {
    PENDING_RELAUNCH.lock().remove(id)
}

/// The renderer's `AgentMeta`, lenient on missing strings.
pub fn parse_meta(v: &Value) -> Option<AgentMeta> {
    let mut o = v.as_object()?.clone();
    for k in ["id", "name", "cwd"] {
        if !o.get(k).is_some_and(Value::is_string) {
            o.insert(k.into(), json!(""));
        }
    }
    serde_json::from_value(Value::Object(o)).ok()
}

fn first_token(command: &str) -> String {
    command
        .split_whitespace()
        .next()
        .map(str::to_string)
        .unwrap_or_else(|| command.to_string())
}

/// `String(n)` of a JS number.
fn js_num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

/// Remote Control session prefix from the agent's name: one safe token.
pub fn remote_label(name: &str) -> String {
    static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^A-Za-z0-9._-]+").expect("regex"));
    RE.replace_all(name.trim(), "-")
        .trim_matches('-')
        .to_string()
}

/// Worktree folder name of an id: no path separators.
pub fn worktree_segment(id: &str) -> String {
    static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^A-Za-z0-9._-]").expect("regex"));
    RE.replace_all(id, "-").into_owned()
}

fn install_info(provider: &str, platform: &str) -> ProviderInstallInfo {
    sc::install_info_for_provider(provider.to_string(), Some(platform.to_string()))
        .ok()
        .map(crate::js_value::strip_undefined)
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn err(e: &str) -> Value {
    json!({ "ok": false, "error": e })
}

struct Isolated {
    cwd: String,
    wt_path: String,
    repo_root: String,
    subdir: String,
}

/// Give the agent its own worktree on an `agent/<id>` branch. Best-effort.
fn isolate_worktree(
    home: &str,
    seg_id: &str,
    orig_cwd: &str,
    reuse: bool,
) -> (Option<String>, Option<Isolated>) {
    let wt_root = path_util::join(&[home, "worktrees"]);
    let wt_path = path_util::join(&[&wt_root, &worktree_segment(seg_id)]);
    let sep = std::path::MAIN_SEPARATOR.to_string();
    if !path_util::resolve(&[&wt_path]).starts_with(&(path_util::resolve(&[&wt_root]) + &sep)) {
        log::error!("[worktree] refusing unsafe worktree path for id: {seg_id}");
        return (None, None);
    }
    let base_branch = crate::git::get_branch(orig_cwd)
        .ok()
        .and_then(|b| b.current)
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| "main".into());
    let top = crate::git::run_git(
        orig_cwd,
        &["rev-parse".into(), "--show-toplevel".into()],
        15_000,
    )
    .ok()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty());
    let canon = |p: &str| {
        std::fs::canonicalize(p)
            .map(|c| c.to_string_lossy().into_owned())
            .unwrap_or_else(|_| p.to_string())
    };
    let real_orig = canon(orig_cwd);
    let repo_root = canon(
        &top.or_else(|| crate::git::main_repo_root(orig_cwd))
            .unwrap_or_else(|| orig_cwd.to_string()),
    );
    let wt = crate::git::add_worktree(&repo_root, &wt_path, &base_branch, reuse);
    if !wt.ok {
        log::error!("[worktree] addWorktree failed: {:?}", wt.error);
        return (Some(base_branch), None);
    }
    let start = crate::project_info::worktree_cwd(&wt_path, &repo_root, &real_orig);
    let cwd = if Path::new(&start).exists() {
        start
    } else {
        wt_path.clone()
    };
    let subdir = path_util::relative(&wt_path, &cwd).replace('\\', "/");
    if let DepLink::Err { error, .. } = link_worktree_deps(
        &repo_root,
        &wt_path,
        (!subdir.is_empty()).then_some(subdir.as_str()),
    ) {
        log::error!("[worktree] dependency link failed: {error}");
    }
    (
        Some(base_branch),
        Some(Isolated {
            cwd,
            wt_path,
            repo_root,
            subdir,
        }),
    )
}

/// The agent CODEX_HOME (`<agent>/.codex`) under `siblings_root` that owns a rollout
/// of `session_id`, preferring the one whose `state_5.sqlite` indexes it.
pub fn find_codex_home_for_session(session_id: &str, siblings_root: &str) -> Option<String> {
    static SID: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"^[0-9a-fA-F][0-9a-fA-F-]{15,}$").expect("regex"));
    if !SID.is_match(session_id) {
        return None;
    }
    let mut fallback: Option<String> = None;
    for a in std::fs::read_dir(siblings_root).ok()?.flatten() {
        if !a.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let home = a.path().join(".codex");
        let sessions = home.join("sessions");
        if !sessions.exists() {
            continue;
        }
        let mut stack = vec![sessions];
        let mut has_rollout = false;
        while let Some(d) = stack.pop() {
            let Ok(ents) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in ents.flatten() {
                let Ok(t) = e.file_type() else { continue };
                let name = e.file_name().to_string_lossy().into_owned();
                if t.is_dir() {
                    stack.push(e.path());
                } else if t.is_file() && name.ends_with(".jsonl") && name.contains(session_id) {
                    has_rollout = true;
                    break;
                }
            }
            if has_rollout {
                break;
            }
        }
        if !has_rollout {
            continue;
        }
        let needle = session_id.as_bytes();
        let indexed = ["state_5.sqlite", "state_5.sqlite-wal"].iter().any(|db| {
            std::fs::read(home.join(db))
                .is_ok_and(|bytes| bytes.windows(needle.len()).any(|w| w == needle))
        });
        let h = home.to_string_lossy().into_owned();
        if indexed {
            return Some(h);
        }
        if fallback.is_none() {
            fallback = Some(h);
        }
    }
    fallback
}

/// Run one `codex app-server daemon …` command, bounded by `timeout`.
fn run_codex_daemon_command(
    exe: &str,
    args: &[&str],
    env: &HashMap<String, String>,
    timeout: Duration,
) -> Result<(), String> {
    let mut child = std::process::Command::new(exe)
        .args(args)
        .env_clear()
        .envs(env)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = stderr {
            let mut buf = vec![0u8; 8_000];
            while let Ok(n) = e.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if s.len() < 8_000 {
                    s.push_str(&String::from_utf8_lossy(&buf[..n]));
                }
            }
        }
        s
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let stderr = reader.join().unwrap_or_default();
                return if st.success() {
                    Ok(())
                } else {
                    let code = st.code().map_or("unknown".into(), |c| c.to_string());
                    Err(if stderr.trim().is_empty() {
                        format!("Codex exited with code {code}")
                    } else {
                        stderr.trim().to_string()
                    })
                };
            }
            Ok(None) if start.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "Codex daemon command timed out after {}ms",
                    timeout.as_millis()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// Start/enable the managed Codex Remote daemon for this agent's isolated CODEX_HOME
/// and point the TUI at it. Failure is non-fatal (a normal local session).
fn enable_codex_remote_for_spawn(opts: &mut AgentSpawnOptions, agent_id: &str) -> bool {
    if cfg!(windows) {
        return false;
    }
    let Some(real_home) = opts
        .base
        .env
        .as_ref()
        .and_then(|e| e.get("CODEX_HOME"))
        .cloned()
    else {
        return false;
    };
    let Ok(alias) = sc::codex_remote_alias_path(real_home.clone(), agent_id.to_string(), None)
    else {
        return false;
    };
    if !sc::codex_remote_socket_fits(alias.clone()).unwrap_or(false) {
        log::warn!("[codex-remote] socket path exceeds sun_path; starting local TUI: {alias}");
        return false;
    }
    let alias_root = path_util::dirname(&alias);
    if let Err(e) = std::fs::create_dir_all(&alias_root) {
        log::warn!("[codex-remote] setup failed; starting local TUI: {e}");
        return false;
    }
    match std::fs::symlink_metadata(&alias) {
        Ok(st) => {
            let target = std::fs::read_link(&alias).ok().map(|t| {
                path_util::resolve(&[alias_root.clone(), t.to_string_lossy().into_owned()])
            });
            if !st.file_type().is_symlink() || target != Some(path_util::resolve(&[&real_home])) {
                log::warn!(
                    "[codex-remote] short home alias is occupied; starting local TUI: {alias}"
                );
                return false;
            }
        }
        Err(_) =>
        {
            #[cfg(unix)]
            if let Err(e) = std::os::unix::fs::symlink(&real_home, &alias) {
                log::warn!("[codex-remote] setup failed; starting local TUI: {e}");
                return false;
            }
        }
    }
    let socket = path_util::join(&[&alias, "app-server-control", "app-server-control.sock"]);
    let mut env: HashMap<String, String> = std::env::vars().collect();
    env.extend(opts.base.env.clone().unwrap_or_default());
    env.insert("CODEX_HOME".into(), alias.clone());
    let exe = crate::shell_env::resolve_command(&opts.base.command);
    let timeout = Duration::from_secs(20);
    if let Err(e) =
        run_codex_daemon_command(&exe, &["app-server", "daemon", "start"], &env, timeout)
    {
        log::warn!("[codex-remote] daemon start failed; starting local TUI: {e}");
        return false;
    }
    if let Err(e) = run_codex_daemon_command(
        &exe,
        &["app-server", "daemon", "enable-remote-control"],
        &env,
        timeout,
    ) {
        log::warn!("[codex-remote] enable failed; starting local TUI: {e}");
        return false;
    }
    if !Path::new(&socket).exists() {
        log::warn!("[codex-remote] daemon returned without a control socket; starting local TUI");
        return false;
    }
    opts.base
        .env
        .get_or_insert_with(HashMap::new)
        .insert("CODEX_HOME".into(), alias.clone());
    let endpoint = sc::codex_remote_endpoint(alias).unwrap_or_default();
    let args = opts.base.args.clone().unwrap_or_default();
    opts.base.args = Some(sc::with_codex_remote_args(args.clone(), endpoint).unwrap_or(args));
    true
}

/// Undo what a spawn did for a hive that stopped before its PTY started.
async fn roll_back_stopped_hive_spawn(id: &str, rt: &Arc<HarnessRuntime>) {
    rt.pty_to_agent.lock().remove(id);
    let wt = rt.worktree_paths.lock().remove(id);
    let orig = rt.worktree_origins.lock().remove(id).or_else(|| wt.clone());
    let subdir = rt.worktree_subdirs.lock().remove(id);
    forget_dead_pty_hive(id, &rt.home);
    if let (Some(wt), Some(orig)) = (wt, orig) {
        blocking(move || {
            let _ = unlink_worktree_deps(&orig, &wt, subdir.as_deref());
            let r = crate::git::remove_worktree(&orig, &wt);
            if !r.ok {
                log::error!("[worktree] rollback removeWorktree failed: {:?}", r.error);
            }
        })
        .await;
    }
    log::warn!(
        "[hive] spawn of {id} abandoned: its hive ({}) stopped meanwhile",
        rt.key
    );
}

/// A spawn that started no PTY leaves no hive record (unless an earlier PTY lives on).
fn forget_dead_pty_hive(id: &str, home: &str) {
    // A PTY still being spawned is alive too: when two floors of a hive start its
    // god at once, the refused one must not unlink the PTY the other is starting
    // (its output would then reach no floor and its input be refused).
    if !PTY.is_live_or_spawning(id) {
        forget_pty_hive(id, home);
    }
}

/// The shared spawn core. `owner` is the floor that receives this PTY's output.
pub async fn spawn_agent_core(
    mut opts: AgentSpawnOptions,
    owner: Option<u32>,
    rt: &Arc<HarnessRuntime>,
) -> Value {
    let id = opts.base.id.clone();
    // cwd ingestion: `~` is expanded exactly once, here.
    opts.base.cwd = expand_tilde(&opts.base.cwd);
    let mut meta = opts.hive.as_ref().and_then(parse_meta);
    if let Some(m) = meta.as_mut() {
        m.cwd = expand_tilde(&m.cwd);
    }
    let shared =
        crate::pty_routing::is_shared_pty_spawn(&id, meta.as_ref().is_some_and(AgentMeta::is_god));
    {
        let recorded = PTY_HIVE.lock().get(&id).cloned();
        if recorded.is_some_and(|h| h != rt.home) && PTY.list().iter().any(|p| p.id == id) {
            return err("pty id in use by another hive");
        }
    }
    PTY_HIVE.lock().insert(id.clone(), rt.home.clone());
    let explicit = opts.provider.clone().filter(|v| !v.is_null()).or_else(|| {
        meta.as_ref()
            .and_then(|m| m.provider.clone())
            .map(Value::String)
    });
    let provider = sc::infer_agent_provider(Some(opts.base.command.clone()), explicit)
        .unwrap_or_else(|_| "claude".into());
    let claude = provider == "claude";
    opts.provider = Some(json!(provider));
    if let Some(m) = meta.as_mut() {
        m.provider = Some(provider.clone());
    }
    opts.hive = meta.as_ref().and_then(|m| serde_json::to_value(m).ok());
    let owner_sink = owner.and_then(floor_sink);

    // ── Missing engine CLI → run its installer visibly (pre-spawn) ──
    let bin = first_token(&opts.base.command);
    if !bin.is_empty() && opts.no_auto_install != Some(true) && !PTY.is_command_available(&bin) {
        let platform = crate::pty_env::current_platform();
        let node = PTY.command_path("node");
        let npm_available = PTY.is_command_available("npm")
            && blocking(move || {
                crate::node_install::node_is_usable(
                    crate::node_install::detect_node_version(
                        node.as_deref(),
                        crate::node_install::exec_node_version,
                    )
                    .as_deref(),
                )
            })
            .await
            .unwrap_or(false);
        let installer = if npm_available {
            None
        } else {
            blocking(move || {
                crate::node_install::resolve_node_installer(
                    platform,
                    crate::node_install::current_arch(),
                    crate::node_install::timed_fetch,
                )
            })
            .await
            .flatten()
        };
        let rung = choose_install_rung(
            &install_info(&provider, platform),
            npm_available,
            installer.as_ref(),
        );
        if !is_current(rt) {
            forget_dead_pty_hive(&id, &rt.home);
            return err("hive stopped");
        }
        let res = PTY.spawn(
            SpawnOptions {
                id: id.clone(),
                cwd: opts.base.cwd.clone(),
                command: bin.clone(),
                cols: opts.base.cols,
                rows: opts.base.rows,
                shell_script: Some(build_missing_cli_script(
                    &bin,
                    &provider,
                    npm_available,
                    platform,
                    installer.as_ref(),
                )),
                ..SpawnOptions::default()
            },
            owner_sink,
            shared,
        );
        if res.ok && rung.command.is_some() {
            PENDING_RELAUNCH.lock().insert(
                id.clone(),
                PendingRelaunch {
                    opts: opts.clone(),
                    owner,
                    bin,
                    rung: rung.kind,
                },
            );
        }
        if !res.ok {
            forget_dead_pty_hive(&id, &rt.home);
        }
        sync_keep_awake();
        return to_ipc(res).unwrap_or(Value::Null);
    }

    // ── Git isolation ──
    let mut base_branch_hint: Option<String> = None;
    if opts.isolate == Some(true) {
        let cwd = opts.base.cwd.clone();
        let home = rt.home.clone();
        let seg = meta
            .as_ref()
            .map(|m| m.id.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.clone());
        let reuse = opts.reuse_worktree == Some(true);
        let out = blocking(move || {
            if !crate::git::is_repo(&cwd) {
                return (None, None);
            }
            isolate_worktree(&home, &seg, &cwd, reuse)
        })
        .await;
        if let Some((hint, iso)) = out {
            base_branch_hint = hint;
            if let Some(iso) = iso {
                opts.base.cwd = iso.cwd;
                rt.worktree_paths.lock().insert(id.clone(), iso.wt_path);
                rt.worktree_origins.lock().insert(id.clone(), iso.repo_root);
                if !iso.subdir.is_empty() {
                    rt.worktree_subdirs.lock().insert(id.clone(), iso.subdir);
                }
            }
        }
    }

    // ── Hive provisioning (best-effort) ──
    let mut seed_prompt: Option<String> = None;
    if let Some(m) = meta.clone()
        && rt.hive.enabled()
    {
        let cfg = read_config();
        let cwd = opts.base.cwd.clone();
        let hive = rt.hive.clone();
        let provider2 = provider.clone();
        let hint = base_branch_hint.clone();
        let injected = blocking(move || {
            let project = if m.is_god() {
                None
            } else {
                Some(crate::project_info::resolve_project_info(
                    &cwd,
                    hint.as_deref(),
                ))
            };
            let theme = sc::resolve_terminal_theme(
                serde_json::to_value(cfg.terminal_theme).unwrap_or(Value::Null),
            )
            .ok()
            .and_then(|t| serde_json::from_value(json!(t)).ok());
            let mcp = cfg
                .mcp_defaults
                .as_ref()
                .and_then(|d| serde_json::to_value(d).ok())
                .and_then(|v| serde_json::from_value(v).ok());
            hive.ensure_agent(
                AgentMeta {
                    cwd,
                    provider: Some(provider2),
                    project,
                    ..m
                },
                EnsureAgentOpts {
                    theme,
                    mcp_defaults: mcp,
                    skills_dir: Some(super::ipc_app::skills_resource_dir()),
                    extra_writable_dirs: None,
                },
            )
        })
        .await;
        match injected {
            Some(Ok(inj)) => {
                opts.base.args.get_or_insert_with(Vec::new).extend(inj.args);
                seed_prompt = inj.seed_prompt;
                opts.base
                    .env
                    .get_or_insert_with(HashMap::new)
                    .extend(inj.env);
            }
            Some(Err(e)) => log::error!("[hive] ensureAgent failed: {e}"),
            None => log::error!("[hive] ensureAgent panicked"),
        }
    }

    let mut resume_not_found = false;
    let mut did_resume = false;
    let typed_sid = opts
        .resume_session_id
        .as_ref()
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    // ── Claude-only flags ──
    if let Some(m) = meta.as_ref().filter(|_| claude) {
        let cfg = read_config();
        let mut args = sc::args_with_auto_mode_flag(
            opts.base.args.clone().unwrap_or_default(),
            cfg.auto_mode,
            provider.clone(),
        )
        .unwrap_or_else(|_| opts.base.args.clone().unwrap_or_default());
        let has = |args: &[String], f: &str| args.iter().any(|a| a == f);
        if !has(&args, "--model") {
            let hint = RoleHint {
                is_god: m.is_god,
                role: m.role.clone(),
                capabilities: m.capabilities.clone(),
            };
            let model = if m.is_god() {
                model_for_role(&hint, Some(&cfg))
            } else {
                cfg.default_model
                    .clone()
                    .or_else(|| model_for_role(&hint, Some(&cfg)))
            };
            if let Some(model) = model {
                args.extend(["--model".into(), model]);
            }
        }
        if !has(&args, "--remote-control-session-name-prefix") {
            let label = remote_label(if m.name.is_empty() { &m.id } else { &m.name });
            if !label.is_empty() {
                args.extend(["--remote-control-session-name-prefix".into(), label]);
            }
        }
        if let Some(t) = cfg.max_turns.filter(|t| *t > 0.0)
            && !has(&args, "--max-turns")
        {
            args.extend(["--max-turns".into(), js_num(t)]);
        }
        let sid = if !typed_sid.is_empty() {
            Some(typed_sid.clone())
        } else if opts.resume == Some(true) {
            rt.hive.last_session(&m.id)
        } else {
            None
        }
        .filter(|s| !s.is_empty());
        if let Some(sid) = sid
            && !has(&args, "--resume")
        {
            let cwd = opts.base.cwd.clone();
            let bin = first_token(&opts.base.command);
            let s2 = sid.clone();
            let seeded = blocking(move || {
                if !crate::transcript::seed_session_transcript(&cwd, &s2) {
                    return false;
                }
                // Claude Code's background daemon may still hold this session.
                let exe = crate::shell_env::resolve_command(&bin);
                if crate::claude_background::release_background_session(&exe, &s2) {
                    log::warn!("[resume] session \"{s2}\" tenue en arrière-plan par Claude Code — arrêtée avant reprise");
                }
                true
            })
            .await
            .unwrap_or(false);
            if seeded {
                args.extend(["--resume".into(), sid]);
                did_resume = true;
            } else if !typed_sid.is_empty() {
                log::warn!(
                    "[resume] session \"{typed_sid}\" not found in any Claude project dir — starting a fresh session"
                );
                resume_not_found = true;
            }
        }
        opts.base.args = Some(args);
    }

    // ── Generic resume for the other CLIs ──
    if let Some(m) = meta.as_ref().filter(|_| !claude) {
        let preset = crate::js_value::strip_undefined(
            sc::provider_preset(provider.clone()).unwrap_or(Value::Null),
        );
        let rf = preset
            .get("resumeFlag")
            .and_then(Value::as_str)
            .map(str::to_string);
        let rsub = preset
            .get("resumeSubcommand")
            .and_then(Value::as_str)
            .map(str::to_string);
        let sid = if !typed_sid.is_empty() {
            Some(typed_sid.clone())
        } else if opts.resume == Some(true) {
            rt.hive.last_session(&m.id)
        } else {
            None
        }
        .filter(|s| !s.is_empty());
        if let (Some(sid), Some(rf)) = (sid.clone(), rf) {
            let args = opts.base.args.get_or_insert_with(Vec::new);
            if !args.contains(&rf) {
                args.extend([rf, sid]);
                did_resume = true;
            }
        } else if let (Some(sid), Some(rsub)) = (sid, rsub) {
            let my_home = opts
                .base
                .env
                .as_ref()
                .and_then(|e| e.get("CODEX_HOME"))
                .cloned();
            let agents_root = my_home
                .as_deref()
                .map(|h| path_util::dirname(&path_util::dirname(h)))
                .unwrap_or_default();
            let s2 = sid.clone();
            let owner_home = if agents_root.is_empty() {
                None
            } else {
                blocking(move || find_codex_home_for_session(&s2, &agents_root))
                    .await
                    .flatten()
            };
            match owner_home {
                None => {
                    log::warn!(
                        "[resume] codex session \"{sid}\" not found in any agent CODEX_HOME - starting fresh"
                    );
                    if !typed_sid.is_empty() {
                        resume_not_found = true;
                    }
                }
                Some(owner_home) => {
                    if Some(&owner_home) != my_home.as_ref() {
                        opts.base
                            .env
                            .get_or_insert_with(HashMap::new)
                            .insert("CODEX_HOME".into(), owner_home.clone());
                    }
                    let args = opts.base.args.clone().unwrap_or_default();
                    if args.first() != Some(&rsub) {
                        let mut next = vec![rsub, sid.clone()];
                        next.extend(args);
                        opts.base.args = Some(next);
                        did_resume = true;
                    }
                    log::info!("[resume] codex resume {sid} in {owner_home}");
                }
            }
        }
    }

    if opts.require_resume == Some(true) && !did_resume {
        forget_dead_pty_hive(&id, &rt.home);
        let mut out = json!({
            "ok": false,
            "error": "Existing session could not be resumed; no replacement process was started."
        });
        if resume_not_found {
            out["resumeNotFound"] = json!(true);
        }
        return out;
    }

    if let Some(m) = meta.as_ref().filter(|m| !m.id.is_empty()) {
        rt.pty_to_agent.lock().insert(id.clone(), m.id.clone());
        rt.worker_wake
            .lock()
            .note_spawn(&id, crate::worker_wake::now_ms());
    }
    if claude {
        let cwd = opts.base.cwd.clone();
        blocking(move || crate::config::ensure_claude_permissions_accepted(Some(&cwd))).await;
    }
    if let Ok(Value::Object(env)) = sc::non_interactive_env_for_provider(provider.clone()) {
        let target = opts.base.env.get_or_insert_with(HashMap::new);
        for (k, v) in env {
            if let Some(s) = v.as_str() {
                target.insert(k, s.to_string());
            }
        }
    }
    if meta.is_some() && provider == "opencode" {
        let mut oc = Map::new();
        oc.insert("autoupdate".into(), json!(false));
        if read_config().auto_mode {
            oc.insert(
                "permission".into(),
                json!({ "edit": "allow", "bash": "allow", "webfetch": "allow" }),
            );
        }
        opts.base.env.get_or_insert_with(HashMap::new).insert(
            "OPENCODE_CONFIG_CONTENT".into(),
            Value::Object(oc).to_string(),
        );
    }
    if provider == "codex"
        && let Some(agent_id) = meta
            .as_ref()
            .map(|m| m.id.clone())
            .filter(|s| !s.is_empty())
    {
        let o = opts.clone();
        if let Some(updated) = blocking(move || {
            let mut o = o;
            enable_codex_remote_for_spawn(&mut o, &agent_id);
            o
        })
        .await
        {
            opts = updated;
        }
    }
    // The hive may have stopped while this spawn awaited.
    if !is_current(rt) {
        roll_back_stopped_hive_spawn(&id, rt).await;
        return err("hive stopped");
    }
    let res = PTY.spawn(opts.base.clone(), owner_sink, shared);
    if !res.ok {
        forget_dead_pty_hive(&id, &rt.home);
    }
    sync_keep_awake();
    let mut out = to_ipc(res).unwrap_or(json!({ "ok": false }));
    out["cwd"] = json!(opts.base.cwd);
    if let Some(wt) = rt.worktree_paths.lock().get(&id) {
        out["worktreePath"] = json!(wt);
    }
    if resume_not_found {
        out["resumeNotFound"] = json!(true);
    }
    if did_resume {
        out["resumed"] = json!(true);
    }
    if let Some(s) = seed_prompt {
        out["seedPrompt"] = json!(s);
    }
    out
}

fn num_u16(v: &Value) -> Option<u16> {
    v.as_f64()
        .filter(|n| n.is_finite())
        .map(|n| n.clamp(0.0, u16::MAX as f64) as u16)
}

pub async fn handle(ctx: &Ctx, channel: &str, args: &[Value]) -> Option<IpcResult> {
    let floor = ctx.floor_id().unwrap_or(0);
    let id = arg(args, 0).as_str().map(str::to_string);
    let not_this = || Some(Ok(err("not this hive")));
    Some(Ok(match channel {
        "pty:spawn" => {
            let raw = arg(args, 0);
            let valid = ["id", "cwd", "command"]
                .iter()
                .all(|k| raw.get(k).is_some_and(Value::is_string));
            let Some(opts) = valid
                .then(|| serde_json::from_value::<AgentSpawnOptions>(raw.clone()).ok())
                .flatten()
            else {
                return Some(Ok(err("invalid SpawnOptions")));
            };
            let (blocked, gone) = {
                let s = STATE.lock();
                (
                    s.floor_writes_blocked.contains(&floor),
                    !s.floor_views.contains(&floor) || s.unloading_floors.contains(&floor),
                )
            };
            if blocked {
                return Some(Ok(err("window reloading")));
            }
            if gone {
                return Some(Ok(err("no window")));
            }
            let Some(h) = runtime_ready(floor).await else {
                return Some(Ok(err("no hive")));
            };
            if !sc::is_pty_id_of_hive(opts.base.id.clone(), h.key.clone()).unwrap_or(false) {
                return Some(Ok(err("pty id of another hive")));
            }
            spawn_agent_core(opts, Some(floor), &h.rt).await
        }
        "pty:write" => {
            let (Some(id), Some(data)) = (id, arg(args, 1).as_str()) else {
                return Some(Ok(err("invalid args")));
            };
            if sender_pty_runtime(floor, &id).is_none() {
                return not_this();
            }
            to_ipc(PTY.write(&id, data)).ok()?
        }
        "pty:resize" => {
            let (Some(id), Some(cols), Some(rows)) =
                (id, num_u16(arg(args, 1)), num_u16(arg(args, 2)))
            else {
                return Some(Ok(err("invalid args")));
            };
            if sender_pty_runtime(floor, &id).is_none() {
                return not_this();
            }
            to_ipc(PTY.resize(&id, cols, rows)).ok()?
        }
        "pty:redraw" => {
            let Some(id) = id else {
                return Some(Ok(err("invalid id")));
            };
            if sender_pty_runtime(floor, &id).is_none() {
                return not_this();
            }
            to_ipc(PTY.redraw(&id)).ok()?
        }
        "pty:kill" | "pty:park" => {
            let Some(id) = id else {
                return Some(Ok(err("invalid id")));
            };
            let Some(h) = sender_pty_runtime(floor, &id) else {
                return not_this();
            };
            let res = PTY.kill(&id);
            // `pty:park` keeps the worktree (and its linked node_modules) for a resume.
            teardown_pty(&h.rt, &id, channel == "pty:park");
            to_ipc(res).ok()?
        }
        "pty:list" => {
            let Some(h) = runtime_ready(floor).await else {
                return Some(Ok(json!([])));
            };
            let mine: Vec<_> = PTY
                .list()
                .into_iter()
                .filter(|p| runtime_for_pty(&p.id).is_some_and(|r| Arc::ptr_eq(&r, &h)))
                .collect();
            to_ipc(mine).ok()?
        }
        "session:resolveCwd" => match id {
            Some(sid) => blocking(move || crate::transcript::resolve_session_cwd(&sid))
                .await
                .flatten()
                .map_or(Value::Null, Value::String),
            None => Value::Null,
        },
        _ => return None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_segments() {
        assert_eq!(remote_label("  Dev 1 / Balin "), "Dev-1-Balin");
        assert_eq!(remote_label("--"), "");
        assert_eq!(worktree_segment("pty-ab/../x"), "pty-ab-..-x");
        assert_eq!(js_num(5.0), "5");
        assert_eq!(js_num(2.5), "2.5");
        assert_eq!(first_token("  claude --x"), "claude");
    }

    #[test]
    fn spawn_options_parse() {
        let o: AgentSpawnOptions = serde_json::from_value(json!({
            "id": "pty-k-a", "cwd": "~/x", "command": "claude", "cols": 80, "rows": 24,
            "hive": { "id": "a", "cwd": "~/x", "isGod": true }, "isolate": true,
            "resumeSessionId": " s ", "noAutoInstall": true
        }))
        .expect("parse");
        assert_eq!(o.base.cols, Some(80));
        assert_eq!(o.isolate, Some(true));
        let m = parse_meta(o.hive.as_ref().expect("hive")).expect("meta");
        assert!(m.is_god());
        assert_eq!(m.name, "");
    }

    #[test]
    fn codex_home_lookup() {
        let d = tempfile::tempdir().expect("tempdir");
        let root = d.path();
        let sid = "0123456789abcdef-0000";
        for (agent, indexed) in [("a", false), ("b", true)] {
            let s = root.join(agent).join(".codex/sessions/2026/01/01");
            std::fs::create_dir_all(&s).expect("mkdir");
            std::fs::write(s.join(format!("rollout-x-{sid}.jsonl")), "{}").expect("write");
            if indexed {
                std::fs::write(root.join(agent).join(".codex/state_5.sqlite"), sid).expect("db");
            }
        }
        let got = find_codex_home_for_session(sid, &root.to_string_lossy()).expect("home");
        assert!(got.ends_with("b/.codex"), "{got}");
        assert_eq!(
            find_codex_home_for_session("nope", &root.to_string_lossy()),
            None
        );
        assert_eq!(
            find_codex_home_for_session("0123456789abcdef-9999", &root.to_string_lossy()),
            None
        );
    }
}
