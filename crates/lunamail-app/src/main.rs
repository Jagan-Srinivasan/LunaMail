#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod attachment_cards;
mod autostart;
mod avatars;
mod compose;
mod email_render;
mod html_view;
mod icons;
mod notify;
mod settings;
mod theme;
mod thumbnail;
mod tray;
#[cfg(target_os = "linux")]
mod wl_dnd;
mod widget;
mod worker;

use app::LunaApp;
use eframe::egui;
use lunamail_core::sync::SharedState;
use lunamail_core::Db;
use settings::Settings;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use tokio::sync::mpsc::unbounded_channel;
use worker::TrayAction;

fn load_icon() -> egui::IconData {
    let bytes = include_bytes!("../../../assets/lunamail-256.png");
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            let (width, height) = rgba.dimensions();
            egui::IconData {
                rgba: rgba.into_raw(),
                width,
                height,
            }
        }
        Err(_) => egui::IconData {
            rgba: vec![120, 130, 255, 255],
            width: 1,
            height: 1,
        },
    }
}

fn acquire_instance_lock(dir: &std::path::Path) -> Option<std::fs::File> {
    let path = dir.join("lunamail.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
        .ok()?;
    match file.try_lock() {
        Ok(()) => Some(file),
        Err(_) => None,
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mut start_hidden = args.iter().any(|a| a == "--hidden" || a == "--minimized");
    let screenshot_path = args
        .windows(2)
        .find(|w| w[0] == "--screenshot")
        .map(|w| std::path::PathBuf::from(&w[1]));

    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("LunaMail {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "LunaMail {}\n\nUsage: lunamail [--hidden] [--version] [--help]\n\n  --hidden   Start minimized to the system tray\n  --screenshot <path>   Render a frame, save it as PNG and exit (development check)\n",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }

    // Attachment previews are parsed in this throwaway process (see `thumbnail`).
    if let Some(i) = args.iter().position(|a| a == "--thumbnail") {
        let arg = |n: usize| args.get(i + n).map(String::as_str).unwrap_or_default();
        std::process::exit(if thumbnail::child(arg(1), arg(2)) { 0 } else { 1 });
    }

    let data_dir = settings::data_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    let db_path = data_dir.join("lunamail.db");
    let db = Db::open(&db_path).unwrap_or_else(|e| {
        eprintln!("LunaMail: cannot open the local database at {}: {e}", db_path.display());
        std::process::exit(1);
    });
    if args.iter().any(|a| a == "--widget-json") {
        widget::print_json(&db);
        return Ok(());
    }
    if let Some(i) = args.iter().position(|a| a == "--widget-action") {
        // "Check mail" with no app running: sync right here, without opening it.
        // Holding the instance lock also stops two checks from overlapping.
        if args.get(i + 1).is_some_and(|a| a == "sync") {
            if let Some(_lock) = acquire_instance_lock(&data_dir) {
                let marker = data_dir.join("widget-checking");
                let _ = std::fs::write(&marker, "");
                check_mail(db);
                let _ = std::fs::remove_file(&marker);
                return Ok(());
            }
        }
        if let Err(e) = widget::queue(&db, &args[i + 1..]) {
            eprintln!("LunaMail: {e}");
        }
        return Ok(());
    }

    // Single instance: hold an OS file lock for the life of the process. The
    // lock is released automatically when the process exits or crashes.
    let marker = data_dir.join("widget-checking");
    let mut lock = acquire_instance_lock(&data_dir);
    // A widget check holds the lock briefly: wait for it (at most 30 s).
    for _ in 0..150 {
        if lock.is_some() || !marker.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        lock = acquire_instance_lock(&data_dir);
    }
    let _instance_lock = match lock {
        Some(lock) => lock,
        None => {
            // Another LunaMail is running. Ask it to show its window unless this
            // launch asked to stay hidden (e.g. autostart or widget helper).
            if !args.iter().any(|a| a == "--hidden" || a == "--minimized") {
                let _ = widget::request_show();
            }
            return Ok(());
        }
    };

    let state = SharedState::new(db);
    let settings = Settings::load();
    start_hidden |= settings.start_minimized;

    // Multi-threaded Tokio runtime for networking, token refresh and sync.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("lunamail-net")
        .enable_all()
        .build()
        .expect("Tokio runtime");
    let _guard = runtime.enter();

    // System tray and its action channel (menu clicks, notification clicks).
    let (tray_tx, tray_rx) = unbounded_channel::<TrayAction>();
    let tray_handle = if settings.hide_tray {
        None
    } else {
        tray::spawn(tray_tx.clone())
    };

    let worker = worker::spawn(state.clone(), settings.sync_interval_secs, settings.cache_days);
    let tray_tx_for_app = tray_tx.clone();

    let icon = Arc::new(load_icon());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LunaMail")
            .with_app_id("lunamail")
            .with_inner_size([1360.0, 880.0])
            .with_min_inner_size([760.0, 520.0])
            .with_icon((*icon).clone()),
        centered: true,
        // Copy/cut/paste are handled by our own arboard worker. This also keeps
        // egui-winit from creating a second Wayland data device that would take
        // file-drop events on Hyprland.
        clipboard_shortcuts: false,
        ..Default::default()
    };

    // Closing to tray destroys the window (Wayland cannot hide one) and this
    // loop opens a new one later. The app itself, and its state, live on.
    let shared: Rc<RefCell<Option<LunaApp>>> = Rc::default();
    let slot = shared.clone();
    let first = options.clone();
    eframe::run_native(
        "LunaMail",
        first,
        Box::new(move |cc| {
            *slot.borrow_mut() = Some(LunaApp::new(
                cc,
                state,
                settings,
                worker.tx,
                worker.events,
                tray_handle,
                tray_tx_for_app,
                tray_rx,
                start_hidden,
                screenshot_path,
            ));
            #[cfg(target_os = "linux")]
            wl_dnd::attach(cc);
            Ok(Box::new(Shell(slot)))
        }),
    )?;
    loop {
        // A window that closed for any reason but "to tray" ends the app.
        if !shared.borrow().as_ref().is_some_and(|a| a.is_hidden() && !a.is_quitting()) {
            return Ok(());
        }
        // No window: keep processing mail, notifications and tray actions.
        let idle = egui::Context::default();
        loop {
            let mut guard = shared.borrow_mut();
            let Some(app) = guard.as_mut() else { return Ok(()) };
            if !app.is_hidden() {
                break;
            }
            app.tick(&idle);
            if app.is_quitting() {
                return Ok(());
            }
            drop(guard);
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        let slot = shared.clone();
        eframe::run_native(
            "LunaMail",
            options.clone(),
            Box::new(move |cc| {
                if let Some(app) = slot.borrow_mut().as_mut() {
                    app.attach(cc);
                }
                #[cfg(target_os = "linux")]
                wl_dnd::attach(cc);
                Ok(Box::new(Shell(slot)))
            }),
        )?;
    }
}

struct Shell(Rc<RefCell<Option<LunaApp>>>);

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if let Some(app) = self.0.borrow_mut().as_mut() {
            eframe::App::ui(app, ui, frame);
        }
    }
}

fn check_mail(db: Db) {
    let settings = Settings::load();
    let cache_days = settings.cache_days;
    let state = SharedState::new(db);
    let Ok(runtime) = tokio::runtime::Runtime::new() else { return };
    widget::set_sync_status(true, None);
    let mut error = None;
    let mut new_mail = Vec::new();
    runtime.block_on(async {
        for account in state.db.accounts().unwrap_or_default() {
            match lunamail_core::sync::sync_account(&state, &account, cache_days, |_| {}).await {
                Ok(report) => new_mail.extend(report.new_mail),
                Err(e) => error = Some(e),
            }
        }
    });
    widget::set_sync_status(false, error.as_deref());
    if settings.notifications && !new_mail.is_empty() {
        let (tx, _rx) = unbounded_channel::<TrayAction>();
        for n in &new_mail {
            notify::notify_mail(&n.account_id, &n.thread_id, &n.from, &n.subject, &n.snippet, tx.clone());
        }
        // Give the notification threads time to deliver before exiting.
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}
