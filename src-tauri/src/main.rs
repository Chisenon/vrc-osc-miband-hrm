#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Used by the Bluetooth code added later.
#[allow(dead_code)]
mod crypto;
#[allow(dead_code)]
mod osc;

fn main() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
