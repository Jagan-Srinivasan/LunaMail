//! Bridge between the desktop widgets and the app, plus the widget installer.
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use lunamail_core::Db;

fn spool() -> PathBuf { crate::settings::data_dir().join("widget-cmd") }
fn alive() -> PathBuf { crate::settings::data_dir().join("widget-alive") }
fn status_path() -> PathBuf { crate::settings::data_dir().join("widget-sync-status.json") }

/// Persist sync state for short-lived desktop widget processes.
pub fn set_sync_status(running: bool, error: Option<&str>) {
    let now = chrono::Utc::now().timestamp();
    let previous: serde_json::Value = std::fs::read_to_string(status_path()).ok()
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(serde_json::Value::Null);
    let value = serde_json::json!({
        "sync_running": running,
        "sync_started_at": if running { now } else { previous["sync_started_at"].as_i64().unwrap_or(0) },
        "last_sync_completed_at": if running { previous["last_sync_completed_at"].as_i64().unwrap_or(0) } else if error.is_none() { now } else { previous["last_sync_completed_at"].as_i64().unwrap_or(0) },
        "sync_error": error,
        "updated_at": now
    });
    let path = status_path();
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new(".")));
    let _ = std::fs::write(path, value.to_string());
}
fn age(p: &std::path::Path) -> Option<Duration> { p.metadata().ok()?.modified().ok()?.elapsed().ok() }

/// `--widget-json`: newest inbox threads of all accounts.
pub fn print_json(db: &Db) {
    let mut items = Vec::new();
    let mut unread = 0;
    for a in db.accounts().unwrap_or_default() {
        let threads = db.list_threads(&a.id, Some("INBOX"), None, 2000, 0).unwrap_or_default();
        unread += threads.iter().filter(|t| t.unread).count();
        for t in threads.into_iter().take(10) {
            let body: String = db.thread_detail(&a.id, &t.id).ok().flatten()
                .and_then(|d| d.messages.last().map(|m| m.body_text.chars().take(600).collect()))
                .filter(|b: &String| !b.trim().is_empty())
                .unwrap_or_else(|| t.snippet.clone());
            let domain = t.from_email.rsplit_once('@').map(|(_, d)| d.to_ascii_lowercase());
            let avatar_url = domain.as_deref().filter(|d| !matches!(*d,
                "gmail.com" | "googlemail.com" | "outlook.com" | "hotmail.com" |
                "yahoo.com" | "icloud.com" | "live.com" | "proton.me"))
                .map(|d| format!("https://www.google.com/s2/favicons?sz=96&domain={d}"));
            items.push(serde_json::json!({"account": a.id, "id": t.id, "from": t.sender_display(),
                "from_email": t.from_email, "initials": t.initials(), "avatar_url": avatar_url,
                "subject": t.subject, "body": body, "date": t.date, "unread": t.unread,
                "starred": t.starred, "has_attachment": t.has_attachment}));
        }
    }
    items.sort_by_key(|i| std::cmp::Reverse(i["date"].as_i64()));
    items.truncate(15);
    let status: serde_json::Value = std::fs::read_to_string(status_path()).ok()
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| serde_json::json!({"sync_running": false, "sync_error": null}));
    let fresh = status["updated_at"].as_i64().is_some_and(|t| chrono::Utc::now().timestamp() - t < 600);
    println!("{}", serde_json::json!({"unread": unread, "items": items,
        "sync_running": fresh && status["sync_running"].as_bool().unwrap_or(false),
        "sync_started_at": status["sync_started_at"].as_i64().unwrap_or(0),
        "last_sync_completed_at": status["last_sync_completed_at"].as_i64().unwrap_or(0),
        "sync_error": status["sync_error"].as_str()}));
}

fn enqueue(args: &[String]) -> std::io::Result<()> {
    std::fs::create_dir_all(spool())?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    std::fs::write(spool().join(stamp.to_string()), args.join("\n"))
}

/// `--widget-action NAME [ACCOUNT THREAD]`: queue it, starting the app if needed.
pub fn queue(db: &Db, args: &[String]) -> std::io::Result<()> {
    let clear_unread = args.first().map(String::as_str) == Some("clear-unread");
    if clear_unread {
        // Clear the local cache right away so the widget updates itself and
        // does not need to start the app. A running app still receives the
        // queued command and syncs the change to Gmail.
        for account in db.accounts().unwrap_or_default() {
            let _ = db.mark_inbox_read(&account.id);
        }
    }
    enqueue(args)?;
    if !clear_unread && age(&alive()).map_or(true, |a| a > Duration::from_secs(5)) {
        std::process::Command::new(std::env::current_exe()?).arg("--hidden").spawn()?;
    }
    Ok(())
}

/// Ask a running LunaMail instance to show its window (single-instance handoff).
pub fn request_show() -> std::io::Result<()> {
    enqueue(&["show".to_string()])
}

/// Called by the running app: heartbeat, then take the queued actions.
pub fn take() -> Vec<Vec<String>> {
    let _ = std::fs::write(alive(), "");
    let mut files: Vec<PathBuf> = std::fs::read_dir(spool()).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.sort();
    files.into_iter().filter_map(|f| {
        let fresh = age(&f).map_or(true, |a| a < Duration::from_secs(60));
        let text = std::fs::read_to_string(&f).ok();
        let _ = std::fs::remove_file(&f);
        text.filter(|_| fresh).map(|t| t.lines().map(str::to_string).collect())
    }).collect()
}

pub fn install(target: &str) -> std::io::Result<()> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let xdg = |var: &str, def: &str| std::env::var(var).map(PathBuf::from).unwrap_or_else(|_| home.join(def));
    let exe = std::env::current_exe()?.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
    let put = |dir: PathBuf, name: &str, text: &str| -> std::io::Result<()> {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap_or(&dir))?;
        std::fs::write(path, text.replace("@BIN@", &exe))
    };
    match target {
        "dms" => {
            let root = xdg("XDG_CONFIG_HOME", ".config").join("DankMaterialShell/plugins");
            let bar = root.join("lunamailBar");
            put(bar.clone(), "plugin.json", include_str!("../widgets/dms-bar.json"))?;
            put(bar.clone(), "Bar.qml", include_str!("../widgets/Bar.qml"))?;
            put(bar, "MailList.qml", include_str!("../widgets/MailList.qml"))?;
            let desk = root.join("lunamailDesktop");
            put(desk.clone(), "plugin.json", include_str!("../widgets/dms-desktop.json"))?;
            put(desk.clone(), "Desktop.qml", include_str!("../widgets/Desktop.qml"))?;
            put(desk, "MailList.qml", include_str!("../widgets/MailList.qml"))
        }
        "gnome" => {
            let dir = xdg("XDG_DATA_HOME", ".local/share").join("gnome-shell/extensions/lunamail@lunamail.app");
            put(dir.clone(), "metadata.json", include_str!("../widgets/gnome.json"))?;
            put(dir, "extension.js", include_str!("../widgets/extension.js"))
        }
        _ => {
            let dir = xdg("XDG_DATA_HOME", ".local/share").join("plasma/plasmoids/app.lunamail.widget");
            put(dir.clone(), "metadata.json", include_str!("../widgets/plasma.json"))?;
            put(dir, "contents/ui/main.qml", include_str!("../widgets/plasma.qml"))
        }
    }
}
