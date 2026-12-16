//! main.rs - Tauri app: state and settings commands (Bluetooth comes next).
//!
//! Modules
//!   crypto, miband  band authentication (unused until the Bluetooth code)
//!   osc             OSC sender to VRChat
//!   settings        settings.json load / save
//!
//! AppState
//!   config_dir, settings  saved settings and their folder
//!   osc                   OscSender
//!
//! Commands (called from ui/main.js)
//!   get_settings, save_settings (validates the key, port and chatbox length)

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(dead_code)]
mod crypto;
#[allow(dead_code)]
mod miband;
#[allow(dead_code)]
mod osc;
mod settings;

use std::path::PathBuf;
use std::sync::Mutex;

use tauri::{Manager, State};

use settings::Settings;

struct AppState {
    config_dir: PathBuf,
    settings: Mutex<Settings>,
    osc: osc::OscSender,
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
fn save_settings(state: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    if !settings.auth_key.trim().is_empty() {
        miband::parse_auth_key(&settings.auth_key)?;
    }
    if settings.osc_port == 0 {
        return Err("OSC port must be between 1 and 65535.".into());
    }
    if settings.chatbox_template.chars().count() > 144 {
        return Err("Chatbox text can be at most 144 characters.".into());
    }
    state.osc.set_port(settings.osc_port);
    settings::save(&state.config_dir, &settings).map_err(|e| format!("Could not save settings: {e}"))?;
    *state.settings.lock().unwrap() = settings;
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let config_dir = app.path().app_config_dir()?;
            let settings = settings::load(&config_dir);
            let osc = osc::OscSender::new(settings.osc_port)?;
            app.manage(AppState {
                config_dir,
                settings: Mutex::new(settings),
                osc,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![get_settings, save_settings])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
