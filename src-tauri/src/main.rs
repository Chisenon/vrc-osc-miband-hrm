//! main.rs - Tauri app: state, commands for the UI, and wiring of BLE -> OSC.
//!
//! AppState
//!   config_dir, settings  saved settings and their folder
//!   osc                   OscSender
//!   adapter               Bluetooth adapter, opened on first use
//!   session               running supervisor task and its device id
//!   status                last status sent to the UI
//!   stop_session()        aborts it and disconnects the band
//!
//! Commands (called from ui/main.js)
//!   get_settings, save_settings (validates the key, port and chatbox length;
//!                                keeps last_device as the app saved it)
//!   get_status  last status, for a UI that loads after events were sent
//!   scan        8 s scan, emits "devices" while scanning
//!   connect     start_session() for a device id
//!   disconnect
//!
//! start_session   stops any running session and starts supervise()
//! remember_device saves the device as last_device once it reaches measuring
//! On startup, if auto_connect is on and last_device and the key are set,
//! start_session(last_device) runs right away.
//!
//! supervise      runs sessions until stopped: after a disconnect, timeout or
//!                missing heart rate it waits RETRY_DELAYS and reconnects;
//!                Fatal errors (rejected key, unsupported device) stop it
//! run_attempt    finds the band (FIND_TIMEOUT), then runs one session;
//!                returns whether it got as far as measuring
//!
//! Events to the UI
//!   status {phase, message, detail}
//!                            phase: idle | connecting | authenticating | measuring
//!                                   | reconnecting | disconnected | error
//!                            message is short; detail (full error chain) is
//!                            shown as a tooltip
//!   heartrate                bpm
//!   devices                  [DeviceInfo]
//!
//! on_heart_rate  emits to the UI and sends OSC (and the chatbox if enabled);
//!                0 bpm means no reading yet, so nothing is sent
//!
//! Tray (tray.rs): the tray tooltip shows the bpm or the status; the app keeps
//! running while the window is minimized to the tray.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ble;
mod crypto;
mod miband;
mod osc;
mod settings;
mod tray;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use btleplug::api::Peripheral as _;
use btleplug::platform::Adapter;
use serde::Serialize;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};

use ble::{DeviceInfo, SessionEvent};
use settings::Settings;

const SCAN_TIME: Duration = Duration::from_secs(8);
const FIND_TIMEOUT: Duration = Duration::from_secs(15);
const RETRY_DELAYS: [u64; 4] = [2, 5, 10, 15];

struct AppState {
    config_dir: PathBuf,
    settings: Mutex<Settings>,
    osc: osc::OscSender,
    adapter: tokio::sync::Mutex<Option<Adapter>>,
    session: tokio::sync::Mutex<Option<(JoinHandle<()>, String)>>,
    status: Mutex<Status>,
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
        if let Some((task, id)) = self.session.lock().await.take() {
            task.abort();
            let adapter = self.adapter.lock().await.clone();
            if let Some(adapter) = adapter {
                if let Ok(Some(p)) = ble::known_device(&adapter, &id).await {
                    p.disconnect().await.ok();
                }
            }
        }
    }
}

#[derive(Clone, Serialize)]
struct Status {
    phase: &'static str,
    message: String,
    detail: String,
}

fn emit_status(app: &AppHandle, phase: &'static str, message: impl Into<String>) {
    emit_status_detail(app, phase, message.into(), String::new());
}

fn emit_error(app: &AppHandle, phase: &'static str, message: String, err: &anyhow::Error) {
    emit_status_detail(app, phase, message, format!("{err:#}"));
}

fn emit_status_detail(app: &AppHandle, phase: &'static str, message: String, detail: String) {
    if phase != "measuring" {
        tray::set_tooltip(app, &format!("VRC OSC HRM · {message}"));
    }
    let status = Status { phase, message, detail };
    *app.state::<AppState>().status.lock().unwrap() = status.clone();
    app.emit("status", status).ok();
}

#[tauri::command]
fn get_status(state: State<'_, AppState>) -> Status {
    state.status.lock().unwrap().clone()
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
fn save_settings(state: State<'_, AppState>, mut settings: Settings) -> Result<(), String> {
    if !settings.auth_key.trim().is_empty() {
        miband::parse_auth_key(&settings.auth_key)?;
    }
    if settings.osc_port == 0 {
        return Err("Port must be 1-65535".into());
    }
    if settings.chatbox_template.chars().count() > 144 {
        return Err("Max 144 characters".into());
    }
    state.osc.set_port(settings.osc_port);
    let mut current = state.settings.lock().unwrap();
    settings.last_device = current.last_device.clone();
    settings::save(&state.config_dir, &settings).map_err(|e| format!("Save failed: {e}"))?;
    *current = settings;
    Ok(())
}

fn remember_device(app: &AppHandle, device_id: &str) {
    let state = app.state::<AppState>();
    let mut s = state.settings.lock().unwrap();
    if s.last_device.as_deref() != Some(device_id) {
        s.last_device = Some(device_id.to_string());
        if let Err(e) = settings::save(&state.config_dir, &s) {
            eprintln!("Could not save settings: {e}");
        }
    }
}

#[tauri::command]
async fn scan(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<DeviceInfo>, String> {
    let adapter = state.adapter().await?;
    ble::scan(&adapter, SCAN_TIME, |devices| {
        app.emit("devices", devices).ok();
    })
    .await
    .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn connect(app: AppHandle, state: State<'_, AppState>, device_id: String) -> Result<(), String> {
    miband::parse_auth_key(&state.settings.lock().unwrap().auth_key)?;
    start_session(app, device_id).await;
    Ok(())
}

async fn start_session(app: AppHandle, device_id: String) {
    let state = app.state::<AppState>();
    state.stop_session().await;
    let task = tauri::async_runtime::spawn(supervise(app.clone(), device_id.clone()));
    *state.session.lock().await = Some((task, device_id));
}

async fn supervise(app: AppHandle, device_id: String) {
    let mut failures = 0usize;
    loop {
        let (reached_measuring, err) = run_attempt(&app, &device_id).await;
        if ble::is_fatal(&err) {
            emit_error(&app, "error", err.to_string(), &err);
            return;
        }
        failures = if reached_measuring { 0 } else { failures + 1 };
        let wait = RETRY_DELAYS[failures.min(RETRY_DELAYS.len() - 1)];
        emit_error(&app, "reconnecting", format!("{err} · retry in {wait} s"), &err);
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
}

async fn run_attempt(app: &AppHandle, device_id: &str) -> (bool, anyhow::Error) {
    let reached = AtomicBool::new(false);
    let result = async {
        let state = app.state::<AppState>();
        let (key, legacy) = {
            let s = state.settings.lock().unwrap();
            let key = miband::parse_auth_key(&s.auth_key).map_err(ble::Fatal)?;
            (key, s.legacy_auth)
        };
        let adapter = state.adapter().await.map_err(|e| anyhow::anyhow!(e))?;
        emit_status(app, "connecting", "Searching…");
        let p = ble::find_device(&adapter, device_id, FIND_TIMEOUT)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Band not found"))?;
        let on_event = |event: SessionEvent| match event {
            SessionEvent::Status(phase, msg) => {
                if phase == "measuring" && !reached.swap(true, Ordering::Relaxed) {
                    remember_device(app, device_id);
                }
                emit_status(app, phase, msg)
            }
            SessionEvent::HeartRate(bpm) => on_heart_rate(app, bpm),
        };
        ble::run_session(adapter, p, key, legacy, on_event).await
    }
    .await;
    let err = match result {
        Ok(()) => anyhow::anyhow!("Band disconnected"),
        Err(e) => e,
    };
    (reached.load(Ordering::Relaxed), err)
}

fn on_heart_rate(app: &AppHandle, bpm: u16) {
    app.emit("heartrate", bpm).ok();
    if bpm == 0 {
        return;
    }
    let bpm = bpm.min(255) as u8;
    tray::set_tooltip(app, &format!("VRC OSC HRM · {bpm} bpm"));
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
    emit_status(&app, "disconnected", "Disconnected");
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let config_dir = app.path().app_config_dir()?;
            let settings = settings::load(&config_dir);
            let osc = osc::OscSender::new(settings.osc_port)?;
            let auto_device = settings
                .last_device
                .clone()
                .filter(|_| settings.auto_connect && miband::parse_auth_key(&settings.auth_key).is_ok());
            app.manage(AppState {
                config_dir,
                settings: Mutex::new(settings),
                osc,
                adapter: Default::default(),
                session: Default::default(),
                status: Mutex::new(Status { phase: "idle", message: "Ready".into(), detail: String::new() }),
            });
            tray::setup(app)?;
            if let Some(id) = auto_device {
                tauri::async_runtime::spawn(start_session(app.handle().clone(), id));
            }
            Ok(())
        })
        .on_window_event(tray::on_window_event)
        .invoke_handler(tauri::generate_handler![get_settings, save_settings, get_status, scan, connect, disconnect])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
            if let RunEvent::ExitRequested { api, code: None, .. } = event {
                if tray::keep_running() {
                    api.prevent_exit();
                }
            }
        });
}
