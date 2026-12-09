// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod gate;
mod osc;
mod settings;

use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};

struct AppState {
    engine: Mutex<Option<engine::EngineHandle>>,
}

fn config_dir(app: &AppHandle) -> PathBuf {
    app.path().app_config_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Find the Whisper model: the user's chosen file, else the one bundled with the app.
fn resolve_model(app: &AppHandle, custom: &str) -> Result<PathBuf, String> {
    let custom = custom.trim();
    if !custom.is_empty() {
        let p = PathBuf::from(custom);
        return if p.is_file() { Ok(p) } else { Err(format!("Model file not found: {custom}")) };
    }
    let mut dirs = Vec::new();
    if let Ok(r) = app.path().resource_dir() {
        dirs.push(r.join("models"));
    }
    dirs.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("models"));
    for d in dirs {
        if let Ok(rd) = std::fs::read_dir(&d) {
            let mut bins: Vec<PathBuf> = rd
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().map(|x| x == "bin").unwrap_or(false))
                .collect();
            bins.sort();
            if let Some(p) = bins.into_iter().next() {
                return Ok(p);
            }
        }
    }
    Err("No speech model found. Reinstall the app, or choose a Whisper .bin model in Settings.".into())
}

#[derive(Serialize)]
struct ModelInfo {
    ok: bool,
    path: String,
    message: String,
}

#[tauri::command]
fn model_info(app: AppHandle, custom: String) -> ModelInfo {
    match resolve_model(&app, &custom) {
        Ok(p) => ModelInfo { ok: true, path: p.display().to_string(), message: String::new() },
        Err(e) => ModelInfo { ok: false, path: String::new(), message: e },
    }
}

#[tauri::command]
fn load_settings(app: AppHandle) -> settings::Settings {
    settings::load(&config_dir(&app))
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: settings::Settings) -> Result<(), String> {
    settings::save(&config_dir(&app), &settings).map_err(|e| e.to_string())
}

#[tauri::command]
fn list_devices() -> Result<Vec<engine::DeviceInfo>, String> {
    engine::list_devices()
}

#[tauri::command]
async fn start_engine(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: settings::Settings,
) -> Result<engine::StartInfo, String> {
    if let Some(old) = state.engine.lock().unwrap().take() {
        old.stop();
    }
    let model = resolve_model(&app, &settings.model_path)?;
    let (handle, info) = engine::start(app.clone(), settings, model)?;
    *state.engine.lock().unwrap() = Some(handle);
    Ok(info)
}

#[tauri::command]
async fn stop_engine(state: State<'_, AppState>) -> Result<(), String> {
    if let Some(h) = state.engine.lock().unwrap().take() {
        h.stop();
    }
    Ok(())
}

#[tauri::command]
fn send_osc(host: String, port: u16, address: String, args: Vec<String>) -> Result<(), String> {
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    osc::send(&host, port, &address, &a).map_err(|e| e.to_string())
}

/// Save the transcript to Documents/Talk Back Control/ and return the path.
#[tauri::command]
fn save_transcript(app: AppHandle, filename: String, text: String) -> Result<String, String> {
    let base = app
        .path()
        .document_dir()
        .or_else(|_| app.path().home_dir())
        .map_err(|e| e.to_string())?
        .join("Talk Back Control");
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    let safe: String = filename
        .chars()
        .map(|c| if c.is_alphanumeric() || " ._-".contains(c) { c } else { '-' })
        .collect();
    let path = base.join(safe);
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

fn main() {
    tauri::Builder::default()
        .manage(AppState { engine: Mutex::new(None) })
        .invoke_handler(tauri::generate_handler![
            model_info,
            load_settings,
            save_settings,
            list_devices,
            start_engine,
            stop_engine,
            send_osc,
            save_transcript
        ])
        .run(tauri::generate_context!())
        .expect("error while running Talk Back Control");
}
