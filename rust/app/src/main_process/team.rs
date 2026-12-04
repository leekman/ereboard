//! "Compose the team" of `src/main/index.ts`: the monorepo sub-projects, the floor's
//! scope and remembered teams, the hidden team analysis / agent draft
//! (`hidden_claude` through `spawn_blocking`) and the hire manifests on disk.
//!
//! The repo is always the SENDER's bound floor (a path sent by the renderer is
//! ignored) and the home its hive (after its in-flight attach).
//!
//! API (crate): [`abort_team_analyses`], [`handle`].

use super::state::{HiddenRun, STATE, runtime_for_sender_ready};
use super::{blocking, to_ipc};
use crate::config::{ensure_claude_permissions_accepted, read_config};
use crate::hidden_claude::{CancelToken, HiddenClaudeOptions, run_hidden_claude};
use crate::ipc::{Ctx, IpcResult, arg};
use crate::mission_store::{clear_mission, read_mission, write_mission};
use crate::subprojects::{
    DetectOptions, Subproject, detect_subprojects, resolve_workdir, root_has_manifest,
};
use crate::team_composer::{
    TEAM_INPUT_CAPS, TeamPromptInput, TeamResponse, TeamRunResult, hires_dir, run_agent_draft,
    run_team_analysis, sanitize_agent_draft_input, sanitize_team_input, write_team_hires,
};
use crate::team_store::{
    forget_team, list_teams, read_floor_scope, save_team, touch_team, write_floor_scope,
};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

/// The hidden runs' model when no default is configured.
const FALLBACK_MODEL: &str = "claude-fable-5";
/// Read-only: bypassPermissions + Bash could still write to the repo.
const READ_ONLY_TOOLS: [&str; 4] = ["Edit", "Write", "NotebookEdit", "Bash"];

/// Abort the team analyses started by `owner` (every one when `None`).
pub fn abort_team_analyses(owner: Option<u32>) {
    let s = STATE.lock();
    for r in s.team_analyses.values() {
        if owner.is_none_or(|w| w == r.owner) {
            r.ctl.cancel();
        }
    }
}

fn team_repo_of(floor_id: u32) -> Option<String> {
    let root = STATE.lock().floors.repo_of(floor_id)?;
    Path::new(&root).exists().then_some(root)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SubprojectScan {
    items: Vec<Subproject>,
    truncated: bool,
    root_has_manifest: bool,
}

type ScanCell = Arc<tokio::sync::OnceCell<SubprojectScan>>;

/// Holds the scan in flight, so concurrent callers share one scan.
static SUBPROJECTS: Lazy<Mutex<HashMap<String, ScanCell>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

async fn subprojects_of(repo: &str, refresh: bool) -> SubprojectScan {
    let cell = {
        let mut cache = SUBPROJECTS.lock();
        if refresh {
            cache.remove(repo);
        }
        cache.entry(repo.to_string()).or_default().clone()
    };
    let r = repo.to_string();
    let scan = cell
        .get_or_init(|| async move {
            blocking(move || {
                let d = detect_subprojects(&r, DetectOptions::default());
                SubprojectScan {
                    items: d.items,
                    truncated: d.truncated,
                    root_has_manifest: root_has_manifest(&r),
                }
            })
            .await
            .unwrap_or(SubprojectScan {
                items: vec![],
                truncated: false,
                root_has_manifest: true,
            })
        })
        .await;
    scan.clone()
}

async fn team_input(raw: &Value, repo: &str) -> Option<TeamPromptInput> {
    let allowed: HashSet<String> = subprojects_of(repo, false)
        .await
        .items
        .into_iter()
        .map(|i| i.path)
        .collect();
    let model = read_config().default_model;
    sanitize_team_input(raw, repo, model.as_deref(), Some(&allowed))
}

/// Scope/teams storage: repo = the sender's floor, home = the sender's hive.
async fn scope_ctx(floor_id: u32) -> Option<(String, String)> {
    let repo = team_repo_of(floor_id);
    let home = runtime_for_sender_ready(floor_id).await;
    Some((repo?, home?))
}

fn string_list(v: &Value) -> Option<Vec<String>> {
    v.as_array()?
        .iter()
        .map(|x| x.as_str().map(str::to_string))
        .collect()
}

/// One hidden claude run (blocking, off the async runtime).
async fn hidden_run(
    prompt: String,
    cwd: String,
    timeout_ms: u64,
    ctl: CancelToken,
) -> TeamRunResult {
    let model = read_config()
        .default_model
        .unwrap_or_else(|| FALLBACK_MODEL.into());
    let opts = HiddenClaudeOptions {
        model,
        cwd,
        idle_ms: Some(15000),
        timeout_ms: Some(timeout_ms),
        signal: Some(ctl),
        // A fresh session id per run: the answer is read from that exact transcript.
        session_id: Some(uuid::Uuid::new_v4().to_string()),
        disallowed_tools: Some(READ_ONLY_TOOLS.iter().map(|s| s.to_string()).collect()),
        ..Default::default()
    };
    match blocking(move || run_hidden_claude(&prompt, opts)).await {
        Some(r) => TeamRunResult {
            ok: r.ok,
            text: r.text,
            error: r.error,
        },
        None => TeamRunResult {
            ok: false,
            text: None,
            error: Some("hidden session failed".into()),
        },
    }
}

fn error(e: &str) -> IpcResult {
    to_ipc(TeamResponse::Error { error: e.into() })
}

pub async fn handle(ctx: &Ctx, channel: &str, args: &[Value]) -> Option<IpcResult> {
    let sender = ctx.floor_id().unwrap_or(0);
    Some(match channel {
        "floor:subprojects" => {
            let Some(repo) = team_repo_of(sender) else {
                return Some(Ok(
                    json!({ "items": [], "truncated": false, "rootHasManifest": true }),
                ));
            };
            let refresh = arg(args, 0).get("refresh") == Some(&Value::Bool(true));
            to_ipc(subprojects_of(&repo, refresh).await)
        }
        "floor:resolveWorkdir" => match team_repo_of(sender) {
            Some(repo) => to_ipc(resolve_workdir(&repo, arg(args, 0))),
            None => Ok(Value::Null),
        },
        "scope:get" => match scope_ctx(sender).await {
            Some((repo, home)) => to_ipc(read_floor_scope(&home, &repo)),
            None => Ok(Value::Null),
        },
        "scope:set" => {
            let s = arg(args, 0);
            let Some((repo, home)) = scope_ctx(sender).await.filter(|_| s.is_object()) else {
                return Some(Ok(json!({ "ok": false, "error": "no floor repo" })));
            };
            let mut v = Map::new();
            v.insert(
                "enabled".into(),
                json!(s.get("enabled") == Some(&Value::Bool(true))),
            );
            v.insert(
                "scope".into(),
                s.get("scope").cloned().unwrap_or(Value::Null),
            );
            // Absent/null clears it; the id regex is checked by write_floor_scope.
            if let Some(t) = s.get("teamId").filter(|t| !t.is_null()) {
                v.insert("teamId".into(), t.clone());
            }
            match write_floor_scope(&home, &repo, &Value::Object(v)) {
                Ok(()) => Ok(json!({ "ok": true })),
                Err(e) => Ok(json!({ "ok": false, "error": e })),
            }
        }
        "mission:get" => match scope_ctx(sender).await {
            Some((repo, home)) => to_ipc(read_mission(&home, &repo)),
            None => Ok(Value::Null),
        },
        "mission:set" => {
            let s = arg(args, 0);
            let Some((repo, home)) = scope_ctx(sender).await else {
                return Some(Ok(json!({ "ok": false, "error": "no floor repo" })));
            };
            match write_mission(&home, &repo, s) {
                Ok(()) => Ok(json!({ "ok": true })),
                Err(e) => Ok(json!({ "ok": false, "error": e })),
            }
        }
        "mission:clear" => {
            let Some((repo, home)) = scope_ctx(sender).await else {
                return Some(Ok(json!({ "ok": false, "error": "no floor repo" })));
            };
            match clear_mission(&home, &repo) {
                Ok(()) => Ok(json!({ "ok": true })),
                Err(e) => Ok(json!({ "ok": false, "error": e })),
            }
        }
        "teams:list" => match (scope_ctx(sender).await, string_list(arg(args, 0))) {
            (Some((repo, home)), Some(scope)) => {
                to_ipc(list_teams(&home, &repo, &scope).unwrap_or_default())
            }
            _ => Ok(json!([])),
        },
        "teams:save" => {
            let Some((repo, home)) = scope_ctx(sender).await else {
                return Some(Ok(json!({ "ok": false, "error": "no floor repo" })));
            };
            let raw = arg(args, 0);
            if !raw.is_object() {
                return Some(Ok(json!({ "ok": false, "error": "invalid team" })));
            }
            match save_team(&home, &repo, raw) {
                Ok(team) => Ok(json!({ "ok": true, "team": team })),
                Err(e) => Ok(json!({ "ok": false, "error": e })),
            }
        }
        "teams:touch" => {
            if let (Some((repo, home)), Some(scope), Some(id)) = (
                scope_ctx(sender).await,
                string_list(arg(args, 0)),
                arg(args, 1).as_str(),
            ) {
                // Invalid input: ignored.
                let _ = touch_team(&home, &repo, &scope, id);
            }
            Ok(Value::Null)
        }
        "teams:forget" => match (
            scope_ctx(sender).await,
            string_list(arg(args, 0)),
            arg(args, 1).as_str(),
        ) {
            (Some((repo, home)), Some(scope), Some(id)) => Ok(json!(
                forget_team(&home, &repo, &scope, id).unwrap_or(false)
            )),
            _ => Ok(json!(false)),
        },
        "team:analyze" => analyze(sender, arg(args, 0)).await,
        "team:draftAgent" => draft_agent(sender, arg(args, 0)).await,
        "team:draftAgentCancel" => {
            if let Some(r) = STATE.lock().agent_drafts.get(&sender) {
                r.ctl.cancel();
            }
            Ok(Value::Null)
        }
        "team:cancel" => {
            if let Some(root) = team_repo_of(sender)
                && let Some(r) = STATE.lock().team_analyses.get(&root)
            {
                r.ctl.cancel();
            }
            Ok(Value::Null)
        }
        "team:prompt" => {
            let input = match team_repo_of(sender) {
                Some(repo) => team_input(arg(args, 0), &repo).await,
                None => None,
            };
            let prompt = input
                .and_then(|i| serde_json::to_value(i).ok())
                .and_then(|v| shared_core::port::build_team_prompt(v).ok())
                .unwrap_or_default();
            Ok(json!(prompt))
        }
        "team:write" => {
            let root = team_repo_of(sender);
            let home = runtime_for_sender_ready(sender).await;
            let (Some(root), Some(home)) = (root, home) else {
                return Some(Ok(
                    json!({ "written": [], "errors": ["no floor repo"], "manifests": [] }),
                ));
            };
            let Some(manifests) = arg(args, 1).as_array().cloned() else {
                return Some(Ok(
                    json!({ "written": [], "errors": ["invalid manifests"], "manifests": [] }),
                ));
            };
            if manifests.len() > TEAM_INPUT_CAPS.manifests {
                return Some(Ok(
                    json!({ "written": [], "errors": ["too many manifests"], "manifests": [] }),
                ));
            }
            let r =
                blocking(move || write_team_hires(&home, &root, &manifests, chrono::Utc::now()))
                    .await
                    .unwrap_or_default();
            to_ipc(r)
        }
        "team:openFolder" => {
            let root = team_repo_of(sender);
            let home = runtime_for_sender_ready(sender).await;
            if let (Some(root), Some(home)) = (root, home) {
                let dir = hires_dir(&home, &root);
                // openPath reports a failure.
                let _ = std::fs::create_dir_all(&dir);
                if let Some(app) = super::state::app() {
                    use tauri_plugin_opener::OpenerExt;
                    let _ = app.opener().open_path(&dir, None::<&str>);
                }
            }
            Ok(Value::Null)
        }
        _ => return None,
    })
}

/// `team:analyze`: one analysis per repo at a time, aborted with its floor.
async fn analyze(sender: u32, raw: &Value) -> IpcResult {
    let Some(repo) = team_repo_of(sender) else {
        return error("no floor repo");
    };
    let Some(input) = team_input(raw, &repo).await else {
        return error("invalid input");
    };
    let ctl = CancelToken::new();
    let run = {
        let mut s = STATE.lock();
        if s.team_analyses.contains_key(&repo) {
            return error("analysis already running");
        }
        s.run_seq += 1;
        let run = s.run_seq;
        s.team_analyses.insert(
            repo.clone(),
            HiddenRun {
                ctl: ctl.clone(),
                owner: sender,
                run,
            },
        );
        run
    };
    // A never-used repo would stall the hidden session on the folder-trust prompt.
    ensure_claude_permissions_accepted(Some(&repo));
    let cwd = repo.clone();
    let run_ctl = ctl.clone();
    let res = run_team_analysis(&input, move |prompt| {
        hidden_run(prompt, cwd.clone(), 600_000, run_ctl.clone())
    })
    .await;
    {
        let mut s = STATE.lock();
        if s.team_analyses.get(&repo).is_some_and(|r| r.run == run) {
            s.team_analyses.remove(&repo);
        }
    }
    to_ipc(res)
}

/// `team:draftAgent`: one hidden read-only run per window drafts a single hire.
async fn draft_agent(sender: u32, raw: &Value) -> IpcResult {
    let repo = team_repo_of(sender);
    let model = read_config().default_model;
    let Some(input) = sanitize_agent_draft_input(raw, repo.as_deref(), model.as_deref()) else {
        return error("invalid input");
    };
    let cwd = match repo {
        Some(r) => Some(r),
        None => runtime_for_sender_ready(sender).await,
    };
    let Some(cwd) = cwd.filter(|c| Path::new(c).exists()) else {
        return error("no folder to run in");
    };
    let ctl = CancelToken::new();
    let run = {
        let mut s = STATE.lock();
        if s.agent_drafts.contains_key(&sender) {
            return error("draft already running");
        }
        s.run_seq += 1;
        let run = s.run_seq;
        s.agent_drafts.insert(
            sender,
            HiddenRun {
                ctl: ctl.clone(),
                owner: sender,
                run,
            },
        );
        run
    };
    ensure_claude_permissions_accepted(Some(&cwd));
    let run_ctl = ctl.clone();
    let res = run_agent_draft(&input, move |prompt| {
        hidden_run(prompt, cwd.clone(), 300_000, run_ctl.clone())
    })
    .await;
    {
        let mut s = STATE.lock();
        if s.agent_drafts.get(&sender).is_some_and(|r| r.run == run) {
            s.agent_drafts.remove(&sender);
        }
    }
    to_ipc(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_lists_only() {
        assert_eq!(
            string_list(&json!(["a", "b"])),
            Some(vec!["a".into(), "b".into()])
        );
        assert_eq!(string_list(&json!(["a", 1])), None);
        assert_eq!(string_list(&json!("a")), None);
    }

    #[test]
    fn abort_only_the_owners_analyses() {
        let a = CancelToken::new();
        let b = CancelToken::new();
        {
            let mut s = STATE.lock();
            for (repo, ctl, owner) in [
                ("/tmp/test-abort-a", &a, 900_001),
                ("/tmp/test-abort-b", &b, 900_002),
            ] {
                s.team_analyses.insert(
                    repo.into(),
                    HiddenRun {
                        ctl: ctl.clone(),
                        owner,
                        run: 0,
                    },
                );
            }
        }
        abort_team_analyses(Some(900_001));
        assert!(a.is_cancelled());
        assert!(!b.is_cancelled());
        let mut s = STATE.lock();
        s.team_analyses.remove("/tmp/test-abort-a");
        s.team_analyses.remove("/tmp/test-abort-b");
    }

    #[tokio::test]
    async fn unbound_floor_gets_empty_answers() {
        let ctx_floor = 900_100;
        assert!(team_repo_of(ctx_floor).is_none());
        assert!(scope_ctx(ctx_floor).await.is_none());
    }
}
