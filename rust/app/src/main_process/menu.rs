//! The application menu (`installAppMenu` / `viewMenu` of `index.ts`) and the tab
//! bar's context menu (`tabs:contextMenu`). Menu events land in [`on_menu_event`].
//!
//! Items that may open a blocking dialog (Close Tab) run off the main thread. The quit
//! item is ours (not the predefined one) so it goes through `before_quit`, like
//! Electron's `before-quit`.

use super::state::{STATE, app, floor_label};
use super::windows::{
    MoveTo, before_quit, close_active_tab, close_tab, focused_floor, focused_host, move_floor,
    open_floor, open_tab,
};
use tauri::menu::{Menu, MenuBuilder, MenuEvent, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Manager};

/// The View menu's zoom step (Electron zoom level → factor `1.2^level`).
fn zoom_factor(level: f64) -> f64 {
    1.2f64.powf(level)
}

/// Build + install the application menu, with or without multiWindow.
pub fn install_app_menu(app: &AppHandle, multi_window: bool) -> tauri::Result<()> {
    let is_mac = cfg!(target_os = "macos");
    let item = |id: &str, text: &str, acc: &str| {
        MenuItemBuilder::with_id(id, text)
            .accelerator(acc)
            .build(app)
    };
    let mut file = SubmenuBuilder::new(app, "File");
    if multi_window {
        // Off macOS, plain Ctrl+T / Ctrl+W belong to the floors' terminals.
        file = file
            .item(&item(
                "file:new_tab",
                "New Tab",
                if is_mac {
                    "CmdOrCtrl+T"
                } else {
                    "Ctrl+Shift+T"
                },
            )?)
            .item(&item("file:new_window", "New Window", "CmdOrCtrl+Shift+N")?)
            .separator()
            .item(&item(
                "file:close_tab",
                "Close Tab",
                if is_mac {
                    "CmdOrCtrl+W"
                } else {
                    "Ctrl+Shift+W"
                },
            )?);
    } else {
        file = file.item(&item(
            "file:close_window",
            "Close Window",
            if is_mac {
                "CmdOrCtrl+W"
            } else {
                "Ctrl+Shift+W"
            },
        )?);
    }
    let quit = item("app:quit", "Quit Ereboard", "CmdOrCtrl+Q")?;
    if !is_mac {
        file = file.separator().item(&quit);
    }
    let file = file.build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()?;
    let view = SubmenuBuilder::new(app, "View")
        .item(&item("view:reload", "Reload", "CmdOrCtrl+R")?)
        .item(&item(
            "view:force_reload",
            "Force Reload",
            "CmdOrCtrl+Shift+R",
        )?)
        .item(&item(
            "view:devtools",
            "Toggle Developer Tools",
            if is_mac {
                "Alt+CmdOrCtrl+I"
            } else {
                "Ctrl+Shift+I"
            },
        )?)
        .separator()
        .item(&item("view:zoom_reset", "Actual Size", "CmdOrCtrl+0")?)
        .item(&item("view:zoom_in", "Zoom In", "CmdOrCtrl+=")?)
        .item(&item("view:zoom_out", "Zoom Out", "CmdOrCtrl+-")?)
        .separator()
        .fullscreen()
        .build()?;
    // Off macOS no 'close' role with a registered Ctrl+W in the Window menu.
    let window = SubmenuBuilder::new(app, "Window")
        .minimize()
        .maximize()
        .build()?;
    let mut menu = MenuBuilder::new(app);
    if is_mac {
        let app_menu = SubmenuBuilder::new(app, "Ereboard")
            .about(None)
            .separator()
            .services()
            .separator()
            .hide()
            .hide_others()
            .show_all()
            .separator()
            .item(&quit)
            .build()?;
        menu = menu.item(&app_menu);
    }
    let menu = menu
        .item(&file)
        .item(&edit)
        .item(&view)
        .item(&window)
        .build()?;
    app.set_menu(menu)?;
    Ok(())
}

/// Every menu click (application menu and tab context menus).
pub fn on_menu_event(_app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref().to_string();
    match id.as_str() {
        "file:new_tab" => {
            open_tab(None);
        }
        "file:new_window" => {
            open_floor();
        }
        "file:close_tab" => {
            tauri::async_runtime::spawn_blocking(close_active_tab);
        }
        "file:close_window" => {
            if let Some(w) = focused_host().and_then(super::host_window::host_window) {
                let _ = w.close();
            }
        }
        "app:quit" => before_quit(),
        "view:reload" | "view:force_reload" => on_floor(|wv, _| {
            let _ = wv.reload();
        }),
        "view:devtools" => on_floor(|_wv, _| {
            #[cfg(debug_assertions)]
            {
                if _wv.is_devtools_open() {
                    _wv.close_devtools();
                } else {
                    _wv.open_devtools();
                }
            }
        }),
        "view:zoom_reset" => on_floor(|wv, id| set_zoom(wv, id, |_| 0.0)),
        "view:zoom_in" => on_floor(|wv, id| set_zoom(wv, id, |z| z + 0.5)),
        "view:zoom_out" => on_floor(|wv, id| set_zoom(wv, id, |z| z - 0.5)),
        other => on_tab_menu(other),
    }
}

/// Every View item acts on the focused host's ACTIVE floor.
fn on_floor(f: impl FnOnce(&tauri::Webview, u32)) {
    let Some(id) = focused_floor() else { return };
    if let Some(wv) = app().and_then(|a| a.get_webview(&floor_label(id))) {
        f(&wv, id);
    }
}

pub(super) fn set_zoom(wv: &tauri::Webview, id: u32, next: impl FnOnce(f64) -> f64) {
    let level = {
        let mut s = STATE.lock();
        let cur = s.zoom_levels.get(&id).copied().unwrap_or(0.0);
        let level = next(cur);
        s.zoom_levels.insert(id, level);
        level
    };
    let _ = wv.set_zoom(zoom_factor(level));
    // The title bar's zoom control follows every change (menu, keys, its buttons).
    if let Some(app) = app() {
        crate::events::emit_to(
            &app,
            wv.label(),
            "floor:zoomChanged",
            serde_json::json!(zoom_percent(level)),
        );
    }
}

/// The zoom level as the percentage the title bar shows.
pub(super) fn zoom_percent(level: f64) -> u32 {
    (zoom_factor(level) * 100.0).round() as u32
}

/// `tabctx:<action>:<floor>[:<host>]`.
fn on_tab_menu(id: &str) {
    let parts: Vec<&str> = id.split(':').collect();
    let num = |i: usize| parts.get(i).and_then(|p| p.parse::<u32>().ok());
    match (parts.first().copied(), parts.get(1).copied(), num(2)) {
        (Some("tabctx"), Some("detach"), Some(floor)) => move_floor(floor, MoveTo::New, None),
        (Some("tabctx"), Some("move"), Some(floor)) => {
            if let Some(host) = num(3) {
                move_floor(floor, MoveTo::Host(host), None);
            }
        }
        (Some("tabctx"), Some("close"), Some(floor)) => {
            tauri::async_runtime::spawn_blocking(move || close_tab(floor));
        }
        _ => {}
    }
}

fn tab_menu(app: &AppHandle, host: u32, floor: u32) -> tauri::Result<Menu<tauri::Wry>> {
    let (others, count) = {
        let s = STATE.lock();
        let others: Vec<u32> = s
            .hosts
            .keys()
            .copied()
            .filter(|h| *h != host && !s.closing_hosts.contains(h))
            .collect();
        (others, s.tabs.tabs_of(host).len())
    };
    let mut menu = MenuBuilder::new(app);
    let mut any = false;
    if count > 1 {
        menu = menu.text(format!("tabctx:detach:{floor}"), "Detach to New Window");
        any = true;
    }
    if !others.is_empty() {
        let mut sub = SubmenuBuilder::new(app, "Move to Window");
        for h in others {
            let title = super::host_window::host_window(h)
                .and_then(|w| w.title().ok())
                .unwrap_or_else(|| "Ereboard".into());
            sub = sub.text(format!("tabctx:move:{floor}:{h}"), title);
        }
        menu = menu.item(&sub.build()?);
        any = true;
    }
    if any {
        menu = menu.separator();
    }
    menu.text(format!("tabctx:close:{floor}"), "Close Tab")
        .build()
}

/// `tabs:contextMenu`: Detach / Move to Window / Close Tab, popped over the host.
pub fn popup_tab_menu(host: u32, floor: u32) {
    let Some(app) = app() else { return };
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(win) = super::host_window::host_window(host) else {
            return;
        };
        match tab_menu(&handle, host, floor) {
            Ok(menu) => {
                let _ = win.popup_menu(&menu);
            }
            Err(e) => log::error!("[menu] tab menu: {e}"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_steps_like_electron() {
        assert_eq!(zoom_factor(0.0), 1.0);
        assert!((zoom_factor(0.5) - 1.0954).abs() < 1e-3);
        assert!(zoom_factor(-0.5) < 1.0);
        assert_eq!(zoom_percent(0.0), 100);
        assert_eq!(zoom_percent(0.5), 110);
    }

    /// Tauri drops an accelerator it cannot parse without a word (Electron's
    /// `CmdOrCtrl+Plus` left Zoom In without a shortcut): every one must parse.
    #[test]
    fn every_accelerator_parses() {
        let src = include_str!("menu.rs");
        let re = regex::Regex::new(r#""((?:CmdOrCtrl|Ctrl|Alt|Shift|Cmd)\+[^"]+)""#).unwrap();
        let accels: Vec<&str> = re
            .captures_iter(src)
            .map(|c| c.get(1).unwrap().as_str())
            .collect();
        assert!(accels.len() > 10, "{accels:?}");
        for a in accels {
            assert!(
                a.parse::<muda::accelerator::Accelerator>().is_ok(),
                "accélérateur invalide : {a}"
            );
        }
    }
}
