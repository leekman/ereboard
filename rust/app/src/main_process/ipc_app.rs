//! The app-level channels of `src/main/index.ts`: clipboard, folder picker, Terminal at
//! a folder, skills, setup catalog, composer attachments, quit confirmation, GitHub
//! issues, notifications toggle, `openExternal`, login item, and the sync clipboard read.
//!
//! API (crate): [`handle`], [`handle_sync`], [`skills_resource_dir`].

use super::state::{STATE, app};
use super::windows::teardown_and_quit;
use super::{blocking, to_ipc, write_patch};
use crate::config::read_config;
use crate::ipc::{Ctx, IpcResult, arg};
use crate::path_util::{basename, join, resolve};
use crate::skills::{install_skill, list_local_skills, load_catalog, uninstall_skill};
use serde_json::{Value, json};
use std::path::Path;
use tauri::Manager;
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

/// The bundled read-only `skills/` source dir copied into each agent's `.claude/skills/`.
pub fn skills_resource_dir() -> String {
    if crate::platform::is_packaged()
        && let Some(dir) = app().and_then(|a| a.path().resource_dir().ok())
    {
        return join(&[dir.to_string_lossy().as_ref(), "skills"]);
    }
    join(&[
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "..",
        "resources",
        "skills",
    ])
}

/// The host window of the sending floor (`hostWindowOf(evt.sender)`).
fn sender_window(ctx: &Ctx) -> Option<tauri::Window> {
    let id = ctx.floor_id()?;
    let host = STATE.lock().tabs.host_of(id)?;
    super::host_window::host_window(host)
}

/// `open -a Terminal <cwd>`.
fn open_terminal_at(cwd: &str) -> Value {
    match std::process::Command::new("open")
        .args(["-a", "Terminal", cwd])
        .output()
    {
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
        Ok(o) if o.status.success() => json!({ "ok": true }),
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            let code = o.status.code().map_or("null".into(), |c| c.to_string());
            json!({ "ok": false, "error": if err.is_empty() { format!("open exited {code}") } else { err } })
        }
    }
}

/// Which external tools are actually here (a PATH resolution, never a spawn).
fn tools_status() -> Vec<Value> {
    let win = cfg!(windows);
    shared_core::port::tool_catalog()
        .unwrap_or_default()
        .into_iter()
        .map(crate::js_value::strip_undefined)
        .map(|mut spec| {
            let install = spec
                .get("install")
                .and_then(|i| i.get(if win { "win32" } else { "posix" }))
                .cloned()
                .unwrap_or(Value::Null);
            let bin = spec.get("bin").and_then(Value::as_str).map(str::to_string);
            let path = bin.as_deref().filter(|b| !b.is_empty()).and_then(|b| {
                let resolved = crate::shell_env::resolve_command(b);
                (resolved != b && Path::new(&resolved).exists()).then_some(resolved)
            });
            if let Value::Object(o) = &mut spec {
                o.insert("installCommand".into(), install);
                o.insert("found".into(), json!(path.is_some()));
                o.insert("path".into(), json!(path));
            }
            spec
        })
        .collect()
}

/// The clipboard image as a temp PNG, attachable by path.
fn save_clipboard_image() -> Value {
    let Some(app) = app() else {
        return json!({ "ok": false, "error": "no app" });
    };
    let img = match app.clipboard().read_image() {
        Ok(i) if i.width() > 0 && i.height() > 0 => i,
        _ => return json!({ "ok": false, "error": "no image in clipboard" }),
    };
    let write = || -> Result<Value, String> {
        let dir = join(&[
            std::env::temp_dir().to_string_lossy().as_ref(),
            "cth-pastes",
        ]);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let name = format!("paste-{}.png", chrono::Utc::now().timestamp_millis());
        let dest = join(&[dir.as_str(), name.as_str()]);
        let file = std::fs::File::create(&dest).map_err(|e| e.to_string())?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.width(), img.height());
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(img.rgba()).map_err(|e| e.to_string())?;
        Ok(json!({ "ok": true, "file": { "path": dest, "name": name } }))
    };
    write().unwrap_or_else(|e| json!({ "ok": false, "error": e }))
}

/// Settings panes / https only, so the renderer can't shell arbitrary schemes.
fn external_url_allowed(url: &str) -> bool {
    url.starts_with("x-apple.systempreferences:")
        || url.starts_with("ms-settings:")
        || url.starts_with("https://")
}

/// A skill path is revealed only inside a managed skills directory.
fn skill_in_root(path: &str, home: &str, repos: &[String]) -> bool {
    let target = resolve(&[path]);
    let sep = std::path::MAIN_SEPARATOR;
    let roots = [
        join(&[home, ".claude", "skills"]),
        join(&[home, ".config", "opencode"]),
    ];
    roots
        .iter()
        .chain(repos.iter())
        .any(|r| target.starts_with(&format!("{}{sep}", resolve(&[r.as_str()]))))
}

pub async fn handle(ctx: &Ctx, channel: &str, args: &[Value]) -> Option<IpcResult> {
    Some(match channel {
        "app:copyToClipboard" => {
            let Some(text) = arg(args, 0).as_str() else {
                return Some(Ok(json!({ "ok": false, "error": "invalid text" })));
            };
            match app().map(|a| a.clipboard().write_text(text.to_string())) {
                Some(Ok(())) => Ok(json!({ "ok": true })),
                Some(Err(e)) => Ok(json!({ "ok": false, "error": e.to_string() })),
                None => Ok(json!({ "ok": false, "error": "no app" })),
            }
        }
        "app:readClipboard" => Ok(json!(read_clipboard())),
        "dialog:chooseFolder" => {
            let Some(win) = sender_window(ctx) else {
                return Some(Ok(json!({ "ok": false, "error": "no window" })));
            };
            let picked = blocking(move || {
                win.app_handle()
                    .dialog()
                    .file()
                    .set_parent(&win)
                    .set_title("Pick a folder")
                    .set_can_create_directories(true)
                    .blocking_pick_folder()
            })
            .await
            .flatten();
            match picked.and_then(|p| p.into_path().ok()) {
                Some(p) => Ok(json!({ "ok": true, "path": p.to_string_lossy() })),
                None => Ok(json!({ "ok": false, "error": "cancelled" })),
            }
        }
        "terminal:openAtFolder" => match arg(args, 0).as_str().filter(|c| !c.is_empty()) {
            None => Ok(json!({ "ok": false, "error": "invalid cwd" })),
            Some(cwd) => {
                let cwd = cwd.to_string();
                Ok(blocking(move || open_terminal_at(&cwd))
                    .await
                    .unwrap_or(Value::Null))
            }
        },
        "skills:local" => {
            let cfg = read_config();
            let mut cwds: Vec<String> = Vec::new();
            if let Some(c) = arg(args, 0).as_str().filter(|c| !c.is_empty()) {
                cwds.push(c.to_string());
            }
            cwds.extend(cfg.registered_repos);
            let bundled = skills_resource_dir();
            let r = blocking(move || list_local_skills(&cwds, Some(&bundled))).await;
            match r {
                Some(v) => to_ipc(v),
                None => {
                    log::error!("[skills] local scan failed");
                    Ok(json!([]))
                }
            }
        }
        "skills:catalog" => {
            let cache = join(&[
                crate::platform::user_data_dir().to_string_lossy().as_ref(),
                "skill-catalog.json",
            ]);
            let force = arg(args, 0) == &Value::Bool(true);
            match blocking(move || load_catalog(&cache, force)).await {
                Some(v) => to_ipc(v),
                None => Err("catalog failed".into()),
            }
        }
        "skills:install" => match (arg(args, 0).as_str(), arg(args, 1).as_str()) {
            (Some(url), Some(name)) => {
                let (url, name) = (url.to_string(), name.to_string());
                match blocking(move || install_skill(&url, &name)).await {
                    Some(v) => to_ipc(v),
                    None => Ok(json!({ "ok": false, "error": "install failed" })),
                }
            }
            _ => Ok(json!({ "ok": false, "error": "bad request" })),
        },
        "skills:uninstall" => match arg(args, 0).as_str() {
            Some(p) => {
                let repos = read_config().registered_repos;
                let p = p.to_string();
                match blocking(move || uninstall_skill(&p, &repos)).await {
                    Some(v) => to_ipc(v),
                    None => Ok(json!({ "ok": false, "error": "uninstall failed" })),
                }
            }
            None => Ok(json!({ "ok": false, "error": "bad request" })),
        },
        "skills:reveal" => {
            let Some(p) = arg(args, 0).as_str().filter(|p| !p.trim().is_empty()) else {
                return Some(Ok(json!({ "ok": false, "error": "bad request" })));
            };
            let home = crate::platform::home_dir().to_string_lossy().to_string();
            if !skill_in_root(p, &home, &read_config().registered_repos) {
                return Some(Ok(
                    json!({ "ok": false, "error": "outside a managed skills directory" }),
                ));
            }
            if let Some(a) = app() {
                let _ = a.opener().reveal_item_in_dir(resolve(&[p]));
            }
            Ok(json!({ "ok": true }))
        }
        "tools:status" => match blocking(tools_status).await {
            Some(v) => to_ipc(v),
            None => Ok(json!([])),
        },
        "dialog:attachFiles" => {
            let Some(win) = sender_window(ctx) else {
                return Some(Ok(json!({ "ok": false, "error": "no window" })));
            };
            let picked = blocking(move || {
                win.app_handle()
                    .dialog()
                    .file()
                    .set_parent(&win)
                    .set_title("Attach images or files")
                    .add_filter(
                        "Images",
                        &[
                            "png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "heic", "tiff",
                            "avif",
                        ],
                    )
                    .add_filter("All Files", &["*"])
                    .blocking_pick_files()
            })
            .await
            .flatten();
            let files: Vec<Value> = picked
                .unwrap_or_default()
                .into_iter()
                .filter_map(|f| f.into_path().ok())
                .map(|p| {
                    let p = p.to_string_lossy().to_string();
                    json!({ "path": p, "name": basename(&p) })
                })
                .collect();
            if files.is_empty() {
                Ok(json!({ "ok": false, "error": "cancelled" }))
            } else {
                Ok(json!({ "ok": true, "files": files }))
            }
        }
        "clipboard:saveImage" => Ok(blocking(save_clipboard_image).await.unwrap_or(Value::Null)),
        "app:confirmClose" => {
            // A hard quit cancels a closing time in progress, in every hive.
            super::runtime::cancel_closing_times();
            teardown_and_quit();
            Ok(Value::Null)
        }
        // The modal closes on the renderer side; main has nothing to undo.
        "app:cancelClose" => Ok(Value::Null),
        "github:issues" => match arg(args, 0).as_str() {
            Some(cwd) => {
                let cwd = cwd.to_string();
                match blocking(move || crate::github::list_issues(&cwd)).await {
                    Some(v) => to_ipc(v),
                    None => Ok(json!({ "ok": false, "error": "gh failed" })),
                }
            }
            None => Ok(json!({ "ok": false, "error": "no cwd" })),
        },
        "app:setNotifications" => {
            let on = arg(args, 0) == &Value::Bool(true);
            match write_patch(json!({ "notifications": on })) {
                Ok(c) => to_ipc(c),
                Err(e) => Err(e),
            }
        }
        "app:openExternal" => {
            let Some(url) = arg(args, 0).as_str().filter(|u| external_url_allowed(u)) else {
                return Some(Ok(json!({ "ok": false, "error": "blocked url" })));
            };
            if let Some(a) = app() {
                let _ = a.opener().open_url(url, None::<&str>);
            }
            Ok(json!({ "ok": true }))
        }
        "app:setLoginItem" => {
            use tauri_plugin_autostart::ManagerExt;
            let Some(a) = app() else {
                return Some(Ok(json!(false)));
            };
            let launcher = a.autolaunch();
            let _ = if arg(args, 0) == &Value::Bool(true) {
                launcher.enable()
            } else {
                launcher.disable()
            };
            Ok(json!(launcher.is_enabled().unwrap_or(false)))
        }
        _ => return None,
    })
}

fn read_clipboard() -> String {
    app()
        .and_then(|a| a.clipboard().read_text().ok())
        .unwrap_or_default()
}

/// `app:readClipboardSync`: the terminal paste shortcut reads inside its keydown.
pub fn handle_sync(channel: &str) -> Option<Value> {
    match channel {
        "app:readClipboardSync" => Some(json!(read_clipboard())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_urls_are_restricted() {
        assert!(external_url_allowed("https://example.com"));
        assert!(external_url_allowed(
            "x-apple.systempreferences:com.apple.preference"
        ));
        assert!(external_url_allowed("ms-settings:privacy"));
        assert!(!external_url_allowed("http://example.com"));
        assert!(!external_url_allowed("file:///etc/passwd"));
    }

    #[test]
    fn skills_reveal_stays_in_managed_roots() {
        let repos = vec!["/code/repo".to_string()];
        assert!(skill_in_root("/home/u/.claude/skills/x", "/home/u", &repos));
        assert!(skill_in_root(
            "/code/repo/.claude/skills/y",
            "/home/u",
            &repos
        ));
        assert!(!skill_in_root(
            "/home/u/.claude/skillsevil",
            "/home/u",
            &repos
        ));
        assert!(!skill_in_root("/etc/passwd", "/home/u", &repos));
    }

    #[test]
    fn tools_status_has_the_probe_fields() {
        let rows = tools_status();
        assert!(!rows.is_empty());
        for r in rows {
            assert!(r.get("found").is_some_and(Value::is_boolean));
            assert!(r.get("installCommand").is_some());
        }
    }

    #[test]
    fn dev_skills_dir_points_at_resources() {
        assert!(skills_resource_dir().ends_with("resources/skills"));
    }
}
