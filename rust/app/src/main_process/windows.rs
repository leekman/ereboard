//! Port of `src/main/hostWindow.ts` and the floor/window half of `index.ts` (ADR-009):
//! a host is a Tauri `Window` holding a tab-bar webview and one webview per floor.

use tauri::{AppHandle, LogicalPosition, LogicalSize, WebviewBuilder, WebviewUrl, WindowBuilder};

pub const MIN_WIN: (f64, f64) = (1280.0, 800.0);
pub const DEFAULT_WIN: (f64, f64) = (1440.0, 900.0);

pub fn open_initial(app: &AppHandle) -> anyhow::Result<()> {
    let win = WindowBuilder::new(app, "host-1")
        .title("Ereboard")
        .inner_size(DEFAULT_WIN.0, DEFAULT_WIN.1)
        .min_inner_size(MIN_WIN.0, MIN_WIN.1)
        .build()?;
    let floor = WebviewBuilder::new("floor-1", WebviewUrl::App("index.html".into()));
    win.add_child(
        floor.auto_resize(),
        LogicalPosition::new(0.0, 0.0),
        LogicalSize::new(DEFAULT_WIN.0, DEFAULT_WIN.1),
    )?;
    Ok(())
}
