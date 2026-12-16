//! settings.rs - user settings, saved as JSON in the app config folder
//! (%APPDATA%\com.vrc-osc-miband-hrm.app\settings.json on Windows).
//!
//! Settings
//!   auth_key          32 hex chars (stored in plain text)
//!   legacy_auth       Mi Band 4/5 style authentication
//!   chatbox_enabled   also send to the VRChat chatbox
//!   chatbox_template  {HR} is replaced by the bpm
//!   osc_port          VRChat OSC port (default 9000)
//!   auto_connect      connect to last_device on startup (default on)
//!   last_device       id (address) of the last band that reached measuring;
//!                     set by the app, not by the UI
//!
//! Functions
//!   path(dir)     settings.json in dir
//!   load(dir)     defaults when the file is missing or broken
//!   save(dir, s)  writes a .tmp file, then renames it over the old one

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub auth_key: String,
    pub legacy_auth: bool,
    pub chatbox_enabled: bool,
    pub chatbox_template: String,
    pub osc_port: u16,
    pub auto_connect: bool,
    pub last_device: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            auth_key: String::new(),
            legacy_auth: false,
            chatbox_enabled: false,
            chatbox_template: "❤{HR} bpm".into(),
            osc_port: crate::osc::VRCHAT_OSC_PORT,
            auto_connect: true,
            last_device: None,
        }
    }
}

pub fn path(config_dir: &Path) -> PathBuf {
    config_dir.join("settings.json")
}

pub fn load(config_dir: &Path) -> Settings {
    std::fs::read_to_string(path(config_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(config_dir: &Path, settings: &Settings) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let tmp = config_dir.join("settings.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(settings).expect("settings serialize"))?;
    std::fs::rename(tmp, path(config_dir))
}

#[cfg(test)]
mod tests {
    use super::Settings;

    #[test]
    fn old_settings_file_gets_new_defaults() {
        let s: Settings = serde_json::from_str(r#"{"authKey":"abc","oscPort":9001}"#).unwrap();
        assert_eq!(s.auth_key, "abc");
        assert_eq!(s.osc_port, 9001);
        assert!(s.auto_connect);
        assert_eq!(s.last_device, None);
    }
}
