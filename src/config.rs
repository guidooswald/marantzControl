//! Persistent user preferences with automatic portable-mode detection.
//!
//! Preferences are loaded from `marantz-cr510.json` next to the executable if that file exists
//! (USB/portable mode), or otherwise from `%APPDATA%\MarantzCR510\config.json`.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::protocol::InputCodeMap;

/// Selectable hardware front-panel finish applied to both the egui canvas and Win32 titlebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemeKind {
    /// Dark anodized brushed aluminum finish (`#161513`) with champagne brass highlights.
    #[default]
    Graphite,
    /// Warm brushed silver aluminum finish (`#E7E3DB`) with bronze accents.
    Silver,
}

/// Default background HTTP OSD polling interval (seconds) while focused on a network source.
pub const DEFAULT_OSD_POLL_SECS: u64 = 15;

/// User configuration persisted locally as formatted JSON.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Last entered receiver IPv4 address or LAN hostname (not auto-dialed on launch).
    pub host: String,
    /// Telnet control port on the receiver (standard Marantz port is `23`).
    pub port: u16,
    /// MRU list of previously connected receiver hosts (capped at 6 entries).
    pub recent_hosts: Vec<String>,
    /// Active hardware chassis finish (`Graphite` or `Silver`).
    pub theme: ThemeKind,
    /// Visual safety marker on the master rotary volume ring (`10..=60`).
    pub volume_soft_limit: u8,
    /// Background HTTP OSD refresh interval in seconds (`0` = manual + post-command only).
    pub osd_poll_secs: u64,
    /// Optional user-defined display labels overriding unit Favorite slots `1..=50`.
    pub favorite_labels: BTreeMap<u8, String>,
    /// Customizable `SI...` input source wire codes for firmware alias differences.
    pub input_overrides: InputCodeMap,
    /// User-bookmarked web radio stations saved from the in-app Radio Browser.
    pub web_radio_bookmarks: Vec<crate::radio_browser::SavedWebStation>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 23,
            recent_hosts: Vec::new(),
            theme: ThemeKind::Graphite,
            volume_soft_limit: 50,
            osd_poll_secs: DEFAULT_OSD_POLL_SECS,
            favorite_labels: BTreeMap::new(),
            input_overrides: InputCodeMap::default(),
            web_radio_bookmarks: Vec::new(),
        }
    }
}

impl AppConfig {
    /// Resolves the active configuration path (portable sidecar JSON if present, else `%APPDATA%`).
    pub fn config_path() -> PathBuf {
        if let Ok(exe_path) = env::current_exe()
            && let Some(dir) = exe_path.parent()
        {
            let portable = dir.join("marantz-cr510.json");
            if portable.exists() {
                return portable;
            }
        }
        if let Ok(appdata) = env::var("APPDATA") {
            return PathBuf::from(appdata)
                .join("MarantzCR510")
                .join("config.json");
        }
        PathBuf::from("marantz-cr510.json")
    }

    /// Loads configuration from disk, falling back to safe defaults on missing or invalid JSON.
    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(&path)
            && let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw)
        {
            return cfg;
        }
        Self::default()
    }

    /// Persists the current configuration atomically enough for desktop preferences.
    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(&path, json);
        }
    }

    /// Prepends a unique host to the MRU dropdown list, keeping the 6 most recent targets.
    pub fn push_recent_host(&mut self, host: &str) {
        let h = host.trim().to_string();
        if h.is_empty() {
            return;
        }
        self.recent_hosts.retain(|x| x != &h);
        self.recent_hosts.insert(0, h);
        self.recent_hosts.truncate(6);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osd_poll_secs_defaults_to_15() {
        assert_eq!(AppConfig::default().osd_poll_secs, 15);
        let parsed: AppConfig = serde_json::from_str("{}").expect("deserialize empty json");
        assert_eq!(parsed.osd_poll_secs, 15);
    }
}
