//! The SixM launcher's window. Everything it does is in `sixm-launcher-core`;
//! this file only passes the page's requests to it and its events back.

// No console window behind the launcher in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use sixm_launcher_core::browser::{Details, Listing};
use sixm_launcher_core::runtime::RuntimeSettings;
use sixm_launcher_core::{Effect, Event, Launcher, RuntimeSummary, SessionState, Settings};
use tauri::{AppHandle, Emitter, Manager, State};

/// The name the page listens on for log lines and connection changes.
const EVENT: &str = "sixm-event";

struct App(Launcher);

#[tauri::command]
fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command]
fn get_settings(app: State<'_, App>) -> Settings {
    app.0.settings()
}

#[tauri::command]
fn save_settings(app: State<'_, App>, player_name: String, masters: Vec<String>) -> Settings {
    app.0.save_settings(&player_name, masters)
}

#[tauri::command]
fn set_favorite(app: State<'_, App>, address: String, favorite: bool) -> Result<bool, String> {
    app.0.set_favorite(&address, favorite)
}

#[tauri::command]
fn clear_history(app: State<'_, App>) {
    app.0.forget_history();
}

#[tauri::command]
fn get_state(app: State<'_, App>) -> SessionState {
    app.0.state()
}

#[tauri::command]
fn connect(app: State<'_, App>, address: String, secure: bool) -> Result<(), String> {
    app.0.connect(&address, secure)
}

#[tauri::command]
fn disconnect(app: State<'_, App>) {
    app.0.disconnect();
}

#[tauri::command]
async fn refresh(app: State<'_, App>) -> Result<Listing, String> {
    Ok(app.0.refresh().await)
}

#[tauri::command]
async fn details(app: State<'_, App>, address: String, secure: bool) -> Result<Details, String> {
    app.0.details(&address, secure).await
}

#[tauri::command]
async fn pings(
    app: State<'_, App>,
    servers: Vec<(String, bool)>,
) -> Result<Vec<Option<u32>>, String> {
    // The page asks for the rows it shows; a runaway request is cut, not served.
    let servers: Vec<_> = servers.into_iter().take(64).collect();
    Ok(app.0.pings(&servers).await)
}

#[tauri::command]
async fn exec(app: State<'_, App>, line: String) -> Result<Effect, String> {
    Ok(app.0.exec(&line).await)
}

/// What is chosen about the optional game runtime, and what was found on disk.
#[tauri::command]
fn get_runtime(app: State<'_, App>) -> RuntimeSummary {
    app.0.runtime_summary()
}

#[tauri::command]
fn save_runtime(app: State<'_, App>, settings: RuntimeSettings) -> RuntimeSummary {
    app.0.save_runtime(settings)
}

#[tauri::command]
fn quit(handle: AppHandle) {
    handle.exit(0);
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let settings = app
                .path()
                .app_config_dir()
                .map_err(|e| format!("no place to keep settings: {e}"))?
                .join("settings.json");
            let handle = app.handle().clone();
            let launcher = Launcher::new(
                settings,
                Arc::new(move |event: Event| {
                    // A window that is closing has nobody to tell.
                    let _ = handle.emit(EVENT, event);
                }),
            );
            app.manage(App(launcher));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            version,
            get_settings,
            save_settings,
            set_favorite,
            clear_history,
            get_state,
            connect,
            disconnect,
            refresh,
            details,
            pings,
            exec,
            get_runtime,
            save_runtime,
            quit,
        ])
        .run(tauri::generate_context!())
        .expect("the SixM launcher could not start");
}
