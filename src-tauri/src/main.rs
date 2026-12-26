// Without this, Windows opens a console window beside the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod sources;
mod state;

use tauri::Manager;

use crate::state::AppState;

fn main() {
    tauri::Builder::default()
        // Two running copies could work on the same files. This must come first.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                // Failing to raise the window is not worth an error message.
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            app.manage(AppState::open(&app.path().app_data_dir()?)?);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::sources,
            commands::space,
            commands::scan,
            commands::find_similar,
            commands::folders,
            commands::photos_in,
            commands::preview,
            commands::create_job,
            commands::run_job,
            commands::delete_originals,
            commands::restore_originals,
            commands::jobs,
            commands::failures,
            commands::open_library,
            commands::cancel,
        ])
        .run(tauri::generate_context!())
        .expect("Kestrel could not start");
}
