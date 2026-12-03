//! `hive:*` (multi-agent coordination), `control:*` (operator control over agents),
//! `hive:agentContext` / `hive:agentConversation`, `hive:textSearch`, closing time
//! (`app:startClosingTime` / `app:cancelClosingTime`) and `app:resetAll`.
//!
//! Every handler resolves the hive of the SENDING floor (after its in-flight attach).
//! No hive → reads answer the type's empty value, writes `{ ok: false, error: 'no hive' }`.

use super::runtime::{Hive, cancel_closing_times, start_closing_time, stop_all_runtimes_quietly};
use super::state::{PERSIST, PTY, STATE, app, runtime_ready};
use super::{blocking, to_ipc, write_patch};
use crate::config::read_config;
use crate::ipc::{Ctx, IpcResult, arg};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

fn no_hive() -> Value {
    json!({ "ok": false, "error": "no hive" })
}

/// `(poId, slug)` of `hive:sendPlanHandoff`: both must be non-empty strings.
fn parse_handoff_args(args: &[Value]) -> Option<(String, String)> {
    let po = arg(args, 0).as_str().filter(|s| !s.is_empty())?.to_string();
    let slug = arg(args, 1).as_str().filter(|s| !s.is_empty())?.to_string();
    Some((po, slug))
}

/// One `hive:textSearch` hit.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct SearchHit {
    pub source: String,
    pub excerpt: String,
}

/// Case-insensitive search of board.md, tasks.json and every agent's memory.md: at most
/// 3 hits per file, ~40 chars of context on either side.
pub fn search_hive_files(root: &str, query: &str) -> Vec<SearchHit> {
    let q: Vec<char> = query.to_lowercase().chars().collect();
    let root = Path::new(root);
    let mut targets = vec![
        (root.join("board.md"), "board.md".to_string()),
        (root.join("tasks.json"), "tasks.json".to_string()),
    ];
    if let Ok(rd) = std::fs::read_dir(root.join("agents")) {
        let mut ids: Vec<String> = rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        ids.sort();
        for id in ids {
            targets.push((
                root.join("agents").join(&id).join("memory.md"),
                format!("{id}/memory.md"),
            ));
        }
    }
    let mut out = vec![];
    for (path, source) in targets {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut hits = 0;
        for line in text.split('\n') {
            if hits >= 3 {
                break;
            }
            let lower: Vec<char> = line.to_lowercase().chars().collect();
            let chars: Vec<char> = if lower.len() == line.chars().count() {
                line.chars().collect()
            } else {
                lower.clone()
            };
            if q.is_empty() || q.len() > lower.len() {
                continue;
            }
            let Some(idx) = lower.windows(q.len()).position(|w| w == q.as_slice()) else {
                continue;
            };
            let start = idx.saturating_sub(40);
            let end = (idx + q.len() + 40).min(chars.len());
            let excerpt: String = chars[start..end].iter().collect();
            out.push(SearchHit {
                source: source.clone(),
                excerpt: excerpt.trim().to_string(),
            });
            hits += 1;
        }
    }
    out
}

async fn ready(ctx: &Ctx) -> Option<Arc<Hive>> {
    runtime_ready(ctx.floor_id().unwrap_or(0)).await
}

async fn reset_all() -> IpcResult {
    STATE.lock().allow_quit = true;
    let runtimes = super::state::HARNESSES.all();
    let wipe: Vec<String> = runtimes.iter().filter_map(|h| h.hive.root()).collect();
    super::schedule::clear_mission_timers();
    super::schedule::clear_context_timers();
    stop_all_runtimes_quietly().await;
    PERSIST.lock().close();
    PTY.kill_all();
    for h in &runtimes {
        h.hive.remove_exposed_codex_data();
    }
    let homes: Vec<String> = {
        let mut homes: Vec<String> = runtimes.iter().map(|h| h.home().to_string()).collect();
        if let Some(last) = read_config().harness_home.filter(|h| !h.is_empty()) {
            let n = crate::harness_key::normalize_home(&last);
            if !homes.contains(&n) {
                homes.push(n);
            }
        }
        homes
    };
    blocking(move || {
        for dir in wipe {
            if let Err(e) = std::fs::remove_dir_all(&dir)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                log::error!("[reset] rm {dir} {e}");
            }
        }
        // The legacy shared roster retires with the hive (archived, not deleted).
        crate::roster::RosterStore::new(|| read_config().harness_home, None).archive();
        for home in homes {
            for r in crate::roster::list_repo_rosters(&home) {
                super::floors::roster_for_repo(&home, &r.repo_root)
                    .lock()
                    .archive();
            }
        }
        if let Err(e) = crate::config::reset_config() {
            log::error!("[reset] resetConfig: {e}");
        }
    })
    .await;
    if let Some(app) = app() {
        app.restart();
    }
    Ok(Value::Null)
}

pub async fn handle(ctx: &Ctx, channel: &str, args: &[Value]) -> Option<IpcResult> {
    let a0 = arg(args, 0);
    let id = a0.as_str().map(str::to_string);
    Some(match channel {
        "hive:registry" => match ready(ctx).await {
            Some(h) => Ok(h.hive.registry_json()),
            None => Ok(json!({ "godId": null, "agents": {} })),
        },
        "hive:renameAgent" => {
            let (Some(id), Some(name)) = (id, arg(args, 1).as_str()) else {
                return Some(Ok(
                    json!({ "ok": false, "error": "Invalid rename request" }),
                ));
            };
            match ready(ctx).await {
                Some(h) => to_ipc(h.hive.rename_agent(&id, name)),
                None => Ok(no_hive()),
            }
        }
        "hive:setAgentHold" => {
            let (Some(id), Some(hold)) = (id, arg(args, 1).as_bool()) else {
                return Some(Ok(json!({ "ok": false, "error": "Invalid hold request" })));
            };
            match ready(ctx).await {
                Some(h) => to_ipc(h.hive.set_agent_hold(&id, hold)),
                None => Ok(no_hive()),
            }
        }
        "hive:tasks" => match ready(ctx).await {
            Some(h) => Ok(h.hive.tasks()),
            None => Ok(json!({ "tasks": [] })),
        },
        "hive:memory" => match (id, ready(ctx).await) {
            (Some(id), Some(h)) => Ok(json!(h.hive.memory(&id))),
            _ => Ok(json!("")),
        },
        "hive:inbox" => match (id, ready(ctx).await) {
            (Some(id), Some(h)) => to_ipc(h.hive.inbox(&id)),
            _ => Ok(json!([])),
        },
        "hive:inboxMessages" => {
            let ids: Option<Vec<String>> = arg(args, 1).as_array().map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            });
            match (id, ids) {
                (Some(id), Some(ids)) => match ready(ctx).await {
                    Some(h) => to_ipc(h.hive.inbox_messages_by_id(&id, &ids)),
                    None => Ok(json!([])),
                },
                _ => Ok(json!([])),
            }
        }
        "hive:send" => {
            let Some(h) = ready(ctx).await.filter(|h| h.hive.enabled()) else {
                return Some(Ok(no_hive()));
            };
            let sender = arg(args, 1).as_str().unwrap_or("system").to_string();
            let partial = if a0.is_object() {
                a0.clone()
            } else {
                json!({})
            };
            match h.hive.send(&partial, &sender) {
                Ok(msg) => Ok(json!({ "ok": true, "message": msg })),
                Err(e) => Err(e),
            }
        }
        "hive:poPlans" => match (id, ready(ctx).await) {
            (Some(id), Some(h)) => to_ipc(h.hive.po_plans(&id)),
            _ => Ok(json!([])),
        },
        "hive:poPlanFile" => {
            let which = arg(args, 2).as_str().unwrap_or("").to_string();
            let slug = arg(args, 1).as_str().unwrap_or("").to_string();
            match (id, ready(ctx).await) {
                (Some(id), Some(h)) => Ok(json!(h.hive.po_plan_file(&id, &slug, &which))),
                _ => Ok(Value::Null),
            }
        }
        "hive:sendPlanHandoff" => {
            let Some((po, slug)) = parse_handoff_args(args) else {
                return Some(Ok(json!({ "ok": false, "error": "invalid plan handoff" })));
            };
            let Some(h) = ready(ctx).await.filter(|h| h.hive.enabled()) else {
                return Some(Ok(no_hive()));
            };
            match h.hive.send_plan_handoff(&po, &slug) {
                Ok(msg) => Ok(json!({ "ok": true, "message": msg })),
                Err(e) => Ok(json!({ "ok": false, "error": e })),
            }
        }
        "hive:patchTask" => {
            let patch = arg(args, 1);
            let Some(id) = id.filter(|i| !i.is_empty()).filter(|_| patch.is_object()) else {
                return Some(Ok(json!({ "ok": false, "error": "invalid task patch" })));
            };
            let Some(h) = ready(ctx).await.filter(|h| h.hive.enabled()) else {
                return Some(Ok(no_hive()));
            };
            Ok(json!({ "ok": h.hive.patch_task(&id, patch).unwrap_or(false) }))
        }
        "hive:deleteTask" => {
            let Some(id) = id.filter(|i| !i.is_empty()) else {
                return Some(Ok(json!({ "ok": false, "error": "invalid task id" })));
            };
            let Some(h) = ready(ctx).await.filter(|h| h.hive.enabled()) else {
                return Some(Ok(no_hive()));
            };
            Ok(json!({ "ok": h.hive.delete_task(&id).unwrap_or(false) }))
        }
        "hive:patchAgentRole" => {
            let Some(id) = id else {
                return Some(Ok(json!({ "ok": false, "error": "invalid id" })));
            };
            let Some(role) = arg(args, 1).as_str() else {
                return Some(Ok(json!({ "ok": false, "error": "invalid role" })));
            };
            let Some(h) = ready(ctx).await.filter(|h| h.hive.enabled()) else {
                return Some(Ok(no_hive()));
            };
            to_ipc(h.hive.patch_agent_role(&id, role))
        }
        "hive:agentContext" => {
            let Some(agent) = id else {
                return Some(Ok(Value::Null));
            };
            let Some(tp) = ready(ctx)
                .await
                .and_then(|h| h.hook_server.transcript_path(&agent))
            else {
                return Some(Ok(Value::Null));
            };
            let tokens = blocking(move || crate::transcript::read_context_tokens(&tp))
                .await
                .flatten()
                .unwrap_or(0.0);
            Ok(json!(tokens))
        }
        "hive:agentConversation" => {
            let Some(agent) = id else {
                return Some(Ok(Value::Null));
            };
            let Some(h) = ready(ctx).await else {
                return Some(Ok(Value::Null));
            };
            static SID: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[A-Za-z0-9_-]+$").expect("regex"));
            let tp = h.hook_server.transcript_path(&agent).or_else(|| {
                let sid = h.hive.last_session(&agent)?;
                let cwd = h.hive.registry().agents.get(&agent)?.cwd.clone()?;
                (SID.is_match(&sid) && !cwd.is_empty()).then(|| {
                    crate::path_util::join(&[
                        crate::transcript::project_dir(&cwd),
                        format!("{sid}.jsonl"),
                    ])
                })
            });
            let Some(tp) = tp else {
                return Some(Ok(Value::Null));
            };
            let known = arg(args, 2).as_str() == Some(tp.as_str());
            let from = arg(args, 1)
                .as_f64()
                .filter(|o| o.is_finite() && known)
                .map_or(-1, |o| o as i64);
            let p = tp.clone();
            match blocking(move || crate::conversation::read_conversation(&p, from))
                .await
                .flatten()
            {
                Some(chunk) => {
                    let mut v = to_ipc(chunk).unwrap_or(json!({}));
                    v["path"] = json!(tp);
                    Ok(v)
                }
                None => Ok(Value::Null),
            }
        }
        "hive:textSearch" => {
            let Some(q) = id.filter(|q| !q.trim().is_empty()) else {
                return Some(Ok(json!({ "ok": false, "results": [] })));
            };
            let Some(root) = ready(ctx).await.and_then(|h| h.hive.root()) else {
                return Some(Ok(json!({ "ok": false, "results": [] })));
            };
            let results = blocking(move || search_hive_files(&root, &q))
                .await
                .unwrap_or_default();
            Ok(json!({ "ok": true, "results": results }))
        }
        "control:pause"
        | "control:resume"
        | "control:steer"
        | "control:halt"
        | "control:snapshot"
        | "control:autoDelivery" => {
            let h = ready(ctx).await;
            let (Some(agent), Some(h)) = (id, h) else {
                return Some(Ok(Value::Null));
            };
            let ctl = &h.control;
            match channel {
                "control:pause" => ctl.pause(&agent, arg(args, 1).as_bool() == Some(true)),
                "control:resume" => ctl.resume(&agent),
                "control:halt" => ctl.halt(&agent),
                "control:steer" => {
                    let Some(text) = arg(args, 1).as_str() else {
                        return Some(Ok(Value::Null));
                    };
                    ctl.steer(&agent, text);
                }
                "control:autoDelivery" => {
                    let on = arg(args, 1).as_bool() == Some(true);
                    ctl.pause_auto_delivery(&agent, on);
                    // Persisted qualified (`key:agentId`): another hive's agent is untouched.
                    let list = read_config()
                        .auto_delivery_paused_agents
                        .unwrap_or_default();
                    let next =
                        crate::agent_keys::with_auto_delivery_paused(&h.key, &agent, on, &list);
                    if let Err(e) = write_patch(json!({ "autoDeliveryPausedAgents": next })) {
                        log::error!("[control] autoDelivery: {e}");
                    }
                }
                _ => {}
            }
            to_ipc(ctl.snapshot(&agent))
        }
        "app:startClosingTime" => Ok(start_closing_time()),
        "app:cancelClosingTime" => {
            cancel_closing_times();
            Ok(Value::Null)
        }
        "app:resetAll" => reset_all().await,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_handoff_args_requires_two_non_empty_strings() {
        let ok = [json!("po-1"), json!("my-plan")];
        assert_eq!(
            parse_handoff_args(&ok),
            Some(("po-1".to_string(), "my-plan".to_string()))
        );
        assert_eq!(parse_handoff_args(&[json!("po-1")]), None);
        assert_eq!(parse_handoff_args(&[json!("po-1"), json!("")]), None);
        assert_eq!(parse_handoff_args(&[json!(""), json!("x")]), None);
        assert_eq!(parse_handoff_args(&[json!(1), json!("x")]), None);
    }

    #[test]
    fn text_search_limits_and_context() {
        let d = tempfile::tempdir().expect("tempdir");
        let root = d.path();
        std::fs::write(
            root.join("board.md"),
            "Alpha one\nalpha two\nALPHA three\nalpha four\nnothing",
        )
        .expect("board");
        std::fs::create_dir_all(root.join("agents/dev")).expect("mkdir");
        let long = format!("{}needle{}", "x".repeat(60), "y".repeat(60));
        std::fs::write(root.join("agents/dev/memory.md"), &long).expect("memory");
        let r = root.to_string_lossy();
        let hits = search_hive_files(&r, "alpha");
        assert_eq!(hits.len(), 3);
        assert!(hits.iter().all(|h| h.source == "board.md"));
        let hits = search_hive_files(&r, "NEEDLE");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].source, "dev/memory.md");
        assert_eq!(
            hits[0].excerpt,
            format!("{}needle{}", "x".repeat(40), "y".repeat(40))
        );
        assert!(search_hive_files(&r, "absent").is_empty());
    }
}
