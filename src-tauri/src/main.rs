//! main.rs - Tauri app entry point (work in progress).
//!
//! Modules
//!   crypto  ECDH / AES for the band authentication
//!   osc     OSC sender to VRChat
//! Both are unused until the Bluetooth code is added, so dead_code is allowed.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(dead_code)]
mod crypto;
#[allow(dead_code)]
mod osc;

fn main() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
