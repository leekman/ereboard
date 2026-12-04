//! Port of `src/main/hostWindow.ts` (ADR-009): a host window is one Tauri `Window`
//! holding a tab bar webview (`tabs-<hostId>`, `tabs.html`) and the floors (repo pages)
//! as child webviews (`floor-<id>`). The host only lays webviews out and never loads,
//! reloads or destroys a floor.
//!
//! The host's bookkeeping (`HostWindow`) lives in `STATE.hosts`; the functions here read
//! it under the lock, release it, then drive Tauri (see `state.rs`, lock discipline).
//!
//! API (crate): [`HostWindow`], [`Rect`], [`layout_rects`], [`TAB_BAR_HEIGHT`],
//! [`MIN_WIN`], [`DEFAULT_WIN`], [`BACKGROUND`], [`host_window`], [`host_layout`],
//! [`host_attach`], [`host_detach`], [`host_show`], [`host_set_tabs`], [`on_bar_loaded`].

use super::state::{STATE, app, bar_label, floor_label, host_label};
use serde_json::Value;
use tauri::webview::Color;
use tauri::{LogicalPosition, LogicalSize, Manager, Window};

/// Minimum host size (a floor's layout needs it).
pub const MIN_WIN: (f64, f64) = (1280.0, 800.0);
/// Host size when no geometry is saved.
pub const DEFAULT_WIN: (f64, f64) = (1440.0, 900.0);
/// Window and floor background: matches the splash (`#191816`, Pierre & or).
pub const BACKGROUND: Color = Color(25, 24, 22, 255);
/// miroir de `TAB_BAR_HEIGHT` (src/shared/tabs.ts).
pub const TAB_BAR_HEIGHT: f64 = 36.0;

/// One host's bookkeeping: the floors it shows, the active one, the bar state.
#[derive(Debug, Clone, Default)]
pub struct HostWindow {
    pub id: u32,
    /// Floors attached to this host, in attach order.
    pub floors: Vec<u32>,
    pub active: Option<u32>,
    pub bar_visible: bool,
    /// The last tab state, replayed when the bar page (re)loads.
    pub last_state: Option<Value>,
    pub bar_loaded: bool,
    /// Floors being unloaded before the host closes: further close requests wait.
    pub unloading: bool,
    /// Set once its floors are unloaded: the next close request goes through.
    pub close_allowed: bool,
    /// Debounce generation of the `window.bounds` save.
    pub save_gen: u64,
}

impl HostWindow {
    pub fn new(id: u32) -> Self {
        HostWindow {
            id,
            ..Default::default()
        }
    }
}

/// A logical rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// `HostWindow.layout()`: the bar on top (when visible), every floor below it.
pub fn layout_rects(width: f64, height: f64, bar_visible: bool) -> (Option<Rect>, Rect) {
    let bar = bar_visible.then_some(Rect {
        x: 0.0,
        y: 0.0,
        width,
        height: TAB_BAR_HEIGHT,
    });
    let y = if bar_visible { TAB_BAR_HEIGHT } else { 0.0 };
    let floor = Rect {
        x: 0.0,
        y,
        width,
        height: (height - y).max(0.0),
    };
    (bar, floor)
}

/// The host's native window, if it is still open.
pub fn host_window(host_id: u32) -> Option<Window> {
    app()?.get_window(&host_label(host_id))
}

/// The window's content size, in logical pixels.
pub fn content_size(win: &Window) -> Option<(f64, f64)> {
    let scale = win.scale_factor().ok()?;
    let size = win.inner_size().ok()?.to_logical::<f64>(scale);
    Some((size.width, size.height))
}

/// Positions the bar and every floor of the host.
pub fn host_layout(host_id: u32) {
    let Some((floors, bar_visible)) = STATE
        .lock()
        .hosts
        .get(&host_id)
        .map(|h| (h.floors.clone(), h.bar_visible))
    else {
        return;
    };
    let Some(app) = app() else { return };
    let Some(win) = host_window(host_id) else {
        return;
    };
    let Some((width, height)) = content_size(&win) else {
        return;
    };
    let (bar, floor) = layout_rects(width, height, bar_visible);
    if let (Some(r), Some(wv)) = (bar, app.get_webview(&bar_label(host_id))) {
        let _ = wv.set_position(LogicalPosition::new(r.x, r.y));
        let _ = wv.set_size(LogicalSize::new(r.width, r.height));
    }
    for id in floors {
        if let Some(wv) = app.get_webview(&floor_label(id)) {
            let _ = wv.set_position(LogicalPosition::new(floor.x, floor.y));
            let _ = wv.set_size(LogicalSize::new(floor.width, floor.height));
        }
    }
}

/// Adds the floor's webview (already a child of this window): hidden until shown,
/// unless it is the only one.
pub fn host_attach(host_id: u32, floor_id: u32) {
    let hide = {
        let mut s = STATE.lock();
        let Some(h) = s.hosts.get_mut(&host_id) else {
            return;
        };
        if !h.floors.contains(&floor_id) {
            h.floors.push(floor_id);
        }
        if h.active.is_none() {
            h.active = Some(floor_id);
            false
        } else {
            h.active != Some(floor_id)
        }
    };
    if hide && let Some(wv) = app().and_then(|a| a.get_webview(&floor_label(floor_id))) {
        let _ = wv.hide();
    }
    host_layout(host_id);
}

/// Removes the floor from the host's layout; its page stays alive (hidden).
pub fn host_detach(host_id: u32, floor_id: u32) {
    {
        let mut s = STATE.lock();
        let Some(h) = s.hosts.get_mut(&host_id) else {
            return;
        };
        let before = h.floors.len();
        h.floors.retain(|f| *f != floor_id);
        if h.floors.len() == before {
            return;
        }
        if h.active == Some(floor_id) {
            h.active = None;
        }
    }
    if let Some(wv) = app().and_then(|a| a.get_webview(&floor_label(floor_id))) {
        let _ = wv.hide();
    }
}

/// Makes this floor the only visible one and gives it the keyboard focus.
pub fn host_show(host_id: u32, floor_id: u32) {
    let floors = {
        let mut s = STATE.lock();
        let Some(h) = s.hosts.get_mut(&host_id) else {
            return;
        };
        if !h.floors.contains(&floor_id) {
            return;
        }
        h.active = Some(floor_id);
        h.floors.clone()
    };
    let Some(app) = app() else { return };
    for id in &floors {
        if let Some(wv) = app.get_webview(&floor_label(*id)) {
            let _ = if *id == floor_id {
                wv.show()
            } else {
                wv.hide()
            };
        }
    }
    host_layout(host_id);
    // A host still hidden (first floor loading) gets the focus when it is shown.
    let visible = host_window(host_id).is_some_and(|w| w.is_visible().unwrap_or(false));
    if visible && let Some(wv) = app.get_webview(&floor_label(floor_id)) {
        let _ = wv.set_focus();
    }
}

/// Bar visible only with at least two tabs; the bar page gets the state.
pub fn host_set_tabs(host_id: u32, state: Value) {
    let (visible, loaded) = {
        let mut s = STATE.lock();
        let Some(h) = s.hosts.get_mut(&host_id) else {
            return;
        };
        let count = state
            .get("tabs")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        h.last_state = Some(state.clone());
        h.bar_visible = count >= 2;
        (h.bar_visible, h.bar_loaded)
    };
    let Some(app) = app() else { return };
    if let Some(bar) = app.get_webview(&bar_label(host_id)) {
        let _ = if visible { bar.show() } else { bar.hide() };
    }
    host_layout(host_id);
    if loaded {
        crate::events::emit_to(&app, &bar_label(host_id), "tabs:state", state);
    }
}

/// The bar page finished loading: a state set before it loaded would be lost, replay it.
pub fn on_bar_loaded(host_id: u32) {
    let last = {
        let mut s = STATE.lock();
        let Some(h) = s.hosts.get_mut(&host_id) else {
            return;
        };
        h.bar_loaded = true;
        h.last_state.clone()
    };
    if let (Some(state), Some(app)) = (last, app()) {
        crate::events::emit_to(&app, &bar_label(host_id), "tabs:state", state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_without_bar_fills_the_window() {
        let (bar, floor) = layout_rects(1440.0, 900.0, false);
        assert_eq!(bar, None);
        assert_eq!(
            floor,
            Rect {
                x: 0.0,
                y: 0.0,
                width: 1440.0,
                height: 900.0
            }
        );
    }

    #[test]
    fn layout_with_bar_puts_floors_below_it() {
        let (bar, floor) = layout_rects(1280.0, 800.0, true);
        assert_eq!(
            bar,
            Some(Rect {
                x: 0.0,
                y: 0.0,
                width: 1280.0,
                height: TAB_BAR_HEIGHT
            })
        );
        assert_eq!(floor.y, TAB_BAR_HEIGHT);
        assert_eq!(floor.height, 800.0 - TAB_BAR_HEIGHT);
    }

    #[test]
    fn layout_never_goes_negative() {
        let (_, floor) = layout_rects(100.0, 10.0, true);
        assert_eq!(floor.height, 0.0);
    }
}
