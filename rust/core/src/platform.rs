//! What the original got from Electron outside of windows: the app's data folder,
//! desktop notifications, and a sink to push events to a page (a `WebContents`).
//! Leaf modules depend on this, never on Tauri directly, so they stay testable.

use parking_lot::RwLock;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

static USER_DATA: RwLock<Option<PathBuf>> = RwLock::new(None);
pub type Notifier = Arc<dyn Fn(&str, &str) + Send + Sync>;

static NOTIFIER: RwLock<Option<Notifier>> = RwLock::new(None);

/// `EREBOARD_PROFILE_DIR`: a separate profile (manual tests next to a running app):
/// its own userData and hives, no single-instance lock.
pub fn profile_dir() -> Option<PathBuf> {
    std::env::var_os("EREBOARD_PROFILE_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// `app.getPath('userData')`: the folder the Electron app used, taken over (ADR-014).
/// Tests set a temp dir.
pub fn user_data_dir() -> PathBuf {
    if let Some(p) = USER_DATA.read().clone() {
        return p;
    }
    if let Some(p) = profile_dir() {
        return p.join("userData");
    }
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Ereboard")
}

pub fn set_user_data_dir(p: PathBuf) {
    *USER_DATA.write() = Some(p);
}

/// `app.getPath('home')`.
pub fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// `app.isPackaged`.
pub fn is_packaged() -> bool {
    !cfg!(debug_assertions)
}

/// `new Notification({ title, body }).show()`. A no-op until the app installs a notifier.
pub fn notify(title: &str, body: &str) {
    if let Some(n) = NOTIFIER.read().clone() {
        n(title, body);
    }
}

pub fn set_notifier(f: Notifier) {
    *NOTIFIER.write() = Some(f);
}

/// A page that receives events, the stand-in for an Electron `WebContents`.
/// `id` is stable for the page's life (the floor's id); `send` is `webContents.send`.
pub trait Sink: Send + Sync {
    fn id(&self) -> u32;
    fn send(&self, channel: &str, payload: Value);
    fn is_destroyed(&self) -> bool {
        false
    }
}

pub type SinkRef = Arc<dyn Sink>;

/// A sink that records what it was sent, for tests.
#[derive(Default)]
pub struct RecordingSink {
    pub sink_id: u32,
    pub sent: parking_lot::Mutex<Vec<(String, Value)>>,
}

impl Sink for RecordingSink {
    fn id(&self) -> u32 {
        self.sink_id
    }
    fn send(&self, channel: &str, payload: Value) {
        self.sent.lock().push((channel.to_string(), payload));
    }
}
