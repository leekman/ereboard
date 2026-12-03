//! `webContents.send` over Tauri: an event emitted to one webview, by label.

use crate::platform::Sink;
use serde_json::Value;
use tauri::{AppHandle, Emitter, EventTarget, Manager};

pub struct WebviewSink {
    pub app: AppHandle,
    pub label: String,
    pub floor_id: u32,
}

impl Sink for WebviewSink {
    fn id(&self) -> u32 {
        self.floor_id
    }
    fn send(&self, channel: &str, payload: Value) {
        emit_to(&self.app, &self.label, channel, payload);
    }
    fn is_destroyed(&self) -> bool {
        self.app.get_webview(&self.label).is_none()
    }
}

/// The ONE Tauri event every `webContents.send` travels on, as `{ channel, payload }`.
/// The bridge registers a single listener for it when the page starts and dispatches
/// by channel locally, so `ipcRenderer.on` is synchronous as under Electron: a
/// per-channel Tauri `listen` is asynchronous, and whatever was emitted before it
/// resolved (a terminal's first output, the tab bar's state at load) was lost.
pub const IPC_EVENT: &str = "ereboard:ipc";

pub fn emit_to(app: &AppHandle, label: &str, channel: &str, payload: Value) {
    let target = EventTarget::Webview {
        label: label.to_string(),
    };
    let message = serde_json::json!({ "channel": channel, "payload": payload });
    if let Err(e) = app.emit_to(target, IPC_EVENT, message) {
        log::warn!("emit {channel} to {label}: {e}");
    }
}
