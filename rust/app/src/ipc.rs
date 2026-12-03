//! The renderer's IPC, Electron style (ADR-008): one Tauri command `ipc(channel, args)`
//! that plays `ipcMain.handle(channel, (event, ...args) => ...)`. The sender is the
//! webview that called (`floor-<id>` or `tabs-<hostId>`).

use serde_json::Value;
use tauri::{AppHandle, Manager, Webview};

/// Who called, as `event.sender` was in Electron.
#[derive(Clone)]
pub struct Ctx {
    pub app: AppHandle,
    /// The calling webview's label.
    pub label: String,
}

impl Ctx {
    /// The floor id when the sender is a floor page (`floor-<id>`).
    pub fn floor_id(&self) -> Option<u32> {
        self.label.strip_prefix("floor-")?.parse().ok()
    }
}

pub type IpcResult = Result<Value, String>;

/// Arguments as Electron passed them: positional, `undefined` when missing.
pub fn arg(args: &[Value], i: usize) -> &Value {
    args.get(i).unwrap_or(&Value::Null)
}

pub fn arg_str(args: &[Value], i: usize) -> Option<String> {
    arg(args, i).as_str().map(str::to_string)
}

pub fn arg_as<T: serde::de::DeserializeOwned>(args: &[Value], i: usize) -> Result<T, String> {
    serde_json::from_value(arg(args, i).clone()).map_err(|e| format!("bad argument {i}: {e}"))
}

#[tauri::command]
pub async fn ipc(webview: Webview, channel: String, args: Vec<Value>) -> IpcResult {
    let ctx = Ctx {
        app: webview.app_handle().clone(),
        label: webview.label().to_string(),
    };
    dispatch(&ctx, &channel, args).await
}

/// Routes a channel to its handler. `crate::main_process::handle` owns the channels
/// that `src/main/index.ts` registered.
pub async fn dispatch(ctx: &Ctx, channel: &str, args: Vec<Value>) -> IpcResult {
    match crate::main_process::handle(ctx, channel, args).await {
        Some(r) => r,
        None => Err(format!("No handler registered for '{channel}'")),
    }
}

/// `ipcRenderer.send(channel, ...args)`: fire and forget.
#[tauri::command]
pub async fn ipc_send(webview: Webview, channel: String, args: Vec<Value>) {
    let ctx = Ctx {
        app: webview.app_handle().clone(),
        label: webview.label().to_string(),
    };
    if let Some(Err(e)) = crate::main_process::handle(&ctx, &channel, args).await {
        log::warn!("ipc send {channel}: {e}");
    }
}
