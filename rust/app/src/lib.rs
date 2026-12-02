//! Ereboard on Tauri 2. `main_process` is the port of `src/main/index.ts`; every other
//! module ports the `src/main/<name>.ts` file of the same name (snake_case).

pub mod events;
pub mod ipc;
pub mod js_value;
pub mod main_process;
pub mod path_util;
pub mod platform;
pub mod sync;

pub mod agent_keys;
pub mod claude_background;
pub mod cli_install;
pub mod closing_time;
pub mod config;
pub mod control;
pub mod conversation;
pub mod db;
pub mod fetch_text;
pub mod floor_close;
pub mod floor_layout;
pub mod floor_open;
pub mod floors;
pub mod fs;
pub mod git;
pub mod github;
pub mod harness_key;
pub mod harness_registry;
pub mod harness_runtime;
pub mod hidden_claude;
pub mod hive;
pub mod hive_move;
pub mod hooks;
pub mod legacy_user_data;
pub mod mission_targets;
pub mod node_install;
pub mod proc_kill;
pub mod project_info;
pub mod pty;
pub mod pty_env;
pub mod pty_routing;
pub mod pty_teardown;
pub mod reflect;
pub mod repo_harness;
pub mod roster;
pub mod roster_migration;
pub mod shell_env;
pub mod skills;
pub mod subprojects;
pub mod tab_model;
pub mod team_composer;
pub mod team_store;
pub mod transcript;
pub mod worker_launch;
pub mod worker_wake;
pub mod worktree_deps;
pub mod worktree_storage;

pub fn run() {
    let mut builder = tauri::Builder::default();
    // Must be the first plugin: a second launch focuses the active floor and exits
    // (`requestSingleInstanceLock` + `second-instance`). A separate profile
    // (EREBOARD_PROFILE_DIR) runs next to the normal app instead.
    if platform::profile_dir().is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|_app, _argv, _cwd| {
            main_process::windows::focus_active_floor();
        }));
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .register_uri_scheme_protocol(sync::SCHEME, sync::handle)
        .invoke_handler(tauri::generate_handler![ipc::ipc, ipc::ipc_send])
        .setup(|app| {
            main_process::boot(app.handle())?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Ereboard")
        .run(|app, event| main_process::on_run_event(app, &event));
}
