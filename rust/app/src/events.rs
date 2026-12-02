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

/// Tauri event names allow `[A-Za-z0-9-/:_]`; Electron channels such as
/// `pty:data:<id>` may hold other characters, which the bridge encodes the same way.
pub fn event_name(channel: &str) -> String {
    channel
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-/:_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn emit_to(app: &AppHandle, label: &str, channel: &str, payload: Value) {
    let target = EventTarget::Webview {
        label: label.to_string(),
    };
    if let Err(e) = app.emit_to(target, &event_name(channel), payload) {
        log::warn!("emit {channel} to {label}: {e}");
    }
}
