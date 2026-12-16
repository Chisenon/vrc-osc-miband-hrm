//! tray.rs - system tray icon; minimizing the window hides it to the tray.
//!
//! The window (WebView2, ~120 MB) is destroyed when minimized, so the app keeps
//! sending heart rate at about 5 MB. Closing the window with × quits as usual.
//!
//! IN_TRAY              true while the window is destroyed for the tray;
//!                      keep_running() then stops the app from exiting
//! setup(app)           tray icon with menu Show / Quit; left click shows the window
//! show_window(app)     focuses the window, or rebuilds it from tauri.conf.json
//! on_window_event      on minimize: set IN_TRAY and destroy the window
//! set_tooltip(app, t)  tray tooltip (bpm or status)

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Manager, WebviewWindowBuilder, Window, WindowEvent};

const TRAY_ID: &str = "main";

static IN_TRAY: AtomicBool = AtomicBool::new(false);

pub fn keep_running() -> bool {
    IN_TRAY.load(Ordering::Relaxed)
}

pub fn setup(app: &App) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let mut tray = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("VRC OSC HRM")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_window(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

pub fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        window.unminimize().ok();
        window.show().ok();
        window.set_focus().ok();
        return;
    }
    let Some(config) = app.config().app.windows.first().cloned() else { return };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match WebviewWindowBuilder::from_config(&app, &config).and_then(|b| b.build()) {
            Ok(window) => {
                IN_TRAY.store(false, Ordering::Relaxed);
                window.set_focus().ok();
            }
            Err(e) => eprintln!("Could not reopen the window: {e}"),
        }
    });
}

pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if let WindowEvent::Resized(_) = event {
        if window.is_minimized().unwrap_or(false) {
            IN_TRAY.store(true, Ordering::Relaxed);
            let window = window.clone();
            tauri::async_runtime::spawn(async move {
                window.destroy().ok();
            });
        }
    }
}

pub fn set_tooltip(app: &AppHandle, text: &str) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        tray.set_tooltip(Some(text)).ok();
    }
}
