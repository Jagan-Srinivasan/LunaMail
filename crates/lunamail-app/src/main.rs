#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autostart;
mod avatars;
mod compose;
mod email_render;
mod html_view;
mod icons;
mod notify;
mod settings;
mod theme;
mod tray;
mod widget;
mod worker;

use app::LunaApp;
use eframe::egui;
use lunamail_core::sync::SharedState;
use lunamail_core::Db;
use settings::Settings;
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
        if let Err(e) = widget::queue(&db, &args[i + 1..]) {
            eprintln!("LunaMail: {e}");
        }
        return Ok(());
    }

    // Single instance: hold an OS file lock for the life of the process. The
    // lock is released automatically when the process exits or crashes.
    let _instance_lock = match acquire_instance_lock(&data_dir) {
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
        ..Default::default()
    };

    eframe::run_native(
        "LunaMail",
        options,
        Box::new(move |cc| {
            let app = LunaApp::new(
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
            );
            Ok(Box::new(app))
        }),
    )
}
