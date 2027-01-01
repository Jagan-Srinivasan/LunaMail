//! System tray. Linux uses StatusNotifierItem over D-Bus (works on KDE Plasma,
//! GNOME with the AppIndicator extension, and under Wayland compositors such as
//! Hyprland). Windows uses the native Win32 tray via tray-icon.

use crate::worker::TrayAction;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

/// Live handle to update the tray without restarting it.
pub enum TrayHandle {
    #[cfg(target_os = "linux")]
    Linux(Arc<ksni::blocking::Handle<LinuxTray>>),
    #[cfg(target_os = "windows")]
    Windows(Arc<WindowsTray>),
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    Unsupported(Arc<()>),
}

impl TrayHandle {
    /// Show or hide the tray icon. On Linux this stops the StatusNotifierItem
    /// service for good; spawn a new tray to show it again.
    pub fn set_visible(&self, visible: bool) {
        match self {
            #[cfg(target_os = "linux")]
            TrayHandle::Linux(handle) => {
                if !visible {
                    let _ = handle.shutdown();
                }
            }
            #[cfg(target_os = "windows")]
            TrayHandle::Windows(tray) => {
                let _ = tray.tray.set_visible(visible);
            }
            #[cfg(not(any(target_os = "linux", target_os = "windows")))]
            TrayHandle::Unsupported(_) => {
                let _ = visible;
            }
        }
    }

    pub fn set_state(&self, unread: u32, paused: bool, syncing: bool) {
        match self {
            #[cfg(target_os = "linux")]
            TrayHandle::Linux(handle) => {
                let _ = handle.update(|tray: &mut LinuxTray| {
                    tray.unread = unread;
                    tray.paused = paused;
                    tray.syncing = syncing;
                });
            }
            #[cfg(target_os = "windows")]
            TrayHandle::Windows(tray) => tray.set_state(unread, paused, syncing),
            #[cfg(not(any(target_os = "linux", target_os = "windows")))]
            TrayHandle::Unsupported(_) => {
                let _ = (unread, paused, syncing);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Linux / freedesktop StatusNotifierItem
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
pub struct LinuxTray {
    pub unread: u32,
    pub paused: bool,
    pub syncing: bool,
    actions: UnboundedSender<TrayAction>,
}

#[cfg(target_os = "linux")]
fn icon_pixmaps(unread: u32) -> Vec<ksni::Icon> {
    // Ship every common panel icon size as its own crisp pixmap. Hosts that
    // upscale a single 32px pixmap (for example on HiDPI panels, or before the
    // icon cache is refreshed after the first install) show a blurry icon.
    const SIZES: [u32; 6] = [16, 22, 24, 32, 48, 64];
    let base = image::load_from_memory(include_bytes!("../../../assets/lunamail-256.png"))
        .ok()
        .map(|img| img.to_rgba8());
    let Some(base) = base else {
        return Vec::new();
    };
    SIZES
        .iter()
        .filter_map(|&size| {
            let mut img = image::imageops::resize(
                &base,
                size,
                size,
                image::imageops::FilterType::Lanczos3,
            );
            if unread > 0 {
                // Accent dot in the top-right corner marks unread mail even
                // where the tray only shows an icon. Drawn with anti-aliasing.
                let r = (size as f32 * 0.19).max(2.4);
                let cx = size as f32 - r - 1.0;
                let cy = r + 1.0;
                for y in 0..size {
                    for x in 0..size {
                        let dx = x as f32 + 0.5 - cx;
                        let dy = y as f32 + 0.5 - cy;
                        let dist = (dx * dx + dy * dy).sqrt();
                        let cover = (r - dist + 0.5).clamp(0.0, 1.0);
                        if cover > 0.0 {
                            let px = img.get_pixel_mut(x, y);
                            let a = cover;
                            px.0[0] = (255.0 * a + px.0[0] as f32 * (1.0 - a)) as u8;
                            px.0[1] = (92.0 * a + px.0[1] as f32 * (1.0 - a)) as u8;
                            px.0[2] = (122.0 * a + px.0[2] as f32 * (1.0 - a)) as u8;
                            px.0[3] = (255.0 * a + px.0[3] as f32 * (1.0 - a)) as u8;
                        }
                    }
                }
            }
            // StatusNotifierItem wants ARGB32 in network byte order.
            let data = img
                .pixels()
                .flat_map(|p| [p[3], p[0], p[1], p[2]])
                .collect::<Vec<u8>>();
            Some(ksni::Icon {
                width: size as i32,
                height: size as i32,
                data,
            })
        })
        .collect()
}

#[cfg(target_os = "linux")]
impl ksni::Tray for LinuxTray {
    const MENU_ON_ACTIVATE: bool = false;

    fn id(&self) -> String {
        "lunamail".into()
    }

    fn title(&self) -> String {
        if self.unread > 0 {
            format!("LunaMail — {} unread", self.unread)
        } else {
            "LunaMail".into()
        }
    }

    // Use the embedded StatusNotifierItem pixmap. "lunamail" is not
    // guaranteed to exist in the host's icon theme (especially for cargo
    // installs), and some hosts prefer IconName over IconPixmap.
    fn icon_name(&self) -> String {
        String::new()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        icon_pixmaps(self.unread)
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.title(),
            description: if self.paused {
                "Sync paused".into()
            } else if self.syncing {
                "Checking mail…".into()
            } else {
                "LunaMail is running".into()
            },
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32, _token: Option<String>) {
        let _ = self.actions.send(TrayAction::Open);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        let actions = self.actions.clone();
        let check_actions = self.actions.clone();
        let quit_actions = self.actions.clone();
        let mut items: Vec<ksni::MenuItem<Self>> = vec![
            StandardItem {
                label: "Open LunaMail".into(),
                icon_name: "mail-message-new".into(),
                activate: Box::new(move |_this: &mut Self, _| {
                    let _ = actions.send(TrayAction::Open);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Check Mail".into(),
                icon_name: "mail-send-receive".into(),
                activate: Box::new(move |_this: &mut Self, _| {
                    let _ = check_actions.send(TrayAction::CheckMail);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: if self.paused {
                    "Resume Sync".into()
                } else {
                    "Pause Sync".into()
                },
                icon_name: if self.paused {
                    "media-playback-start".into()
                } else {
                    "media-playback-pause".into()
                },
                activate: Box::new(move |this: &mut Self, _| {
                    this.paused = !this.paused;
                    let _ = this.actions.send(TrayAction::TogglePause);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(move |_this: &mut Self, _| {
                    let _ = quit_actions.send(TrayAction::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ];
        if self.unread > 0 {
            items.insert(
                0,
                StandardItem {
                    label: format!("{} unread", self.unread),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
            items.insert(1, MenuItem::Separator);
        }
        items
    }
}

#[cfg(target_os = "linux")]
pub fn spawn(actions: UnboundedSender<TrayAction>) -> Option<TrayHandle> {
    use ksni::blocking::TrayMethods;
    let tray = LinuxTray {
        unread: 0,
        paused: false,
        syncing: false,
        actions,
    };
    match tray.spawn() {
        Ok(handle) => Some(TrayHandle::Linux(Arc::new(handle))),
        Err(e) => {
            eprintln!("LunaMail: system tray unavailable: {e}");
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Windows native tray
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
pub struct WindowsTray {
    tray: tray_icon::TrayIcon,
    open_item: tray_icon::menu::MenuItem,
    check_item: tray_icon::menu::MenuItem,
    pause_item: tray_icon::menu::MenuItem,
    quit_item: tray_icon::menu::MenuItem,
    state: std::sync::Mutex<(u32, bool, bool)>,
    actions: UnboundedSender<TrayAction>,
}

#[cfg(target_os = "windows")]
impl WindowsTray {
    pub fn set_state(&self, unread: u32, paused: bool, syncing: bool) {
        *self.state.lock().unwrap() = (unread, paused, syncing);
        let label = if paused { "Resume Sync" } else { "Pause Sync" };
        let _ = self.pause_item.set_text(label);
        let _ = self.tray.set_tooltip(Some(if unread > 0 {
            format!("LunaMail — {} unread", unread)
        } else {
            "LunaMail".to_string()
        }));
    }
}

#[cfg(target_os = "windows")]
pub fn spawn(actions: UnboundedSender<TrayAction>) -> Option<TrayHandle> {
    use tray_icon::menu::{Menu, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIconBuilder};

    let menu = Menu::new();
    let open_item = MenuItem::new("Open LunaMail", true, None);
    let check_item = MenuItem::new("Check Mail", true, None);
    let pause_item = MenuItem::new("Pause Sync", true, None);
    let quit_item = MenuItem::new("Quit", true, None);
    let _ = menu.append_items(&[
        &open_item,
        &check_item,
        &pause_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ]);

    // 32px matches the Windows tray icon slot at 100-200% scaling.
    let icon = image::load_from_memory(include_bytes!("../../../assets/lunamail-32.png"))
        .ok()
        .map(|img| {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            Icon::from_rgba(rgba.into_raw(), w, h).ok()
        })
        .flatten();

    let mut builder = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("LunaMail");
    if let Some(icon) = icon {
        builder = builder.with_icon(icon);
    }
    let tray = builder.build().ok()?;
    let tray = Arc::new(WindowsTray {
        tray,
        open_item,
        check_item,
        pause_item,
        quit_item,
        state: std::sync::Mutex::new((0, false, false)),
        actions: actions.clone(),
    });

    // tray-icon delivers menu clicks on the thread that owns the window loop.
    // Poll the menu channel on a helper thread so menu actions work even while
    // the window is minimized.
    let tray_thread = tray.clone();
    std::thread::spawn(move || {
        let open_id = tray_thread.open_item.id().clone();
        let check_id = tray_thread.check_item.id().clone();
        let pause_id = tray_thread.pause_item.id().clone();
        let quit_id = tray_thread.quit_item.id().clone();
        loop {
            if let Ok(event) = tray_icon::menu::MenuEvent::receiver().try_recv() {
                let action = if event.id == open_id {
                    Some(TrayAction::Open)
                } else if event.id == check_id {
                    Some(TrayAction::CheckMail)
                } else if event.id == pause_id {
                    Some(TrayAction::TogglePause)
                } else if event.id == quit_id {
                    Some(TrayAction::Quit)
                } else {
                    None
                };
                if let Some(action) = action {
                    let _ = tray_thread.actions.send(action);
                }
            }
            if let Ok(event) = tray_icon::TrayIconEvent::receiver().try_recv() {
                if let tray_icon::TrayIconEvent::Click {
                    button: tray_icon::MouseButton::Left,
                    button_state: tray_icon::MouseButtonState::Up,
                    ..
                } = event
                {
                    let _ = tray_thread.actions.send(TrayAction::Open);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
    });

    Some(TrayHandle::Windows(tray))
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn spawn(actions: UnboundedSender<TrayAction>) -> Option<TrayHandle> {
    let _ = actions;
    None
}
