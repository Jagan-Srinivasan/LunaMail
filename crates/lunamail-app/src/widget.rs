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

/// The account whose inbox the widgets list; chosen in the widget itself.
fn selection_path() -> PathBuf { crate::settings::data_dir().join("widget-account") }

fn selected_account() -> String {
    std::fs::read_to_string(selection_path()).unwrap_or_default().trim().to_string()
}

/// What the widgets show. `badge` is the account chosen in Settings for the
/// unread count (`None`: all); `selected` is the account listed (empty: all).
/// The two are independent. Unknown (removed) accounts fall back to all.
fn inbox_view(db: &Db, badge: Option<&str>, selected: &str) -> serde_json::Value {
    let accounts = db.accounts().unwrap_or_default();
    let known = |id: &str| accounts.iter().any(|a| a.id == id);
    let badge = badge.filter(|id| known(id));
    let selected = if known(selected) { selected } else { "" };
    let mut items = Vec::new();
    let mut list = Vec::new();
    let (mut unread, mut view_unread) = (0, 0);
    let mut unread_account = "";
    for a in &accounts {
        let count = db.unread_inbox_count(&a.id).unwrap_or_default();
        list.push(serde_json::json!({"id": a.id, "email": a.email, "unread": count}));
        if badge.map_or(true, |id| id == a.id) {
            unread += count;
        }
        if badge == Some(a.id.as_str()) {
            unread_account = &a.email;
        }
        if !selected.is_empty() && selected != a.id {
            continue;
        }
        view_unread += count;
        for t in db.list_threads(&a.id, Some("INBOX"), None, 15, 0).unwrap_or_default() {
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
    serde_json::json!({"unread": unread, "unread_account": unread_account, "view_unread": view_unread,
        "accounts": list, "selected_account": selected, "items": items})
}

/// `--widget-json`: newest inbox threads of the selected account, or of all.
pub fn print_json(db: &Db) {
    let settings = crate::settings::Settings::load();
    let mut view = inbox_view(db, settings.widget_unread_account.as_deref(), &selected_account());
    let status: serde_json::Value = std::fs::read_to_string(status_path()).ok()
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| serde_json::json!({"sync_running": false, "sync_error": null}));
    let fresh = status["updated_at"].as_i64().is_some_and(|t| chrono::Utc::now().timestamp() - t < 600);
    view["sync_running"] = (fresh && status["sync_running"].as_bool().unwrap_or(false)).into();
    view["sync_started_at"] = status["sync_started_at"].as_i64().unwrap_or(0).into();
    view["last_sync_completed_at"] = status["last_sync_completed_at"].as_i64().unwrap_or(0).into();
    view["sync_error"] = status["sync_error"].as_str().into();
    println!("{view}");
}

fn enqueue(args: &[String]) -> std::io::Result<()> {
    std::fs::create_dir_all(spool())?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    std::fs::write(spool().join(stamp.to_string()), args.join("\n"))
}

/// `--widget-action NAME [ACCOUNT THREAD]`: queue it, starting the app if needed.
pub fn queue(db: &Db, args: &[String]) -> std::io::Result<()> {
    // Switching the listed account only concerns the widgets: no app needed.
    if args.first().map(String::as_str) == Some("select-account") {
        std::fs::create_dir_all(crate::settings::data_dir())?;
        return std::fs::write(selection_path(), args.get(1).map(String::as_str).unwrap_or_default());
    }
    let clear_unread = args.first().map(String::as_str) == Some("clear-unread");
    if clear_unread {
        // Clear the local cache right away so the widget updates itself and
        // does not need to start the app. A running app still receives the
        // queued command and syncs the change to Gmail.
        let only = args.get(1).map(String::as_str).unwrap_or_default();
        for account in db.accounts().unwrap_or_default() {
            if only.is_empty() || only == account.id {
                let _ = db.mark_inbox_read(&account.id);
            }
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

/// Oldest GNOME Shell supported: the one in Ubuntu 22.04.
const GNOME_OLDEST: u32 = 42;
/// GNOME 45 switched extensions to ES modules.
const GNOME_ESM: u32 = 45;
/// GNOME refuses versions an extension does not list, so list future ones too.
const GNOME_LISTED: u32 = 60;

fn gnome_major() -> Option<u32> {
    let out = std::process::Command::new("gnome-shell").arg("--version").output().ok()?;
    parse_gnome_major(&String::from_utf8_lossy(&out.stdout))
}

fn parse_gnome_major(version: &str) -> Option<u32> {
    version.split_whitespace().last()?.split('.').next()?.parse().ok()
}

/// `metadata.json` and `extension.js` for the installed GNOME Shell. An unknown
/// version is treated as a current one.
fn gnome_files(major: Option<u32>) -> std::io::Result<(String, String)> {
    let modern = include_str!("../widgets/extension.js");
    let legacy = major.is_some_and(|m| m < GNOME_ESM);
    if major.is_some_and(|m| m < GNOME_OLDEST) {
        return Err(std::io::Error::other("the extension needs GNOME 42 or newer"));
    }
    let versions: Vec<String> = if legacy {
        (GNOME_OLDEST..GNOME_ESM).map(|v| v.to_string()).collect()
    } else {
        let newest = major.map_or(GNOME_LISTED, |m| GNOME_LISTED.max(m + 5));
        (GNOME_ESM..=newest).map(|v| v.to_string()).collect()
    };
    let mut metadata: serde_json::Value = serde_json::from_str(include_str!("../widgets/gnome.json"))?;
    metadata["shell-version"] = versions.into();
    let script = if legacy { legacy_script(modern) } else { modern.to_string() };
    Ok((metadata.to_string(), script))
}

/// Rewrites the ES module for GNOME 42-44, which predates `import`. The body of
/// the extension is the same for every version.
fn legacy_script(modern: &str) -> String {
    let body: String = modern
        .lines()
        .filter(|line| !line.starts_with("import "))
        .map(|line| format!("{line}\n"))
        .collect();
    let body = body
        .replace("export default class LunaMail extends Extension {", "class LunaMail {")
        .replace("this.uuid", "'lunamail@lunamail.app'");
    format!(
        "const {{St, Gio, GLib}} = imports.gi;\n\
         const Main = imports.ui.main;\n\
         const PanelMenu = imports.ui.panelMenu;\n\
         const PopupMenu = imports.ui.popupMenu;\n\
         {body}\n\
         function init() {{\n    return new LunaMail();\n}}\n"
    )
}

pub fn install(target: &str) -> std::io::Result<()> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let xdg = |var: &str, def: &str| std::env::var(var).map(PathBuf::from).unwrap_or_else(|_| home.join(def));
    // Linux appends " (deleted)" when the running program was replaced by an update.
    let exe = std::env::current_exe()?.to_string_lossy().trim_end_matches(" (deleted)").replace('\\', "\\\\").replace('"', "\\\"");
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
            let (metadata, script) = gnome_files(gnome_major())?;
            put(dir.clone(), "metadata.json", &metadata)?;
            put(dir, "extension.js", &script)
        }
        _ => {
            let dir = xdg("XDG_DATA_HOME", ".local/share").join("plasma/plasmoids/app.lunamail.widget");
            put(dir.clone(), "metadata.json", include_str!("../widgets/plasma.json"))?;
            put(dir, "contents/ui/main.qml", include_str!("../widgets/plasma.qml"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lunamail_core::{Account, ThreadSummary};

    fn db() -> Db {
        let db = Db::open_in_memory().unwrap();
        for (id, unread) in [("one", 2), ("two", 1)] {
            db.upsert_account(&Account { id: id.into(), email: format!("{id}@example.com"), name: id.into(), picture: None, added_at: 1 }).unwrap();
            for n in 0..unread {
                let thread = ThreadSummary {
                    id: format!("{id}-{n}"), account_id: id.into(), subject: "s".into(), snippet: "s".into(),
                    from_name: "f".into(), from_email: "f@example.com".into(), participants: vec![],
                    date: n, unread: true, starred: false, important: false, has_attachment: false,
                    label_ids: vec!["INBOX".into(), "UNREAD".into()], message_count: 1,
                };
                db.upsert_thread(&thread, &[]).unwrap();
            }
        }
        db
    }

    #[test]
    fn gnome_extension_matches_the_shell_version() {
        assert_eq!(parse_gnome_major("GNOME Shell 42.9\n"), Some(42));
        assert_eq!(parse_gnome_major("GNOME Shell 51.1"), Some(51));
        let (metadata, script) = gnome_files(Some(42)).unwrap();
        assert!(metadata.contains(r#""42","43","44""#) && !metadata.contains(r#""45""#));
        assert!(script.contains("function init()") && !script.contains("\nimport ") && !script.contains("export default"));
        for major in [Some(45), Some(51), Some(72), None] {
            let (metadata, script) = gnome_files(major).unwrap();
            assert!(script.contains("export default class"));
            assert!(metadata.contains(&format!("\"{}\"", major.unwrap_or(GNOME_LISTED))), "{major:?}");
        }
        assert!(gnome_files(Some(41)).is_err());
    }

    #[test]
    fn badge_and_listed_account_are_independent() {
        let db = db();
        let all = inbox_view(&db, None, "");
        assert_eq!((all["unread"].as_u64(), all["items"].as_array().unwrap().len()), (Some(3), 3));
        let listed = inbox_view(&db, None, "two");
        assert_eq!((listed["unread"].as_u64(), listed["view_unread"].as_u64()), (Some(3), Some(1)));
        assert_eq!(listed["items"].as_array().unwrap().len(), 1);
        let badge = inbox_view(&db, Some("one"), "two");
        assert_eq!((badge["unread"].as_u64(), badge["unread_account"].as_str()), (Some(2), Some("one@example.com")));
        let removed = inbox_view(&db, Some("gone"), "gone");
        assert_eq!((removed["unread"].as_u64(), removed["selected_account"].as_str()), (Some(3), Some("")));
    }
}
