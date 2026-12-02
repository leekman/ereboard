//! The floor/window half of `src/main/index.ts` (lines ~1381-2203): host windows and
//! their tab bar, creating, focusing, moving and closing floors, the close
//! confirmations, restoring the layout, the tab bar's IPC and the quit path.
//!
//! Tauri differences (see the port report): a closing floor gets a synthetic
//! `beforeunload` and a short grace before its webview is closed (Tauri runs no
//! `beforeunload` on a closed child webview); confirmations run off the main thread
//! (blocking dialogs); a moved floor's webview is reparented (its page never reloads,
//! its label `floor-<id>` stays its identity).
//!
//! API (crate): [`WindowBounds`], [`clamp_bounds`], [`CreateFloorOpts`],
//! [`create_floor`], [`restore_layout`], [`open_floor`], [`open_tab`], [`focus_floor`],
//! [`refresh_host`], [`push_tabs`], [`close_tab`], [`close_active_tab`], [`move_floor`],
//! [`MoveTo`], [`focused_host`], [`focused_floor`], [`live_floors`], [`live_web_contents`],
//! [`before_quit`], [`teardown_and_quit`], [`handle`] (tab bar + askCount channels).

use super::floors::{floor_title, persist_layout, persist_open_floors, repo_hive};
use super::host_window::{
    BACKGROUND, DEFAULT_WIN, HostWindow, MIN_WIN, TAB_BAR_HEIGHT, content_size, host_attach,
    host_detach, host_layout, host_set_tabs, host_show, host_window, on_bar_loaded,
};
use super::state::{
    FLOOR_UNLOAD_TIMEOUT_MS, HARNESSES, PERSIST, PTY, STATE, app, attach_floor, bar_label,
    floor_alive, floor_label, floor_sink, hive_configured, host_label, host_of_bar_label,
    on_next_load, run_load_waiters,
};
use crate::config::read_config;
use crate::floor_close::{FloorCloseOpts, HostFloor, floor_close_warning, host_close_warning};
use crate::floor_layout::FloorLayout;
use crate::harness_key::harness_key;
use crate::ipc::{Ctx, IpcResult, arg};
use crate::tab_model::AddTabOpts;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{
    LogicalPosition, LogicalSize, Manager, WebviewBuilder, WebviewUrl, WindowBuilder, WindowEvent,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

/// Grace given to a closing floor's `beforeunload` (its roster flush) before its
/// webview is closed. Capped by `FLOOR_UNLOAD_TIMEOUT_MS` like the original's force.
const UNLOAD_GRACE_MS: u64 = 500;

/// The persisted host geometry (kv key `window.bounds`), logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowBounds {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    pub width: f64,
    pub height: f64,
}

/// Validate + clamp restored bounds: enforce the minimum size, and drop a position that
/// lands on no display's work area (`displays`, logical rects). `None` for unusable input.
pub fn clamp_bounds(b: &Value, displays: &[super::host_window::Rect]) -> Option<WindowBounds> {
    let o = b.as_object()?;
    let width = o.get("width")?.as_f64()?;
    let height = o.get("height")?.as_f64()?;
    let width = MIN_WIN.0.max(width.round());
    let height = MIN_WIN.1.max(height.round());
    let (Some(x), Some(y)) = (
        o.get("x").and_then(Value::as_f64),
        o.get("y").and_then(Value::as_f64),
    ) else {
        return Some(WindowBounds {
            x: None,
            y: None,
            width,
            height,
        });
    };
    let (x, y) = (x.round(), y.round());
    let on_screen = displays.iter().any(|wa| {
        x < wa.x + wa.width && x + width > wa.x && y < wa.y + wa.height && y + height > wa.y
    });
    Some(if on_screen {
        WindowBounds {
            x: Some(x),
            y: Some(y),
            width,
            height,
        }
    } else {
        WindowBounds {
            x: None,
            y: None,
            width,
            height,
        }
    })
}

/// Work areas of the connected displays, logical.
fn display_work_areas() -> Vec<super::host_window::Rect> {
    let Some(app) = app() else { return vec![] };
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let s = m.scale_factor();
            let wa = m.work_area();
            super::host_window::Rect {
                x: wa.position.x as f64 / s,
                y: wa.position.y as f64 / s,
                width: wa.size.width as f64 / s,
                height: wa.size.height as f64 / s,
            }
        })
        .collect()
}

fn clamp(b: &Value) -> Option<WindowBounds> {
    clamp_bounds(b, &display_work_areas())
}

/// A host's outer bounds (`win.getBounds()`), logical.
fn host_bounds(host_id: u32) -> Option<WindowBounds> {
    let win = host_window(host_id)?;
    let s = win.scale_factor().ok()?;
    let pos = win.outer_position().ok()?.to_logical::<f64>(s);
    let size = win.outer_size().ok()?.to_logical::<f64>(s);
    Some(WindowBounds {
        x: Some(pos.x),
        y: Some(pos.y),
        width: size.width,
        height: size.height,
    })
}

/// A host's geometry for the saved tab layout; none while minimized (its bounds are
/// then meaningless): that window then restores at the cascade position.
pub(super) fn layout_bounds(host_id: u32) -> Option<Value> {
    let win = host_window(host_id)?;
    if win.is_minimized().unwrap_or(false) {
        return None;
    }
    serde_json::to_value(host_bounds(host_id)?).ok()
}

/// The mouse cursor in logical screen points. tao returns it in physical pixels
/// scaled by the primary monitor's factor, so the same factor brings it back.
fn cursor_point() -> Option<(f64, f64)> {
    let app = app()?;
    let scale = app.primary_monitor().ok()??.scale_factor();
    let p = app.cursor_position().ok()?.to_logical::<f64>(scale);
    Some((p.x, p.y))
}

/// Cascade a new floor off `from` (default: the active floor's host, else any host).
fn floor_cascade(from: Option<u32>) -> Option<WindowBounds> {
    let base = from.or_else(|| {
        let s = STATE.lock();
        s.active_floor
            .and_then(|f| s.tabs.host_of(f))
            .filter(|h| s.hosts.contains_key(h))
            .or_else(|| s.hosts.keys().next().copied())
    })?;
    let b = host_bounds(base)?;
    const OFFSET: f64 = 36.0;
    clamp(&json!({
        "x": b.x.unwrap_or(0.0) + OFFSET,
        "y": b.y.unwrap_or(0.0) + OFFSET,
        "width": b.width,
        "height": b.height
    }))
}

/// The active floor, else any live floor: the sink for process-global events.
pub fn live_web_contents() -> Option<u32> {
    let (active, all) = {
        let s = STATE.lock();
        (
            s.active_floor,
            s.floor_views.iter().copied().collect::<Vec<_>>(),
        )
    };
    if let Some(a) = active.filter(|a| floor_alive(*a)) {
        return Some(a);
    }
    all.into_iter().find(|id| floor_alive(*id))
}

/// Every open floor that is alive and not on its way out.
pub fn live_floors() -> Vec<u32> {
    let ids = STATE.lock().live_floor_ids();
    ids.into_iter().filter(|id| floor_alive(*id)).collect()
}

/// Bring a floor to the user: its tab active, its host shown, restored, focused.
/// `second-instance`: bring the active floor to the user.
pub fn focus_active_floor() {
    let active = STATE.lock().active_floor;
    if let Some(id) = active {
        focus_floor(id);
    }
}

pub fn focus_floor(id: u32) {
    let host = {
        let mut s = STATE.lock();
        if !s.floor_views.contains(&id) {
            return;
        }
        let Some(host) = s.tabs.activate(id) else {
            return;
        };
        if !s.hosts.contains_key(&host) {
            return;
        }
        s.active_floor = Some(id);
        host
    };
    let Some(win) = host_window(host) else { return };
    host_show(host, id);
    refresh_host(host);
    if win.is_minimized().unwrap_or(false) {
        let _ = win.unminimize();
    }
    let _ = win.show();
    let _ = win.set_focus();
    if let Some(wv) = app().and_then(|a| a.get_webview(&floor_label(id))) {
        let _ = wv.set_focus();
    }
}

/// A host's title follows its active floor; its tab bar gets the tab list.
pub fn refresh_host(host_id: u32) {
    let title = {
        let s = STATE.lock();
        if !s.hosts.contains_key(&host_id) {
            return;
        }
        let repo = s.tabs.active_of(host_id).and_then(|a| s.floors.repo_of(a));
        repo.map_or_else(|| "Ereboard".to_string(), |r| floor_title(&r))
    };
    if let Some(win) = host_window(host_id) {
        let _ = win.set_title(&title);
    }
    push_tabs(host_id);
}

/// `{ tabs: [{ id, label, askCount, active }] }` for the host's bar.
pub fn tab_bar_state(s: &super::state::State, host_id: u32) -> Value {
    let active = s.tabs.active_of(host_id);
    let tabs: Vec<Value> = s
        .tabs
        .tabs_of(host_id)
        .into_iter()
        .map(|id| {
            let label = shared_core::port::tab_label(s.floors.repo_of(id))
                .unwrap_or_else(|_| "New floor".into());
            json!({
                "id": id,
                "label": label,
                "askCount": s.ask_counts.get(&id).copied().unwrap_or(0),
                "active": Some(id) == active
            })
        })
        .collect();
    json!({ "tabs": tabs })
}

/// Send a host's tab list to its bar (hidden while the host holds one floor).
pub fn push_tabs(host_id: u32) {
    let state = {
        let s = STATE.lock();
        if !s.hosts.contains_key(&host_id) {
            return;
        }
        tab_bar_state(&s, host_id)
    };
    host_set_tabs(host_id, state);
}

/// The host window that has the focus (the bar or a floor inside it).
pub fn focused_host() -> Option<u32> {
    let ids: Vec<u32> = STATE.lock().hosts.keys().copied().collect();
    ids.into_iter()
        .find(|id| host_window(*id).is_some_and(|w| w.is_focused().unwrap_or(false)))
}

/// The host whose tab bar is this label.
fn host_of_bar(label: &str) -> Option<u32> {
    let id = host_of_bar_label(label)?;
    STATE.lock().hosts.contains_key(&id).then_some(id)
}

/// Run `f` off the main thread (blocking dialogs must never run on it).
fn off_main(f: impl FnOnce() + Send + 'static) {
    tauri::async_runtime::spawn_blocking(f);
}

/// Create an empty host window and wire its lifecycle: focus tracking, `window.bounds`
/// persistence for the host holding the primary, close interception, cleanup.
fn create_host(geom: Option<WindowBounds>) -> Option<u32> {
    let app = app()?;
    let id = {
        let mut s = STATE.lock();
        let id = s.next_host_id;
        s.next_host_id += 1;
        id
    };
    let (w, h) = geom.map_or(DEFAULT_WIN, |g| (g.width, g.height));
    let mut builder = WindowBuilder::new(&app, host_label(id))
        .title("Ereboard")
        .inner_size(w, h)
        .min_inner_size(MIN_WIN.0, MIN_WIN.1)
        .background_color(BACKGROUND)
        .visible(false);
    if let Some(WindowBounds {
        x: Some(x),
        y: Some(y),
        ..
    }) = geom
    {
        builder = builder.position(x, y);
    }
    #[cfg(target_os = "macos")]
    {
        builder = builder
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true);
    }
    let win = match builder.build() {
        Ok(w) => w,
        Err(e) => {
            log::error!("[windows] host window: {e}");
            return None;
        }
    };
    {
        let mut s = STATE.lock();
        s.hosts.insert(id, HostWindow::new(id));
        s.tabs.add_host(id);
    }
    let bar = WebviewBuilder::new(bar_label(id), WebviewUrl::App("tabs.html".into()))
        .background_color(BACKGROUND)
        // The bar never opens a window, nor navigates away from its page.
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_navigation(|url| url.path().ends_with("tabs.html") || url.path() == "/")
        .on_page_load(move |_, p| {
            if p.event() == PageLoadEvent::Finished {
                on_bar_loaded(id);
            }
        });
    match win.add_child(
        bar,
        LogicalPosition::new(0.0, 0.0),
        LogicalSize::new(w, TAB_BAR_HEIGHT),
    ) {
        Ok(wv) => {
            let _ = wv.hide();
        }
        Err(e) => log::error!("[windows] tab bar: {e}"),
    }
    win.on_window_event(move |e| on_host_event(id, e));
    Some(id)
}

/// Only the host holding the primary persists geometry; never while maximized/minimized.
fn save_bounds(host_id: u32) {
    let holds_primary = {
        let s = STATE.lock();
        s.primary_floor
            .is_some_and(|p| s.tabs.host_of(p) == Some(host_id))
    };
    let Some(win) = host_window(host_id) else {
        return;
    };
    if !holds_primary || win.is_minimized().unwrap_or(false) || win.is_maximized().unwrap_or(false)
    {
        return;
    }
    if let Some(b) = host_bounds(host_id)
        && let Ok(v) = serde_json::to_value(b)
    {
        let _ = PERSIST.lock().set_kv("window.bounds", &v);
    }
}

/// Trailing-edge debounce (400 ms) of `save_bounds` for the move/resize flood.
fn save_bounds_soon(host_id: u32) {
    let gen_now = {
        let mut s = STATE.lock();
        let Some(h) = s.hosts.get_mut(&host_id) else {
            return;
        };
        h.save_gen += 1;
        h.save_gen
    };
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let current = STATE.lock().hosts.get(&host_id).map(|h| h.save_gen);
        if current == Some(gen_now) {
            save_bounds(host_id);
            // Every window's place lives in the tab layout, not only the primary's.
            persist_layout();
        }
    });
}

fn on_host_event(host_id: u32, event: &WindowEvent) {
    match event {
        WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
            host_layout(host_id);
            save_bounds_soon(host_id);
        }
        WindowEvent::Moved(_) => save_bounds_soon(host_id),
        WindowEvent::Focused(true) => {
            // Global timer events follow the user — the active floor of this host.
            let active = STATE.lock().tabs.active_of(host_id);
            if let Some(a) = active.filter(|a| floor_alive(*a)) {
                STATE.lock().active_floor = Some(a);
                // Focusing the native window does not focus a child webview by itself.
                if let Some(wv) = app().and_then(|ap| ap.get_webview(&floor_label(a))) {
                    let _ = wv.set_focus();
                }
            }
        }
        WindowEvent::CloseRequested { api, .. } => {
            let (allowed, unloading, here) = {
                let s = STATE.lock();
                let Some(h) = s.hosts.get(&host_id) else {
                    return;
                };
                let here: Vec<u32> = s
                    .tabs
                    .tabs_of(host_id)
                    .into_iter()
                    .filter(|id| s.floor_views.contains(id))
                    .collect();
                (h.close_allowed, h.unloading, here)
            };
            if allowed {
                return;
            }
            if unloading {
                api.prevent_close();
                return;
            }
            save_bounds(host_id);
            let here: Vec<u32> = here.into_iter().filter(|id| floor_alive(*id)).collect();
            if here.is_empty() {
                return;
            }
            api.prevent_close();
            off_main(move || host_close_flow(host_id, here));
        }
        WindowEvent::Destroyed => on_host_closed(host_id),
        _ => {}
    }
}

/// The close of a host holding floors, past the interception: confirm (a floor's or the
/// app-wide warning), then unload every floor, then close the host for real.
fn host_close_flow(host_id: u32, here: Vec<u32>) {
    let (allow_quit, multi, all_isolated, active) = {
        let s = STATE.lock();
        (
            s.allow_quit,
            s.open_host_count() > 1,
            here.iter().all(|id| s.isolated_floors.contains(id)),
            s.tabs.active_of(host_id),
        )
    };
    if !allow_quit {
        if multi || all_isolated {
            // A floor's close is NOT an app quit — confirm only its OWN terminals.
            let ok = if here.len() > 1 {
                confirm_host_close(host_id, &here)
            } else {
                confirm_floor_close(here[0])
            };
            if !ok {
                return;
            }
        } else {
            // Last host: the app-wide quit warning (renderer modal), to its active floor.
            let count = PTY.list().len();
            if count > 0 {
                if let Some(win) = host_window(host_id) {
                    let _ = win.set_focus();
                }
                let target = active.filter(|a| floor_alive(*a)).unwrap_or(here[0]);
                if let Some(app) = app() {
                    crate::events::emit_to(
                        &app,
                        &floor_label(target),
                        "app:closeRequested",
                        json!({ "ptyCount": count }),
                    );
                }
                return;
            }
        }
    }
    {
        let mut s = STATE.lock();
        if let Some(h) = s.hosts.get_mut(&host_id) {
            h.unloading = true;
        }
        s.closing_hosts.insert(host_id);
    }
    let left = Arc::new(AtomicUsize::new(here.len()));
    for id in here {
        let left = left.clone();
        close_floor_contents(
            id,
            Some(Box::new(move || {
                if left.fetch_sub(1, Ordering::SeqCst) > 1 {
                    return;
                }
                {
                    let mut s = STATE.lock();
                    if let Some(h) = s.hosts.get_mut(&host_id) {
                        h.unloading = false;
                        h.close_allowed = true;
                    }
                }
                if let Some(win) = host_window(host_id) {
                    let _ = win.close();
                }
            })),
        );
    }
}

/// The host is gone: drop it and clean up whatever floor it still held.
fn on_host_closed(host_id: u32) {
    let left = {
        let mut s = STATE.lock();
        s.hosts.remove(&host_id);
        s.closing_hosts.remove(&host_id);
        s.tabs.remove_host(host_id)
    };
    for id in left {
        if !STATE.lock().floor_views.contains(&id) {
            continue;
        }
        if floor_alive(id) {
            close_floor_contents(id, None);
        } else {
            on_floor_closed(id);
        }
    }
    let (quitting, empty) = {
        let s = STATE.lock();
        (s.app_quitting || s.allow_quit, s.hosts.is_empty())
    };
    if quitting
        && empty
        && let Some(app) = app()
    {
        app.exit(0);
    }
}

type Done = Box<dyn FnOnce() + Send>;

/// Close a floor's page, giving its `beforeunload` (the roster flush) a chance first,
/// then clean the floor up — after that flush, while its repo is still bound.
fn close_floor_contents(id: u32, done: Option<Done>) {
    STATE.lock().closing_floor_contents.insert(id);
    let wv = app().and_then(|a| a.get_webview(&floor_label(id)));
    let flushed = wv.as_ref().is_some_and(|w| {
        w.eval("window.dispatchEvent(new Event('beforeunload'))")
            .is_ok()
    });
    tauri::async_runtime::spawn(async move {
        if flushed {
            let grace = UNLOAD_GRACE_MS.min(FLOOR_UNLOAD_TIMEOUT_MS);
            tokio::time::sleep(std::time::Duration::from_millis(grace)).await;
        }
        if let Some(w) = app().and_then(|a| a.get_webview(&floor_label(id))) {
            let _ = w.close();
        }
        STATE.lock().closing_floor_contents.remove(&id);
        // A throw in the cleanup must not keep the host held forever.
        let r = std::panic::catch_unwind(|| on_floor_closed(id));
        if r.is_err() {
            log::error!("[windows] floor {id} cleanup panicked");
        }
        run_load_waiters(id);
        if let Some(d) = done {
            d();
        }
    });
}

/// Live PTYs of the hive at `home` (god included).
fn hive_live_count(home: &str) -> usize {
    super::runtime::hive_pty_ids(home).len()
}

fn owned_count(id: u32) -> usize {
    floor_sink(id).map_or(0, |s| PTY.count_by_owner(&s))
}

/// A blocking warning dialog; true when the user confirms.
fn confirm_dialog(host_id: Option<u32>, message: &str, detail: &str, ok: &str) -> bool {
    let Some(app) = app() else { return true };
    let mut d = app
        .dialog()
        .message(detail)
        .title(message)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            ok.to_string(),
            "Cancel".to_string(),
        ));
    if let Some(win) = host_id.and_then(host_window) {
        d = d.parent(&win);
    }
    d.blocking_show()
}

/// Confirm closing ONE floor: its own terminals, plus its hive's when it is the last
/// floor of that hive. False when the user cancels. Blocking: never on the main thread.
fn confirm_floor_close(id: u32) -> bool {
    let rt_home = HARNESSES.runtime_for(id).map(|rt| rt.home().to_string());
    let last_of_hive = rt_home.as_ref().is_some_and(|home| {
        let s = STATE.lock();
        HARNESSES
            .floors_of(home)
            .iter()
            .all(|f| *f == id || s.is_floor_leaving(*f))
    });
    let warning = floor_close_warning(FloorCloseOpts {
        owned: owned_count(id),
        last_of_hive,
        hive_live: match (&rt_home, last_of_hive) {
            (Some(h), true) => hive_live_count(h),
            _ => 0,
        },
    });
    let Some(w) = warning else { return true };
    let host = STATE.lock().tabs.host_of(id);
    confirm_dialog(host, &w.message, &w.detail, "Close floor")
}

/// Confirm closing a host holding several floors, in ONE dialog.
fn confirm_host_close(host_id: u32, here: &[u32]) -> bool {
    let mut hives: HashMap<String, String> = HashMap::new();
    let floors: Vec<HostFloor> = here
        .iter()
        .map(|id| {
            let home = HARNESSES.runtime_for(*id).map(|rt| rt.home().to_string());
            let key = home.as_ref().map(|h| harness_key(h));
            if let (Some(k), Some(h)) = (&key, &home) {
                hives.insert(k.clone(), h.clone());
            }
            HostFloor {
                owned: owned_count(*id),
                hive_key: key,
            }
        })
        .collect();
    let warning = host_close_warning(
        &floors,
        |key| {
            hives.get(key).map_or(0, |home| {
                let s = STATE.lock();
                HARNESSES
                    .floors_of(home)
                    .iter()
                    .filter(|f| !here.contains(f) && !s.is_floor_leaving(**f))
                    .count()
            })
        },
        |key| hives.get(key).map_or(0, |home| hive_live_count(home)),
    );
    let Some(w) = warning else { return true };
    confirm_dialog(Some(host_id), &w.message, &w.detail, "Close window")
}

/// Close one tab. A host's only tab closes the host through its own close path.
/// Blocking (the floor's dialog): call it off the main thread.
pub fn close_tab(id: u32) {
    let host = {
        let s = STATE.lock();
        let Some(host) = s.tabs.host_of(id) else {
            return;
        };
        if !s.hosts.contains_key(&host) || s.closing_hosts.contains(&host) {
            return;
        }
        if !s.floor_views.contains(&id) {
            return;
        }
        host
    };
    if !floor_alive(id) {
        return;
    }
    if STATE.lock().tabs.tabs_of(host).len() <= 1 {
        if let Some(w) = host_window(host) {
            let _ = w.close();
        }
        return;
    }
    if !confirm_floor_close(id) {
        return;
    }
    // Re-read after the (modal) dialog: the tab may have gone meanwhile.
    if STATE.lock().tabs.host_of(id) != Some(host) || !floor_alive(id) {
        return;
    }
    let (was_active, next, was_primary) = {
        let mut s = STATE.lock();
        let was_active = s.tabs.active_of(host) == Some(id);
        let removed = s.tabs.remove_tab(id);
        s.unloading_floors.insert(id);
        (
            was_active,
            removed.and_then(|r| r.active),
            s.primary_floor == Some(id),
        )
    };
    host_detach(host, id);
    // The primary role moves now, not after the unload.
    if was_primary {
        STATE.lock().primary_floor = None;
        if let Some(w) = live_floors().into_iter().next() {
            STATE.lock().primary_floor = Some(w);
            if let Some(sink) = floor_sink(w) {
                PTY.attach_web_contents(sink);
            }
        }
    }
    close_floor_contents(id, None);
    let next_alive = next.filter(|n| floor_alive(*n));
    match next_alive {
        Some(n) if was_active => focus_floor(n),
        _ => {
            refresh_host(host);
            // A click on the bar took the focus: give it back to the active floor.
            let visible = host_window(host).is_some_and(|w| w.is_visible().unwrap_or(false));
            if let (Some(n), true) = (next_alive, visible)
                && let Some(wv) = app().and_then(|a| a.get_webview(&floor_label(n)))
            {
                let _ = wv.set_focus();
            }
        }
    }
    persist_layout();
}

/// Where a moved floor goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MoveTo {
    Host(u32),
    New,
}

/// Move a floor to another host, or to a new one (at the drop point `at` when given,
/// sized like its current host, else cascaded off it). Its page is never reloaded.
pub fn move_floor(id: u32, to: MoveTo, at: Option<(f64, f64)>) {
    let from = {
        let s = STATE.lock();
        let Some(from) = s.tabs.host_of(id) else {
            return;
        };
        if !s.hosts.contains_key(&from)
            || s.closing_hosts.contains(&from)
            || !s.floor_views.contains(&id)
            || s.unloading_floors.contains(&id)
        {
            return;
        }
        from
    };
    if !floor_alive(id) {
        return;
    }
    let target = match to {
        MoveTo::New => {
            // A new host only makes sense when the source keeps a tab.
            if STATE.lock().tabs.tabs_of(from).len() < 2 {
                return;
            }
            let geom = match (at, host_bounds(from)) {
                (Some((x, y)), Some(size)) => clamp(&json!({
                    "x": x - 40.0, "y": y - 12.0, "width": size.width, "height": size.height
                })),
                _ => floor_cascade(Some(from)),
            };
            let Some(t) = create_host(geom) else { return };
            t
        }
        MoveTo::Host(t) => {
            let s = STATE.lock();
            if !s.hosts.contains_key(&t) || s.closing_hosts.contains(&t) || t == from {
                return;
            }
            t
        }
    };
    let Some(moved) = STATE.lock().tabs.move_floor(id, target) else {
        return;
    };
    host_detach(from, id);
    if let (Some(wv), Some(win)) = (
        app().and_then(|a| a.get_webview(&floor_label(id))),
        host_window(target),
    ) && let Err(e) = wv.reparent(&win)
    {
        log::error!("[windows] reparent floor {id}: {e}");
    }
    host_attach(target, id);
    focus_floor(id);
    if moved.from_empty {
        if let Some(w) = host_window(from) {
            let _ = w.close();
        }
        persist_layout();
        return;
    }
    // The source shows its next tab (its bar hides at one tab).
    let next = STATE.lock().tabs.active_of(from);
    if let Some(next) = next {
        host_show(from, next);
    }
    refresh_host(from);
    persist_layout();
}

/// ⌘W: the active tab of the focused host (its only tab closes the host). Blocking.
pub fn close_active_tab() {
    let Some(host) = focused_host() else { return };
    let active = STATE.lock().tabs.active_of(host);
    match active {
        None => {
            if let Some(w) = host_window(host) {
                let _ = w.close();
            }
        }
        Some(active) => off_main(move || close_tab(active)),
    }
}

/// Everything a closed floor leaves behind: its repo binding, its terminals, its hive
/// membership, the primary / active roles.
pub fn on_floor_closed(id: u32) {
    let (is_floor, had_repo, last_window_quits, quitting, open_hosts) = {
        let mut s = STATE.lock();
        s.floor_views.remove(&id);
        s.ask_counts.remove(&id);
        s.unloading_floors.remove(&id);
        s.zoom_levels.remove(&id);
        if s.tabs.host_of(id).is_some() {
            s.tabs.remove_tab(id);
        }
        let is_floor = s.isolated_floors.remove(&id);
        let had_repo = s.floors.repo_of(id).is_some();
        // On Windows/Linux closing the last window IS the quit: keep its repo too.
        let last_window_quits = !cfg!(target_os = "macos") && s.open_host_count() == 0;
        s.floors.unbind(id);
        s.floor_writes_blocked.remove(&id);
        for r in s.team_analyses.values() {
            if r.owner == id {
                r.ctl.cancel();
            }
        }
        // The draft's `destroyed` listener of the original.
        if let Some(r) = s.agent_drafts.remove(&id) {
            r.ctl.cancel();
        }
        (
            is_floor,
            had_repo,
            last_window_quits,
            s.app_quitting || s.allow_quit,
            s.open_host_count(),
        )
    };
    if had_repo && !quitting && !last_window_quits {
        persist_open_floors();
    }
    // A closed floor must not leave its terminals running headless.
    if (is_floor || open_hosts > 0)
        && let Some(sink) = floor_sink(id)
    {
        PTY.kill_by_owner(&sink);
    }
    // Leave the floor's hive: the last floor of a hive stops its runtime.
    {
        let mut s = STATE.lock();
        s.pending_attach.remove(&id);
        s.hive_errors.remove(&id);
    }
    if !quitting && !last_window_quits {
        tauri::async_runtime::spawn(async move {
            if let Err(e) = HARNESSES.detach(id).await {
                log::error!("[hive] detach: {e}");
            }
        });
    }
    let live = live_floors();
    let was_primary = {
        let mut s = STATE.lock();
        if s.active_floor == Some(id) {
            s.active_floor = live.first().copied();
        }
        let was_primary = s.primary_floor == Some(id);
        if was_primary {
            s.primary_floor = None;
            // Not while the app quits: the next host to close would overwrite
            // `window.bounds` with its own geometry.
            if !quitting {
                s.primary_floor = live.first().copied();
            }
        }
        was_primary
    };
    if was_primary {
        if !quitting && let Some(sink) = live.first().and_then(|w| floor_sink(*w)) {
            PTY.attach_web_contents(sink);
        }
        if !last_window_quits {
            persist_layout();
        }
    }
    super::runtime::sync_keep_awake();
}

/// Options of [`create_floor`].
#[derive(Debug, Clone, Default)]
pub struct CreateFloorOpts {
    /// A non-primary floor (its own data store, cascades, closes alone).
    pub floor: bool,
    pub repo_root: Option<String>,
    /// An existing host id; `None` = a host of its own.
    pub host: Option<u32>,
    /// A new host takes the saved `window.bounds` even for a non-primary floor.
    pub saved_bounds: bool,
    /// A new host's geometry from the saved tab layout; wins over the rest when valid.
    pub bounds: Option<Value>,
}

/// A stable data store id per floor partition (`persist:floor-<n>`).
#[cfg(target_os = "macos")]
fn partition_id(seq: u32) -> [u8; 16] {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(format!("persist:floor-{seq}").as_bytes());
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

/// Create a floor (a repo page) as a child webview in a host window. The PRIMARY
/// floor (no `floor`) keeps the default data store, is the default PTY sink, and its
/// host restores the saved geometry. Returns the floor id.
pub fn create_floor(opts: CreateFloorOpts) -> Option<u32> {
    app()?;
    let existing = opts.host.filter(|h| STATE.lock().hosts.contains_key(h));
    let restored = opts.bounds.as_ref().and_then(clamp);
    let geom = if existing.is_some() {
        None
    } else if restored.is_some() {
        restored
    } else if opts.floor && !opts.saved_bounds {
        floor_cascade(None)
    } else {
        let saved = PERSIST.lock().get_kv("window.bounds");
        saved.and_then(|v| clamp(&v))
    };
    let (id, partition) = {
        let mut s = STATE.lock();
        let id = s.next_floor_id;
        s.next_floor_id += 1;
        s.floor_views.insert(id);
        let partition = if opts.floor {
            s.isolated_floors.insert(id);
            s.floor_seq += 1;
            Some(s.floor_seq)
        } else {
            None
        };
        (id, partition)
    };
    // Bind the floor's repo BEFORE the page loads: the renderer reads its roster
    // synchronously at module load, routed by this binding.
    if let Some(repo) = &opts.repo_root {
        let bound = STATE.lock().floors.bind(id, repo);
        if !bound.ok {
            log::error!("[floors] repo already open in another window: {repo}");
        } else if hive_configured() {
            match repo_hive(repo) {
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
    if !opts.floor {
        {
            let mut s = STATE.lock();
            s.active_floor = Some(id);
            s.primary_floor = Some(id);
        }
        if let Some(sink) = floor_sink(id) {
            PTY.attach_web_contents(sink);
        }
    }
    let host = match existing {
        Some(h) => h,
        None => match create_host(geom) {
            Some(h) => h,
            None => {
                on_floor_closed(id);
                return None;
            }
        },
    };
    STATE.lock().tabs.add_tab(
        host,
        id,
        AddTabOpts {
            activate: Some(true),
            index: None,
        },
    );
    let mut builder = WebviewBuilder::new(floor_label(id), WebviewUrl::App("index.html".into()))
        .background_color(BACKGROUND)
        // The renderer runs the hive's heartbeat loops: never throttle its timers.
        .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
        // Never opens a window; hands http(s) URLs to the OS browser instead.
        .on_new_window(|url, _| {
            let s = url.as_str();
            if (s.starts_with("http://") || s.starts_with("https://"))
                && let Some(app) = app()
            {
                use tauri_plugin_opener::OpenerExt;
                let _ = app.opener().open_url(s, None::<&str>);
            }
            NewWindowResponse::Deny
        })
        .on_document_title_changed(move |_, _| {
            let host = STATE.lock().tabs.host_of(id);
            if let Some(h) = host {
                refresh_host(h);
            }
        })
        .on_page_load(move |_, p| match p.event() {
            // A reload drops the renderer awaiting its team analysis: abort it.
            PageLoadEvent::Started => super::team::abort_team_analyses(Some(id)),
            PageLoadEvent::Finished => run_load_waiters(id),
        });
    if let Some(seq) = partition {
        #[cfg(target_os = "macos")]
        {
            builder = builder.profile_identifier(partition_id(seq));
        }
        #[cfg(not(target_os = "macos"))]
        {
            let dir = crate::platform::user_data_dir()
                .join("Partitions")
                .join(format!("floor-{seq}"));
            builder = builder.data_directory(dir);
        }
    }
    let Some(win) = host_window(host) else {
        on_floor_closed(id);
        return None;
    };
    let (w, h) = content_size(&win).unwrap_or(DEFAULT_WIN);
    if let Err(e) = win.add_child(
        builder,
        LogicalPosition::new(0.0, 0.0),
        LogicalSize::new(w, h),
    ) {
        log::error!("[windows] floor webview: {e}");
        on_floor_closed(id);
        return None;
    }
    host_attach(host, id);
    host_show(host, id);
    refresh_host(host);
    if existing.is_none() {
        // A new host stays hidden until its first floor has loaded: no flash at boot.
        on_next_load(id, move || {
            if let Some(w) = host_window(host) {
                let _ = w.show();
                let _ = w.set_focus();
            }
        });
    }
    Some(id)
}

/// Reopen the floors of the last session, grouped in their host windows as they were.
/// Once every floor has loaded the focus ends on the primary's host.
pub fn restore_layout(plan: &FloorLayout) {
    let mut created: Vec<u32> = Vec::new();
    let mut active_of_host: Vec<u32> = Vec::new();
    let mut primary_active: Option<u32> = None;
    for (wi, w) in plan.windows.iter().enumerate() {
        let holds_primary = plan.primary.is_some_and(|p| p.window == wi);
        let mut host: Option<u32> = None;
        let mut here: Vec<u32> = Vec::new();
        for (ti, repo) in w.repos.iter().enumerate() {
            let is_primary = holds_primary && plan.primary.is_some_and(|p| p.tab == ti);
            let Some(id) = create_floor(CreateFloorOpts {
                floor: !is_primary,
                repo_root: Some(repo.clone()),
                host,
                saved_bounds: host.is_none() && holds_primary,
                bounds: if host.is_none() {
                    w.bounds.clone()
                } else {
                    None
                },
            }) else {
                continue;
            };
            here.push(id);
            created.push(id);
            if host.is_none() {
                host = STATE.lock().tabs.host_of(id);
            }
        }
        let Some(active) = here.get(w.active).or(here.first()).copied() else {
            continue;
        };
        let Some(h) = host.filter(|h| STATE.lock().hosts.contains_key(h)) else {
            continue;
        };
        STATE.lock().tabs.activate(active);
        host_show(h, active);
        refresh_host(h);
        active_of_host.push(active);
        if holds_primary {
            primary_active = Some(active);
        }
    }
    let Some(target) = primary_active.or(active_of_host.first().copied()) else {
        return;
    };
    STATE.lock().active_floor = Some(target);
    // Every host reveals itself once its first floor has loaded: hand the focus back
    // to the primary's host after the last one.
    let pending = Arc::new(AtomicUsize::new(created.len()));
    for id in created {
        let pending = pending.clone();
        on_next_load(id, move || {
            if pending.fetch_sub(1, Ordering::SeqCst) > 1 {
                return;
            }
            let ok = {
                let s = STATE.lock();
                s.floor_views.contains(&target) && !s.unloading_floors.contains(&target)
            };
            if ok && floor_alive(target) {
                focus_floor(target);
            }
        });
    }
}

/// Open a new floor in a host of its own — gated by the multiWindow flag.
pub fn open_floor() -> Option<u32> {
    if read_config().multi_window != Some(true) {
        return None;
    }
    create_floor(CreateFloorOpts {
        floor: true,
        ..Default::default()
    })
}

/// Open a new floor (the repo picker) as a tab — of `host_id`, else of the focused
/// host, else in a host of its own. Gated by the multiWindow flag.
pub fn open_tab(host_id: Option<u32>) -> Option<u32> {
    if read_config().multi_window != Some(true) {
        return None;
    }
    let target = host_id.or_else(focused_host);
    let usable = target.filter(|t| {
        let s = STATE.lock();
        s.hosts.contains_key(t) && !s.closing_hosts.contains(t)
    });
    let id = create_floor(CreateFloorOpts {
        floor: true,
        host: usable,
        ..Default::default()
    })?;
    if usable.is_some() {
        focus_floor(id);
    }
    Some(id)
}

/// The active floor of the focused host (never the tab bar).
pub fn focused_floor() -> Option<u32> {
    let host = focused_host()?;
    let id = STATE.lock().tabs.active_of(host)?;
    floor_alive(id).then_some(id)
}

// ─── Quit ────────────────────────────────────────────────────────────────────

/// Close every host (each unloads its floors first); the app exits once the last one
/// is gone.
fn quit_now() {
    let hosts: Vec<u32> = STATE.lock().hosts.keys().copied().collect();
    if hosts.is_empty() {
        if let Some(app) = app() {
            app.exit(0);
        }
        return;
    }
    for h in hosts {
        if let Some(w) = host_window(h) {
            let _ = w.close();
        }
    }
}

/// `app.on('before-quit')`: Cmd-Q / the Quit item. Live terminals → the renderer's
/// quit warning on the active floor; none → quit.
pub fn before_quit() {
    let (allow, active) = {
        let s = STATE.lock();
        (s.allow_quit, s.active_floor)
    };
    if allow {
        STATE.lock().app_quitting = true;
        quit_now();
        return;
    }
    let count = PTY.list().len();
    if count == 0 {
        STATE.lock().app_quitting = true;
        super::runtime::stop_runtimes_for_quit();
        quit_now();
        return;
    }
    if let Some(a) = active.filter(|a| floor_alive(*a)) {
        focus_floor(a);
        if let Some(app) = app() {
            crate::events::emit_to(
                &app,
                &floor_label(a),
                "app:closeRequested",
                json!({ "ptyCount": count }),
            );
        }
    }
}

/// Tear the harness down and quit (the hard "kill all & quit" path).
pub fn teardown_and_quit() {
    {
        let mut s = STATE.lock();
        s.allow_quit = true;
        s.app_quitting = true;
    }
    super::team::abort_team_analyses(None);
    super::schedule::clear_mission_timers();
    super::schedule::clear_context_timers();
    // Every hive stops quietly: no archive storm, no worktree removal while we go down.
    super::runtime::stop_runtimes_for_quit();
    PERSIST.lock().close();
    // Final sweep for a PTY no hive claimed: the app is exiting.
    PTY.kill_all();
    quit_now();
}

// ─── IPC: the tab bar, and the floors' « ask me » badge ─────────────────────

fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

/// A floor id honoured only when it is a tab of the sending bar's host.
fn bar_tab(ctx: &Ctx, v: &Value) -> Option<(u32, u32)> {
    let host = host_of_bar(&ctx.label)?;
    let id = v.as_u64().and_then(|n| u32::try_from(n).ok())?;
    (STATE.lock().tabs.host_of(id) == Some(host)).then_some((host, id))
}

/// `tabs:*` and `floor:askCount` (all `ipcMain.on`: fire and forget).
pub async fn handle(ctx: &Ctx, channel: &str, args: &[Value]) -> Option<IpcResult> {
    match channel {
        "floor:askCount" => {
            let Some(id) = ctx.floor_id() else {
                return Some(Ok(Value::Null));
            };
            let n = arg(args, 0);
            let valid = n
                .as_f64()
                .is_some_and(|f| f.fract() == 0.0 && (0.0..=9999.0).contains(&f));
            if !valid {
                return Some(Ok(Value::Null));
            }
            let n = n.as_f64().unwrap_or(0.0) as u32;
            let host = {
                let mut s = STATE.lock();
                if !s.floor_views.contains(&id) || s.ask_counts.get(&id).copied().unwrap_or(0) == n
                {
                    return Some(Ok(Value::Null));
                }
                s.ask_counts.insert(id, n);
                s.tabs.host_of(id)
            };
            if let Some(h) = host {
                push_tabs(h);
            }
        }
        // Cmd + / − / 0 typed in a floor that the menu accelerators did not catch (on
        // AZERTY, `+` is Shift+= and Cmd+Shift+= is not the menu's Cmd+=).
        "floor:zoom" => {
            if let Some(id) = ctx.floor_id().filter(|id| floor_alive(*id))
                && let Some(wv) = app().and_then(|a| a.get_webview(&floor_label(id)))
            {
                match arg(args, 0).as_str() {
                    Some("in") => super::menu::set_zoom(&wv, id, |z| z + 0.5),
                    Some("out") => super::menu::set_zoom(&wv, id, |z| z - 0.5),
                    Some("reset") => super::menu::set_zoom(&wv, id, |_| 0.0),
                    _ => {}
                }
            }
        }
        "floor:getZoom" => {
            let level = ctx
                .floor_id()
                .and_then(|id| STATE.lock().zoom_levels.get(&id).copied())
                .unwrap_or(0.0);
            return Some(Ok(Value::from(super::menu::zoom_percent(level))));
        }
        // Drag regions (bridge/dragRegion.ts). Resolved here, not with the page's
        // `getCurrentWindow()`: that label is fixed when the webview is created, and a
        // floor moved to another window would drag or maximize its former host.
        "window:startDragging" | "window:toggleMaximize" => {
            if let Some(win) = app()
                .and_then(|a| a.get_webview(&ctx.label))
                .map(|wv| wv.window())
            {
                let res = if channel == "window:startDragging" {
                    win.start_dragging()
                } else {
                    match win.is_maximized() {
                        Ok(true) => win.unmaximize(),
                        _ => win.maximize(),
                    }
                };
                if let Err(e) = res {
                    log::warn!("{channel} from {}: {e}", ctx.label);
                }
            }
        }
        // The bar's listener is registered: replay the last state (the one sent at
        // page load may have been emitted before it existed).
        "tabs:ready" => {
            if let Some(host) = host_of_bar(&ctx.label) {
                super::host_window::on_bar_loaded(host);
            }
        }
        "tabs:activate" => {
            if let Some((_, id)) = bar_tab(ctx, arg(args, 0))
                && floor_alive(id)
            {
                focus_floor(id);
                persist_layout();
            }
        }
        "tabs:close" => {
            if let Some((_, id)) = bar_tab(ctx, arg(args, 0)) {
                off_main(move || close_tab(id));
            }
        }
        "tabs:new" => {
            if let Some(host) = host_of_bar(&ctx.label) {
                open_tab(Some(host));
            }
        }
        "tabs:contextMenu" => {
            if let Some((host, id)) = bar_tab(ctx, arg(args, 0)) {
                super::menu::popup_tab_menu(host, id);
            }
        }
        "tabs:dragEnd" => {
            // A tab dropped outside its host's window leaves it for a new window there.
            let Some((host, id)) = bar_tab(ctx, arg(args, 0)) else {
                return Some(Ok(Value::Null));
            };
            let (Some(x), Some(y)) = (num(arg(args, 1)), num(arg(args, 2))) else {
                return Some(Ok(Value::Null));
            };
            // The page's screenX/screenY are not screen points in a child webview
            // (WKWebView): a drop inside the window read as outside and tore the tab
            // off. The OS cursor is the truth; the page's values are the fallback.
            let (x, y) = cursor_point().unwrap_or((x, y));
            if STATE.lock().tabs.tabs_of(host).len() < 2 {
                return Some(Ok(Value::Null));
            }
            let Some(b) = host_bounds(host) else {
                return Some(Ok(Value::Null));
            };
            let outside = shared_core::port::is_outside(
                json!({ "x": x, "y": y }),
                json!({ "x": b.x, "y": b.y, "width": b.width, "height": b.height }),
            )
            .unwrap_or(false);
            if outside {
                move_floor(id, MoveTo::New, Some((x, y)));
            }
        }
        _ => return None,
    }
    Some(Ok(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::main_process::host_window::Rect;

    fn screen() -> Vec<Rect> {
        vec![Rect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        }]
    }

    #[test]
    fn clamp_rejects_unusable_input() {
        assert_eq!(clamp_bounds(&Value::Null, &screen()), None);
        assert_eq!(
            clamp_bounds(&json!({"width": "x", "height": 3}), &screen()),
            None
        );
    }

    #[test]
    fn clamp_enforces_minimum_size() {
        let b = clamp_bounds(&json!({"width": 200.4, "height": 100}), &screen()).unwrap();
        assert_eq!((b.width, b.height), MIN_WIN);
        assert_eq!(b.x, None);
    }

    #[test]
    fn clamp_drops_off_screen_position() {
        let on = clamp_bounds(
            &json!({"x": 10.2, "y": 20.0, "width": 1500, "height": 900}),
            &screen(),
        )
        .unwrap();
        assert_eq!((on.x, on.y), (Some(10.0), Some(20.0)));
        let off = clamp_bounds(
            &json!({"x": 5000, "y": 20, "width": 1500, "height": 900}),
            &screen(),
        )
        .unwrap();
        assert_eq!(off.x, None);
        assert_eq!(off.width, 1500.0);
    }

    #[test]
    fn tab_bar_state_lists_tabs_with_badges() {
        let mut s = crate::main_process::state::State::default();
        s.tabs.add_host(1);
        s.tabs.add_tab(1, 5, AddTabOpts::default());
        s.tabs.add_tab(1, 6, AddTabOpts::default());
        s.floors.bind(5, "/code/alpha");
        s.ask_counts.insert(6, 3);
        let st = tab_bar_state(&s, 1);
        assert_eq!(
            st,
            json!({"tabs": [
                {"id": 5, "label": "alpha", "askCount": 0, "active": false},
                {"id": 6, "label": "New floor", "askCount": 3, "active": true}
            ]})
        );
    }
}
