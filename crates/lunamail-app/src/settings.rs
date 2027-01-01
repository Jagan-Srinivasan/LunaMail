use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeMode,
    pub accent: [u8; 3],
    pub glass: bool,
    pub notifications: bool,
    pub close_to_tray: bool,
    pub hide_tray: bool,
    pub start_minimized: bool,
    pub autostart: bool,
    pub sync_interval_secs: u64,
    pub show_snippets: bool,
    pub sidebar_collapsed: bool,
    pub reading_pane: bool,
    pub sender_pictures: bool,
    pub skin: Option<String>,
    /// Sender emails hidden from the list ("Block sender").
    pub blocked_senders: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            accent: [11, 87, 208],
            glass: false,
            notifications: true,
            close_to_tray: false,
            hide_tray: false,
            start_minimized: false,
            autostart: false,
            sync_interval_secs: 60,
            show_snippets: true,
            sidebar_collapsed: false,
            reading_pane: true,
            sender_pictures: true,
            skin: None,
            blocked_senders: Vec::new(),
        }
    }
}

pub fn config_dir() -> PathBuf {
    ProjectDirs::from("", "", "lunamail")
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".lunamail"))
}

pub fn data_dir() -> PathBuf {
    ProjectDirs::from("", "", "lunamail")
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".lunamail-data"))
}

impl Settings {
    pub fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    pub fn load() -> Self {
        let mut settings: Self = std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|contents| serde_json::from_str(&contents).ok())
            .unwrap_or_default();
        // Keep persisted values within the range exposed by the UI/worker.
        settings.sync_interval_secs = settings.sync_interval_secs.clamp(15, 600);
        settings
    }

    pub fn save(&self) {
        let path = Self::path();
        let Some(parent) = path.parent() else { return };
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            // Replace atomically so an interrupted write cannot corrupt settings.json.
            let temporary = path.with_extension("json.tmp");
            if std::fs::write(&temporary, json).is_ok() {
                #[cfg(windows)]
                if path.exists() {
                    let _ = std::fs::remove_file(&path);
                }
                let _ = std::fs::rename(temporary, path);
            }
        }
    }
}
