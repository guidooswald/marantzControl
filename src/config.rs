use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::protocol::InputCodeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemeKind {
    #[default]
    Graphite,
    Silver,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub recent_hosts: Vec<String>,
    pub auto_reconnect: bool,
    pub theme: ThemeKind,
    pub volume_soft_limit: u8,
    pub favorite_labels: BTreeMap<u8, String>,
    pub input_overrides: InputCodeMap,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 23,
            recent_hosts: Vec::new(),
            auto_reconnect: true,
            theme: ThemeKind::Graphite,
            volume_soft_limit: 50,
            favorite_labels: BTreeMap::new(),
            input_overrides: InputCodeMap::default(),
        }
    }
}

impl AppConfig {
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

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(&path)
            && let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw)
        {
            return cfg;
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(&path, json);
        }
    }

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
