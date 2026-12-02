//! Port of `src/main/index.ts`: app lifecycle, host windows and floors, hive runtimes,
//! and every IPC channel. Split by the original's sections.

use crate::ipc::{Ctx, IpcResult};
use serde_json::Value;
use tauri::{AppHandle, Runtime};

pub mod windows;

/// Startup (`app.whenReady()`).
pub fn boot(app: &AppHandle) -> anyhow::Result<()> {
    windows::open_initial(app)
}

/// `ipcMain.handle` / `ipcMain.on` channels. `None` = no such channel.
pub async fn handle(ctx: &Ctx, channel: &str, args: Vec<Value>) -> Option<IpcResult> {
    let _ = (ctx, args);
    match channel {
        _ => None,
    }
}

/// `ipcMain.on(channel, (e) => { e.returnValue = ... })` for `sendSync`.
pub fn handle_sync<R: Runtime>(app: &AppHandle<R>, label: &str, channel: &str) -> Value {
    let _ = (app, label);
    match channel {
        _ => Value::Null,
    }
}
