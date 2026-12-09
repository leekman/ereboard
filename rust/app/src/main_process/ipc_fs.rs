//! "IPC: filesystem", "IPC: git" and "IPC: storage" of `src/main/index.ts`. Every
//! handler checks its arguments like the original, then runs the (blocking) leaf
//! function through `spawn_blocking`.
//!
//! API (crate): [`handle`], [`schedule_auto_purge`].

use super::state::{PTY, STATE, app, harness_parent};
use super::{blocking, to_ipc};
use crate::config::read_config;
use crate::fs::{list_dir, read_file_binary, read_file_text, stat_abs, write_file_text};
use crate::git::{
    CompareMode, checkout_ref, compare_refs, get_branch, get_branches, get_commit_files, get_diff,
    get_file_at_rev, get_log_graph, get_status, is_repo, main_repo_root,
};
use crate::ipc::{Ctx, IpcResult, arg};
use crate::worktree_storage::{
    RemoveOpts, auto_purge, classify_paths, empty_trash_in_background, harness_homes,
    remove_worktrees, scan_storage,
};
use serde_json::{Value, json};

fn s(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

/// Run a blocking, serializable computation and hand its JSON back.
async fn run<T: serde::Serialize + Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> IpcResult {
    match blocking(f).await {
        Some(v) => to_ipc(v),
        None => Err("handler failed".into()),
    }
}

fn storage_homes() -> Vec<String> {
    let links = read_config().repo_harnesses.unwrap_or_default();
    harness_homes(&harness_parent(), links.values())
}

fn live_cwds() -> Vec<String> {
    // A spawn in progress already owns its fresh worktree before its PTY starts.
    let mut cwds: Vec<String> = PTY
        .list()
        .into_iter()
        .map(|p| p.cwd)
        .filter(|c| !c.is_empty())
        .collect();
    for h in super::state::HARNESSES.all() {
        cwds.extend(h.worktree_paths.lock().values().cloned());
    }
    cwds
}

/// Startup purge (opt-in), late enough for restored agents to be running.
const AUTO_PURGE_DELAY_MS: u64 = 2 * 60_000;

pub fn schedule_auto_purge() {
    // Leftovers of a removal interrupted by a quit.
    empty_trash_in_background(storage_homes());
    tauri::async_runtime::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(AUTO_PURGE_DELAY_MS)).await;
        if STATE.lock().app_quitting || read_config().auto_purge_worktrees != Some(true) {
            return;
        }
        let r = blocking(|| {
            let homes = storage_homes();
            let r = auto_purge(&homes, &live_cwds);
            empty_trash_in_background(homes);
            r
        })
        .await;
        match r {
            Some(r) => {
                let at = chrono::Utc::now().timestamp_millis();
                log::info!(
                    "[storage] auto-purge: {} worktree(s) removed, {} bytes freed",
                    r.removed.len(),
                    r.freed_bytes
                );
                STATE.lock().last_auto_purge = Some(json!({
                    "at": at, "count": r.removed.len(), "freedBytes": r.freed_bytes
                }));
            }
            None => log::error!("[storage] auto-purge failed"),
        }
    });
}

fn invalid() -> IpcResult {
    Ok(json!({ "ok": false, "error": "invalid args" }))
}

/// Reveal a path: a file in its folder (never opened), a folder opened.
fn reveal_path(p: &str) -> Value {
    let st = stat_abs(p);
    if !st.exists {
        return json!({ "ok": false, "error": "not found" });
    }
    let Some(app) = app() else {
        return json!({ "ok": false, "error": "no app" });
    };
    use tauri_plugin_opener::OpenerExt;
    let r = if st.is_file {
        app.opener().reveal_item_in_dir(&st.path)
    } else {
        app.opener().open_path(&st.path, None::<&str>)
    };
    match r {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    }
}

pub async fn handle(_ctx: &Ctx, channel: &str, args: &[Value]) -> Option<IpcResult> {
    let a0 = s(arg(args, 0));
    let a1 = s(arg(args, 1));
    Some(match channel {
        "fs:listDir" => match (a0, a1) {
            (Some(root), Some(rel)) => run(move || list_dir(&root, &rel)).await,
            _ => invalid(),
        },
        "fs:readFile" => match (a0, a1) {
            (Some(root), Some(rel)) => run(move || read_file_text(&root, &rel)).await,
            _ => invalid(),
        },
        "fs:readBinary" => match (a0, a1) {
            (Some(root), Some(rel)) => run(move || read_file_binary(&root, &rel, None)).await,
            _ => invalid(),
        },
        "fs:writeFile" => match (a0, a1, s(arg(args, 2))) {
            (Some(root), Some(rel), Some(content)) => {
                run(move || write_file_text(&root, &rel, &content)).await
            }
            _ => invalid(),
        },
        "fs:statAbs" => match a0.filter(|p| p.len() <= 4096 && !p.contains('\0')) {
            Some(p) => run(move || stat_abs(&p)).await,
            None => Ok(json!({ "exists": false, "isFile": false, "path": "" })),
        },
        "fs:revealPath" => {
            match a0.filter(|p| !p.is_empty() && p.len() <= 4096 && !p.contains('\0')) {
                Some(p) => Ok(blocking(move || reveal_path(&p))
                    .await
                    .unwrap_or(Value::Null)),
                None => Ok(json!({ "ok": false, "error": "bad request" })),
            }
        }
        "git:isRepo" => match a0 {
            Some(cwd) => run(move || is_repo(&cwd)).await,
            None => Ok(json!(false)),
        },
        "git:mainRepo" => match a0.filter(|c| !c.is_empty()) {
            Some(cwd) => run(move || main_repo_root(&cwd)).await,
            None => Ok(Value::Null),
        },
        "git:branch" => match a0 {
            Some(cwd) => run(move || get_branch(&cwd)).await,
            None => Ok(json!({ "error": "invalid cwd" })),
        },
        "git:status" => match a0 {
            Some(cwd) => run(move || get_status(&cwd)).await,
            None => Ok(json!({ "error": "invalid cwd" })),
        },
        "git:branches" => match a0 {
            Some(cwd) => run(move || get_branches(&cwd)).await,
            None => Ok(json!({ "error": "invalid cwd" })),
        },
        "git:diff" => match (a0, a1) {
            (Some(cwd), Some(rel)) => run(move || get_diff(&cwd, &rel)).await,
            _ => invalid(),
        },
        "git:logGraph" => match a0 {
            Some(cwd) => {
                let n = arg(args, 1).as_f64().unwrap_or(200.0);
                let count = n.clamp(1.0, 500.0) as i64;
                let off = arg(args, 2).as_f64().unwrap_or(0.0).max(0.0) as i64;
                run(move || get_log_graph(&cwd, count, off)).await
            }
            None => Ok(json!({ "error": "invalid args" })),
        },
        "git:commitFiles" => match (a0, a1) {
            (Some(cwd), Some(sha)) => run(move || get_commit_files(&cwd, &sha)).await,
            _ => Ok(json!({ "error": "invalid args" })),
        },
        "git:showFile" => match (a0, a1, s(arg(args, 2))) {
            (Some(cwd), Some(rev), Some(rel)) => {
                run(move || get_file_at_rev(&cwd, &rev, &rel)).await
            }
            _ => invalid(),
        },
        "git:compareRefs" => match (a0, a1, s(arg(args, 2))) {
            (Some(cwd), Some(base), Some(head)) => {
                let mode = if arg(args, 3).as_str() == Some("two") {
                    CompareMode::Two
                } else {
                    CompareMode::Three
                };
                run(move || compare_refs(&cwd, &base, &head, mode)).await
            }
            _ => Ok(json!({ "error": "invalid args" })),
        },
        "git:checkout" => match (a0, a1) {
            (Some(cwd), Some(rf)) => {
                // Never swap files under an actively-working agent: a live pty in this
                // tree that emitted output in the last 10s.
                let now = chrono::Utc::now().timestamp_millis();
                let prefix = if cwd.ends_with('/') {
                    cwd.clone()
                } else {
                    format!("{cwd}/")
                };
                let busy = PTY.list().into_iter().find(|p| {
                    (p.cwd == cwd || p.cwd.starts_with(&prefix)) && now - p.last_output_at < 10_000
                });
                if let Some(b) = busy {
                    return Some(Ok(json!({
                        "ok": false,
                        "error": format!("an agent is actively working in this repo ({}) — try again when it goes quiet", b.id)
                    })));
                }
                let detach = arg(args, 2) == &Value::Bool(true);
                run(move || checkout_ref(&cwd, &rf, detach)).await
            }
            _ => invalid(),
        },
        "storage:lastAutoPurge" => Ok(STATE.lock().last_auto_purge.clone().unwrap_or(Value::Null)),
        "storage:scan" => match blocking(|| scan_storage(&storage_homes(), &live_cwds())).await {
            Some(v) => to_ipc(v),
            None => Ok(json!({ "error": "scan failed" })),
        },
        "storage:remove" => {
            let strings = |v: &Value| -> Option<Vec<String>> {
                v.as_array()?
                    .iter()
                    .map(|x| x.as_str().map(str::to_string))
                    .collect()
            };
            let (Some(paths), Some(confirmed)) = (strings(arg(args, 0)), strings(arg(args, 1)))
            else {
                return Some(Ok(json!({ "error": "invalid args" })));
            };
            let r = blocking(move || {
                let homes = storage_homes();
                let r = remove_worktrees(
                    &paths,
                    &RemoveOpts {
                        homes: &homes,
                        confirmed: &confirmed,
                        live_cwds: &live_cwds,
                    },
                );
                empty_trash_in_background(homes);
                r
            })
            .await;
            match r {
                Some(v) => to_ipc(v),
                None => Ok(json!({ "error": "remove failed" })),
            }
        }
        "mission:worktrees" => {
            let Some(paths) = arg(args, 0).as_array().and_then(|a| {
                a.iter()
                    .map(|x| x.as_str().map(str::to_string))
                    .collect::<Option<Vec<_>>>()
            }) else {
                return Some(Ok(json!({ "error": "invalid args" })));
            };
            match blocking(move || classify_paths(&paths, &storage_homes())).await {
                Some(v) => to_ipc(v),
                None => Ok(json!({ "error": "classify failed" })),
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(s(&json!("a")), Some("a".into()));
        assert_eq!(s(&json!(1)), None);
    }

    #[test]
    fn reveal_of_a_missing_path() {
        assert_eq!(
            reveal_path("/definitely/not/here/x"),
            json!({ "ok": false, "error": "not found" })
        );
    }
}
