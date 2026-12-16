//! main.rs - Tauri app: state, commands for the UI, and wiring of BLE -> OSC.
//!
//! AppState
//!   config_dir, settings  saved settings and their folder
//!   osc                   OscSender
//!   adapter               Bluetooth adapter, opened on first use
//!   found                 devices from the last scan, by id
//!   session               running band session (task + peripheral)
//!   stop_session()        aborts it and disconnects the band
//!
//! Commands (called from ui/main.js)
//!   get_settings, save_settings (validates the key, port and chatbox length)
//!   scan        8 s scan, emits "devices" while scanning
//!   connect     starts a session with a scanned device
//!   disconnect
//!
//! Events to the UI
//!   status {phase, message}  connecting | authenticating | measuring | disconnected | error
//!   heartrate                bpm
//!   devices                  [DeviceInfo]
//!
//! on_heart_rate  emits to the UI and sends OSC (and the chatbox if enabled);
//!                0 bpm means no reading yet, so nothing is sent

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ble;
mod crypto;
mod miband;
mod osc;
mod settings;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use btleplug::api::Peripheral as _;
use btleplug::platform::{Adapter, Peripheral};
use serde::Serialize;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager, State};

use ble::{DeviceInfo, SessionEvent};
use settings::Settings;

const SCAN_TIME: Duration = Duration::from_secs(8);

struct AppState {
    config_dir: PathBuf,
    settings: Mutex<Settings>,
    osc: osc::OscSender,
    adapter: tokio::sync::Mutex<Option<Adapter>>,
    found: tokio::sync::Mutex<HashMap<String, Peripheral>>,
    session: tokio::sync::Mutex<Option<(JoinHandle<()>, Peripheral)>>,
}

impl AppState {
    async fn adapter(&self) -> Result<Adapter, String> {
        let mut guard = self.adapter.lock().await;
        if guard.is_none() {
            *guard = Some(ble::first_adapter().await.map_err(|e| format!("{e:#}"))?);
        }
        Ok(guard.clone().unwrap())
    }

    async fn stop_session(&self) {
        if let Some((task, p)) = self.session.lock().await.take() {
            task.abort();
            p.disconnect().await.ok();
        }
    }
}

#[derive(Clone, Serialize)]
struct Status {
    phase: &'static str,
    message: String,
}

fn emit_status(app: &AppHandle, phase: &'static str, message: impl Into<String>) {
    app.emit("status", Status { phase, message: message.into() }).ok();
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

#[tauri::command]
async fn scan(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<DeviceInfo>, String> {
    let adapter = state.adapter().await?;
    let found = ble::scan(&adapter, SCAN_TIME, |devices| {
        app.emit("devices", devices).ok();
    })
    .await
    .map_err(|e| format!("{e:#}"))?;
    let mut map = state.found.lock().await;
    map.clear();
    let mut list = Vec::new();
    for (info, p) in found {
        map.insert(info.id.clone(), p);
        list.push(info);
    }
    Ok(list)
}

#[tauri::command]
async fn connect(app: AppHandle, state: State<'_, AppState>, device_id: String) -> Result<(), String> {
    let (key, legacy) = {
        let s = state.settings.lock().unwrap();
        (miband::parse_auth_key(&s.auth_key)?, s.legacy_auth)
    };
    let peripheral = state
        .found
        .lock()
        .await
        .get(&device_id)
        .cloned()
        .ok_or("That device is no longer in the list. Scan again.")?;
    let adapter = state.adapter().await?;
    state.stop_session().await;

    let task_app = app.clone();
    let p = peripheral.clone();
    let task = tauri::async_runtime::spawn(async move {
        let app = task_app;
        let on_event = |event: SessionEvent| match event {
            SessionEvent::Status(phase, msg) => emit_status(&app, phase, msg),
            SessionEvent::HeartRate(bpm) => on_heart_rate(&app, bpm),
        };
        match ble::run_session(adapter, p, key, legacy, on_event).await {
            Ok(()) => emit_status(&app, "disconnected", "Disconnected."),
            Err(e) => emit_status(&app, "error", format!("{e:#}")),
        }
    });
    *state.session.lock().await = Some((task, peripheral));
    Ok(())
}

fn on_heart_rate(app: &AppHandle, bpm: u16) {
    app.emit("heartrate", bpm).ok();
    if bpm == 0 {
        return;
    }
    let bpm = bpm.min(255) as u8;
    let state = app.state::<AppState>();
    state.osc.send_heart_rate(bpm);
    let s = state.settings.lock().unwrap();
    if s.chatbox_enabled {
        state.osc.send_chatbox(osc::chatbox_text(&s.chatbox_template, bpm));
    }
}

#[tauri::command]
async fn disconnect(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.stop_session().await;
    emit_status(&app, "disconnected", "Disconnected.");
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
                adapter: Default::default(),
                found: Default::default(),
                session: Default::default(),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![get_settings, save_settings, scan, connect, disconnect])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
