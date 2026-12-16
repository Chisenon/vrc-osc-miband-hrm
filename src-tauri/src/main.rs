//! main.rs - Tauri app entry point (work in progress).
//!
//! Modules
//!   crypto  ECDH / AES for the band authentication
//!   miband  Mi Band 4/5/6 authentication and heart rate protocol
//!   osc     OSC sender to VRChat
//! All are unused until the Bluetooth code is added, so dead_code is allowed.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(dead_code)]
mod crypto;
#[allow(dead_code)]
mod miband;
#[allow(dead_code)]
mod osc;

fn main() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
