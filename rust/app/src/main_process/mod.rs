//! Port of `src/main/index.ts`: app lifecycle, host windows and floors, and every IPC
//! channel. Split by the original's sections:
//!
//! - `state`: the module-level state (hosts, floors, tabs, persist, hive registry…);
//! - `host_window`: `hostWindow.ts` (one Tauri `Window` + tab bar + floor webviews);
//! - `windows`: hosts, floors, close confirmations, layout restore, tab bar IPC, quit;
//! - `menu`: application menu and tab context menu;
//! - `floors`: window ↔ repo (roster mirror, which hive a repo opens in, `floor:*`);
//! - `team`: scope, remembered teams, team composer;
//! - `ipc_config`: `config:*`; `ipc_fs`: fs, git, storage; `ipc_app`: the rest;
//! - `runtime`: the hive runtimes, PTY ↔ hive bookkeeping, teardown, keep-awake;
//! - `pty_ipc`: `pty:*`, `session:resolveCwd`, the agent spawn core;
//! - `hive_ipc`: `hive:*`, `control:*`, closing time, `app:resetAll`;
//! - `schedule`: missions, heartbeat, context triggers (`missions:*`, `triggers:*`);
//! - `workers`: ephemeral workers (`workers:*`) and the per-hive beats;
//! - `power`: wake detection (`power:resume`).

use crate::ipc::{Ctx, IpcResult};
use serde_json::{Map, Value};
use tauri::{AppHandle, RunEvent, Runtime};

pub mod floors;
pub mod hive_ipc;
pub mod host_window;
pub mod ipc_app;
pub mod ipc_config;
pub mod ipc_fs;
pub mod menu;
pub mod power;
pub mod pty_ipc;
pub mod runtime;
pub mod schedule;
pub mod state;
pub mod team;
pub mod windows;
pub mod workers;

/// Run a blocking function off the async runtime (`None` if it panicked).
pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(f).await.ok()
}

/// Serialize a handler's answer.
pub fn to_ipc<T: serde::Serialize>(v: T) -> IpcResult {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// `writeConfig(patch)` from a JSON object.
pub fn write_patch(patch: Value) -> Result<crate::config::HarnessConfig, String> {
    let map: Map<String, Value> = match patch {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    crate::config::write_config(&map)
}

/// Which section of `index.ts` owns a channel. `None` = not registered (yet).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    App,
    Config,
    Fs,
    Floors,
    Team,
    Tabs,
    Pty,
    Hive,
    Schedule,
    Workers,
}

/// Every channel `index.ts` registered, by section.
pub fn route(channel: &str) -> Option<Section> {
    Some(match channel {
        "app:copyToClipboard"
        | "app:readClipboard"
        | "dialog:chooseFolder"
        | "terminal:openAtFolder"
        | "skills:local"
        | "skills:catalog"
        | "skills:install"
        | "skills:uninstall"
        | "skills:reveal"
        | "tools:status"
        | "dialog:attachFiles"
        | "clipboard:saveImage"
        | "app:confirmClose"
        | "app:cancelClose"
        | "github:issues"
        | "app:setNotifications"
        | "app:openExternal"
        | "app:setLoginItem" => Section::App,
        "config:get" | "config:update" | "config:ensureHome" | "config:changeHome" => {
            Section::Config
        }
        "fs:listDir"
        | "fs:readFile"
        | "fs:readBinary"
        | "fs:writeFile"
        | "fs:statAbs"
        | "fs:revealPath"
        | "git:isRepo"
        | "git:mainRepo"
        | "git:branch"
        | "git:status"
        | "git:branches"
        | "git:diff"
        | "git:logGraph"
        | "git:commitFiles"
        | "git:showFile"
        | "git:compareRefs"
        | "git:checkout"
        | "storage:lastAutoPurge"
        | "storage:scan"
        | "storage:remove"
        | "mission:worktrees" => Section::Fs,
        "roster:write" | "floor:chooseRepo" | "floor:harnessInfo" | "floor:listRepos"
        | "floor:hiveError" | "floor:release" => Section::Floors,
        "floor:subprojects"
        | "floor:resolveWorkdir"
        | "scope:get"
        | "scope:set"
        | "mission:get"
        | "mission:set"
        | "mission:clear"
        | "teams:list"
        | "teams:save"
        | "teams:touch"
        | "teams:forget"
        | "team:analyze"
        | "team:draftAgent"
        | "team:draftAgentCancel"
        | "team:cancel"
        | "team:prompt"
        | "team:write"
        | "team:openFolder" => Section::Team,
        "floor:askCount"
        | "floor:zoom"
        | "floor:getZoom"
        | "window:startDragging"
        | "window:toggleMaximize"
        | "tabs:ready"
        | "tabs:activate"
        | "tabs:close"
        | "tabs:new"
        | "tabs:contextMenu"
        | "tabs:dragEnd" => Section::Tabs,
        "pty:spawn" | "pty:write" | "pty:resize" | "pty:redraw" | "pty:kill" | "pty:park"
        | "pty:list" | "session:resolveCwd" => Section::Pty,
        "hive:registry"
        | "hive:renameAgent"
        | "hive:setAgentHold"
        | "hive:tasks"
        | "hive:memory"
        | "hive:inbox"
        | "hive:inboxMessages"
        | "hive:send"
        | "hive:poPlans"
        | "hive:poPlanFile"
        | "hive:sendPlanHandoff"
        | "hive:patchTask"
        | "hive:deleteTask"
        | "hive:patchAgentRole"
        | "hive:agentContext"
        | "hive:agentConversation"
        | "hive:textSearch"
        | "control:pause"
        | "control:autoDelivery"
        | "control:resume"
        | "control:steer"
        | "control:halt"
        | "control:snapshot"
        | "app:startClosingTime"
        | "app:cancelClosingTime"
        | "app:resetAll" => Section::Hive,
        "missions:list" | "missions:save" | "triggers:getContext" | "triggers:setContext" => {
            Section::Schedule
        }
        "workers:list" | "workers:stop" => Section::Workers,
        _ => return None,
    })
}

/// The `sendSync` channels of this half.
pub fn route_sync(channel: &str) -> bool {
    matches!(
        channel,
        "app:readClipboardSync"
            | "roster:readSync"
            | "config:homeSync"
            | "floor:hiveKeySync"
            | "floor:repoSync"
    )
}

/// `console.log` / `console.error` of the main process: `log` records to stderr.
struct ConsoleLog;

impl log::Log for ConsoleLog {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Warn
            || (m.level() <= log::Level::Info && m.target().starts_with("ereboard"))
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("{:<5} {}", r.level(), r.args());
        }
    }
    fn flush(&self) {}
}

static CONSOLE_LOG: ConsoleLog = ConsoleLog;

/// Startup (`app.whenReady()`).
pub fn boot(app: &AppHandle) -> anyhow::Result<()> {
    if log::set_logger(&CONSOLE_LOG).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    state::set_app(app);
    // The pre-rename carry-over (Gaffer → Ereboard) runs before anything reads
    // userData, as the Electron app did; a profile dir (manual tests) skips it.
    if crate::platform::profile_dir().is_none()
        && let Some(app_data) = dirs::data_dir()
    {
        crate::legacy_user_data::migrate_legacy_user_data(
            &app_data.to_string_lossy(),
            &crate::platform::user_data_dir().to_string_lossy(),
        );
    }
    // Electron creates userData before `ready`; Tauri does not.
    if let Err(e) = std::fs::create_dir_all(crate::platform::user_data_dir()) {
        log::error!("[userData] create failed: {e}");
    }
    {
        let handle = app.clone();
        crate::platform::set_notifier(std::sync::Arc::new(move |title, body| {
            use tauri_plugin_notification::NotificationExt;
            let _ = handle
                .notification()
                .builder()
                .title(title)
                .body(body)
                .show();
        }));
    }
    // The durable store first — create_floor reads the saved window bounds. A DB
    // failure degrades to defaults, never blocks startup.
    if let Err(e) = state::PERSIST.lock().open() {
        log::error!("[db] open failed: {e}");
    }
    ensure_default_setup();
    ipc_config::migrate_agent_keyed_stores();
    // PTY output routing (a hive's god goes to its own floors only) and the exit
    // lifecycle, before any PTY can start.
    runtime::install_pty_hooks();
    // Survive sleep: no powerMonitor in Tauri, a wake is a clock jump (see `power`).
    power::start_wake_watch();
    let multi = crate::config::read_config().multi_window == Some(true);
    menu::install_app_menu(app, multi)?;
    app.on_menu_event(menu::on_menu_event);
    ipc_config::install_config_listener();
    // One-time split of the legacy shared roster.json, BEFORE any window reads its
    // roster. Never blocks startup for long (it never fails).
    floors::migrate_legacy_roster_of_home();
    let saved = state::PERSIST
        .lock()
        .get_kv(state::FLOOR_LAYOUT_KEY)
        .unwrap_or(Value::Null);
    let open_floors = crate::config::read_config().open_floors.unwrap_or_default();
    let plan = crate::floor_layout::plan_restore(&saved, &open_floors, |p| {
        std::path::Path::new(p).exists()
    });
    if plan.windows.is_empty() {
        windows::create_floor(windows::CreateFloorOpts::default());
    } else {
        windows::restore_layout(&plan);
    }
    floors::persist_open_floors();
    ipc_fs::schedule_auto_purge();
    Ok(())
}

/// App-level events: the last window closing, the dock icon clicked.
pub fn on_run_event(_app: &AppHandle, event: &RunEvent) {
    match event {
        RunEvent::ExitRequested {
            code: None, api, ..
        } => {
            let quitting = {
                let s = state::STATE.lock();
                s.allow_quit || s.app_quitting
            };
            if quitting {
                return;
            }
            api.prevent_exit();
            // `window-all-closed`: macOS keeps the app; elsewhere it is the full teardown.
            if !cfg!(target_os = "macos") {
                windows::teardown_and_quit();
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } if state::STATE.lock().hosts.is_empty() => {
            windows::create_floor(windows::CreateFloorOpts::default());
        }
        _ => {}
    }
}

/// `ipcMain.handle` / `ipcMain.on` channels. `None` = no such channel.
pub async fn handle(ctx: &Ctx, channel: &str, args: Vec<Value>) -> Option<IpcResult> {
    match route(channel)? {
        Section::App => ipc_app::handle(ctx, channel, &args).await,
        Section::Config => ipc_config::handle(ctx, channel, &args).await,
        Section::Fs => ipc_fs::handle(ctx, channel, &args).await,
        Section::Floors => floors::handle(ctx, channel, &args).await,
        Section::Team => team::handle(ctx, channel, &args).await,
        Section::Tabs => windows::handle(ctx, channel, &args).await,
        Section::Pty => pty_ipc::handle(ctx, channel, &args).await,
        Section::Hive => hive_ipc::handle(ctx, channel, &args).await,
        Section::Schedule => schedule::handle(channel, &args).await,
        Section::Workers => workers::handle(ctx, channel, &args).await,
    }
}

/// `ipcMain.on(channel, (e) => { e.returnValue = ... })` for `sendSync`.
pub fn handle_sync<R: Runtime>(_app: &AppHandle<R>, label: &str, channel: &str) -> Value {
    let floor_id = label
        .strip_prefix("floor-")
        .and_then(|n| n.parse::<u32>().ok())
        .unwrap_or(0);
    ipc_app::handle_sync(channel)
        .or_else(|| floors::handle_sync(floor_id, channel))
        .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `ipcRenderer.invoke` / `send` of the bridge that this half owns.
    const OWNED: &[&str] = &[
        "app:copyToClipboard",
        "app:readClipboard",
        "dialog:chooseFolder",
        "terminal:openAtFolder",
        "config:get",
        "config:update",
        "config:ensureHome",
        "config:changeHome",
        "fs:listDir",
        "fs:readFile",
        "fs:readBinary",
        "fs:writeFile",
        "fs:statAbs",
        "fs:revealPath",
        "git:isRepo",
        "git:mainRepo",
        "git:branch",
        "git:status",
        "git:branches",
        "git:diff",
        "git:logGraph",
        "git:commitFiles",
        "git:showFile",
        "git:compareRefs",
        "git:checkout",
        "storage:scan",
        "storage:remove",
        "mission:worktrees",
        "storage:lastAutoPurge",
        "skills:local",
        "skills:catalog",
        "skills:install",
        "skills:uninstall",
        "skills:reveal",
        "tools:status",
        "dialog:attachFiles",
        "clipboard:saveImage",
        "app:confirmClose",
        "app:cancelClose",
        "floor:askCount",
        "floor:zoom",
        "floor:getZoom",
        "tabs:ready",
        "github:issues",
        "app:setNotifications",
        "app:openExternal",
        "app:setLoginItem",
        "roster:write",
        "floor:chooseRepo",
        "floor:harnessInfo",
        "floor:hiveError",
        "floor:release",
        "floor:subprojects",
        "floor:resolveWorkdir",
        "scope:get",
        "scope:set",
        "mission:get",
        "mission:set",
        "mission:clear",
        "teams:list",
        "teams:save",
        "teams:touch",
        "teams:forget",
        "team:analyze",
        "team:cancel",
        "team:draftAgent",
        "team:draftAgentCancel",
        "team:prompt",
        "team:write",
        "team:openFolder",
        "floor:listRepos",
        "tabs:activate",
        "tabs:close",
        "tabs:new",
        "tabs:contextMenu",
        "tabs:dragEnd",
        "window:startDragging",
        "window:toggleMaximize",
    ];

    /// The runtime half's channels.
    const RUNTIME: &[&str] = &[
        "pty:spawn",
        "pty:write",
        "pty:resize",
        "pty:redraw",
        "pty:kill",
        "pty:park",
        "pty:list",
        "session:resolveCwd",
        "hive:registry",
        "hive:renameAgent",
        "hive:setAgentHold",
        "hive:tasks",
        "hive:memory",
        "hive:inbox",
        "hive:inboxMessages",
        "hive:send",
        "hive:poPlans",
        "hive:poPlanFile",
        "hive:sendPlanHandoff",
        "hive:patchTask",
        "hive:deleteTask",
        "hive:patchAgentRole",
        "hive:agentContext",
        "hive:agentConversation",
        "hive:textSearch",
        "control:pause",
        "control:autoDelivery",
        "control:resume",
        "control:steer",
        "control:halt",
        "control:snapshot",
        "missions:list",
        "missions:save",
        "triggers:getContext",
        "triggers:setContext",
        "app:startClosingTime",
        "app:cancelClosingTime",
        "app:resetAll",
        "workers:list",
        "workers:stop",
    ];

    #[test]
    fn every_owned_channel_is_routed() {
        for c in OWNED.iter().chain(RUNTIME) {
            assert!(route(c).is_some(), "{c} not routed");
        }
        assert_eq!(route("nope:nope"), None);
    }

    #[test]
    fn sync_channels() {
        for c in [
            "app:readClipboardSync",
            "roster:readSync",
            "config:homeSync",
            "floor:hiveKeySync",
            "floor:repoSync",
        ] {
            assert!(route_sync(c));
        }
        assert!(!route_sync("config:get"));
    }

    #[test]
    fn sections() {
        assert_eq!(route("tabs:dragEnd"), Some(Section::Tabs));
        assert_eq!(route("team:write"), Some(Section::Team));
        assert_eq!(route("git:checkout"), Some(Section::Fs));
        assert_eq!(route("floor:release"), Some(Section::Floors));
    }
}

/// No onboarding wizard (Ereboard is for developers): the first launch writes the
/// defaults the wizard used to ask for. The hive home is `~/ereboard/hive`;
/// the god's engine stays the config default (claude); repos are picked per floor.
fn ensure_default_setup() {
    let cfg = crate::config::read_config();
    let mut patch = serde_json::Map::new();
    if !cfg.onboarding_complete {
        patch.insert("onboardingComplete".into(), Value::Bool(true));
        patch.insert("audience".into(), Value::String("technical".into()));
    }
    if cfg
        .harness_home
        .as_deref()
        .is_none_or(|h| h.trim().is_empty())
    {
        let home = default_harness_home();
        let made = crate::config::ensure_harness_home(&home);
        if made.ok {
            patch.insert("harnessHome".into(), Value::String(home));
        } else {
            log::error!("[setup] cannot create {home}: {:?}", made.error);
        }
    }
    if !patch.is_empty()
        && let Err(e) = crate::config::write_config(&patch)
    {
        log::error!("[setup] cannot write the default config: {e}");
    }
}

fn default_harness_home() -> String {
    crate::path_util::join(&[state::harness_parent().as_str(), "hive"])
}

#[cfg(test)]
mod setup_tests {
    #[test]
    fn default_home_sits_in_the_harness_parent() {
        assert!(super::default_harness_home().ends_with("/ereboard/hive"));
    }
}
