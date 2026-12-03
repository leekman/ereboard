//! Ereboard on Tauri 2. `main_process` is the port of `src/main/index.ts`; the logic
//! without Tauri lives in the `ereboard-core` crate, re-exported here so that
//! `crate::config`, `crate::hive`… keep resolving.

pub mod events;
pub mod ipc;
pub mod main_process;
pub mod sync;

pub use ereboard_core::*;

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
