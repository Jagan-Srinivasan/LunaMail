use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

/// Default pixels moved by one mouse-wheel line.
pub const DEFAULT_WHEEL_SCROLL_SPEED: f32 = 400.0;
/// Default movement multiplier for trackpad and momentum scrolling.
pub const DEFAULT_TRACKPAD_SCROLL_SPEED: f32 = 4.0;
/// Allowed range for the mouse-wheel speed setting.
pub const WHEEL_SCROLL_RANGE: std::ops::RangeInclusive<f32> = 170.0..=800.0;
/// Allowed range for the trackpad speed setting.
pub const TRACKPAD_SCROLL_RANGE: std::ops::RangeInclusive<f32> = 0.1..=8.0;
/// Choices for how long old mail stays in the local cache, in days.
pub const CACHE_DAY_OPTIONS: [(u32, &str); 7] = [
    (7, "Last 7 days"),
    (14, "Last 14 days"),
    (30, "Last 30 days"),
    (90, "Last 3 months"),
    (180, "Last 6 months"),
    (270, "Last 9 months"),
    (365, "Last year"),
];
/// Sizes offered by the mail zoom buttons.
pub const MAIL_ZOOM_STEPS: [f32; 12] = [0.5, 0.67, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

/// The next zoom step above (`up`) or below the current one.
pub fn step_zoom(current: f32, up: bool) -> f32 {
    let next = if up {
        MAIL_ZOOM_STEPS.iter().find(|z| **z > current + 0.001)
    } else {
        MAIL_ZOOM_STEPS.iter().rev().find(|z| **z < current - 0.001)
    };
    next.copied().unwrap_or(current)
}

/// Default cache period: 30 days.
pub const DEFAULT_CACHE_DAYS: u32 = 30;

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
    pub sidebar_more: bool,
    pub reading_pane: bool,
    pub sender_pictures: bool,
    /// Pixels moved by one mouse-wheel line.
    pub wheel_scroll_speed: f32,
    /// Movement multiplier for trackpad and momentum scrolling.
    pub trackpad_scroll_speed: f32,
    /// Keep mail newer than this many days in the local cache.
    pub cache_days: u32,
    pub skin: Option<String>,
    /// Sender emails hidden from the list ("Block sender").
    pub blocked_senders: Vec<String>,
    /// Size of message bodies in the reader. The rest of the app is unaffected.
    pub mail_zoom: f32,
    /// Account whose unread count the desktop widgets show. `None` means all.
    pub widget_unread_account: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            accent: [11, 87, 208],
            glass: false,
            notifications: true,
            close_to_tray: true,
            hide_tray: false,
            start_minimized: false,
            autostart: false,
            sync_interval_secs: 60,
            show_snippets: true,
            sidebar_collapsed: false,
            sidebar_more: false,
            reading_pane: true,
            sender_pictures: true,
            wheel_scroll_speed: DEFAULT_WHEEL_SCROLL_SPEED,
            trackpad_scroll_speed: DEFAULT_TRACKPAD_SCROLL_SPEED,
            cache_days: DEFAULT_CACHE_DAYS,
            skin: None,
            blocked_senders: Vec::new(),
            mail_zoom: 1.0,
            widget_unread_account: None,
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

/// Size in bytes of one file, or 0 if it is missing.
fn file_bytes(path: &std::path::Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Total size in bytes of all files under a folder.
pub fn dir_bytes(path: &std::path::Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries.flatten().map(|entry| {
        let p = entry.path();
        if p.is_dir() {
            dir_bytes(&p)
        } else {
            file_bytes(&p)
        }
    }).sum()
}

/// Bytes used by the cached mail database, including its write-ahead log.
pub fn cache_bytes() -> u64 {
    let db = data_dir().join("lunamail.db");
    file_bytes(&db)
        + file_bytes(&data_dir().join("lunamail.db-wal"))
        + file_bytes(&data_dir().join("lunamail.db-shm"))
}

/// Bytes used by all LunaMail local data and config files.
pub fn local_bytes() -> u64 {
    dir_bytes(&data_dir()) + dir_bytes(&config_dir())
}

/// Human-readable size, for example "12.4 MB".
pub fn human_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.1} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.2} GB", b / (KB * KB * KB))
    }
}

/// Delete the settings file and widget helper files. The database is not
/// touched here; callers clear it through `Db`.
pub fn remove_local_files() {
    let _ = std::fs::remove_file(Settings::path());
    let _ = std::fs::remove_file(Settings::path().with_extension("json.tmp"));
    if let Ok(entries) = std::fs::read_dir(data_dir()) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("widget-") {
                let p = entry.path();
                if p.is_dir() {
                    let _ = std::fs::remove_dir_all(&p);
                } else {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    }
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
        if !CACHE_DAY_OPTIONS.iter().any(|(days, _)| *days == settings.cache_days) {
            settings.cache_days = DEFAULT_CACHE_DAYS;
        }
        settings.mail_zoom = if settings.mail_zoom.is_finite() {
            settings.mail_zoom.clamp(MAIL_ZOOM_STEPS[0], MAIL_ZOOM_STEPS[MAIL_ZOOM_STEPS.len() - 1])
        } else {
            1.0
        };
        settings.wheel_scroll_speed = if settings.wheel_scroll_speed.is_finite() {
            settings
                .wheel_scroll_speed
                .clamp(*WHEEL_SCROLL_RANGE.start(), *WHEEL_SCROLL_RANGE.end())
        } else {
            DEFAULT_WHEEL_SCROLL_SPEED
        };
        settings.trackpad_scroll_speed = if settings.trackpad_scroll_speed.is_finite() {
            settings
                .trackpad_scroll_speed
                .clamp(*TRACKPAD_SCROLL_RANGE.start(), *TRACKPAD_SCROLL_RANGE.end())
        } else {
            DEFAULT_TRACKPAD_SCROLL_SPEED
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_steps_stop_at_the_ends() {
        assert_eq!(step_zoom(1.0, true), 1.1);
        assert_eq!(step_zoom(1.0, false), 0.9);
        assert_eq!(step_zoom(3.0, true), 3.0);
        assert_eq!(step_zoom(0.5, false), 0.5);
    }
}
