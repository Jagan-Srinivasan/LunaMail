//! File drag-and-drop on Wayland, which winit 0.30 does not implement. A second
//! event queue on winit's own connection listens to the data device. On Hyprland
//! only the first data device a client creates receives drag events, so eframe's
//! built-in Wayland clipboard must stay off on Wayland.
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::sync::{Mutex, Once};
use eframe::egui::Context;
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use wayland_client::backend::ObjectId;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{DndAction, WlDataDeviceManager},
    wl_data_offer::{self, WlDataOffer},
    wl_registry,
    wl_seat::WlSeat,
};
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, Proxy, QueueHandle};

const URIS: &str = "text/uri-list";
static DROPPED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static UI: Mutex<Option<Context>> = Mutex::new(None);

pub fn take_dropped() -> Vec<PathBuf> {
    std::mem::take(&mut *DROPPED.lock().unwrap())
}

pub fn attach(cc: &eframe::CreationContext<'_>) {
    *UI.lock().unwrap() = Some(cc.egui_ctx.clone());
    let Ok(RawDisplayHandle::Wayland(h)) = cc.display_handle().map(|h| h.as_raw()) else { return };
    let display = h.display.as_ptr() as usize;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(move || {
            // SAFETY: winit keeps its event loop, and so this display, for the
            // whole process, even between windows.
            let backend = unsafe { wayland_client::backend::Backend::from_foreign_display(display as *mut _) };
            let conn = Connection::from_backend(backend);
            let Ok((globals, mut queue)) = registry_queue_init::<State>(&conn) else { return };
            let qh = queue.handle();
            let Ok(seat) = globals.bind::<WlSeat, _, _>(&qh, 1..=7, ()) else { return };
            let Ok(manager) = globals.bind::<WlDataDeviceManager, _, _>(&qh, 1..=3, ()) else { return };
            let device = manager.get_data_device(&seat, &qh, ());
            let _ = conn.flush();
            let mut state = State {
                offer: None,
                mimes: HashMap::new(),
                _seat: seat,
                _manager: manager,
                _device: device,
            };
            while queue.blocking_dispatch(&mut state).is_ok() {}
        });
    });
}

struct State {
    offer: Option<WlDataOffer>,
    /// MIME types offered for each drag offer, sent before the enter event.
    mimes: HashMap<ObjectId, HashSet<String>>,
    _seat: WlSeat,
    _manager: WlDataDeviceManager,
    _device: WlDataDevice,
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(state: &mut Self, proxy: &WlDataOffer, event: wl_data_offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            state.mimes.entry(proxy.id()).or_default().insert(mime_type);
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(state: &mut Self, _: &WlDataDevice, event: wl_data_device::Event, _: &(), conn: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_data_device::Event::Enter { serial, id, .. } => {
                if let Some(offer) = &id {
                    let has_uris = state
                        .mimes
                        .get(&offer.id())
                        .is_some_and(|m| m.contains(URIS));
                    if has_uris {
                        offer.accept(serial, Some(URIS.into()));
                        offer.set_actions(DndAction::Copy, DndAction::Copy);
                        state.offer = id;
                    } else {
                        state.offer = None;
                    }
                } else {
                    state.offer = None;
                }
            }
            wl_data_device::Event::Leave => {
                if let Some(o) = state.offer.take() {
                    state.mimes.remove(&o.id());
                    o.destroy();
                }
            }
            wl_data_device::Event::Drop => {
                let Some(offer) = state.offer.take() else { return };
                state.mimes.remove(&offer.id());
                let Ok((mut reader, writer)) = std::io::pipe() else { return };
                offer.receive(URIS.into(), writer.as_fd());
                drop(writer);
                let _ = conn.flush();
                let mut text = String::new();
                if reader.read_to_string(&mut text).is_ok() {
                    DROPPED.lock().unwrap().extend(
                        text.lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty() && !l.starts_with('#'))
                            .filter_map(|l| url::Url::parse(l).ok()?.to_file_path().ok()),
                    );
                }
                offer.finish();
                offer.destroy();
                if let Some(ctx) = &*UI.lock().unwrap() {
                    ctx.request_repaint();
                }
            }
            // Clipboard offers belong to the toolkit; release our copy.
            wl_data_device::Event::Selection { id: Some(o) } => o.destroy(),
            wl_data_device::Event::DataOffer { id: o } => {
                state.mimes.entry(o.id()).or_default();
            }
            _ => {}
        }
    }
    event_created_child!(State, WlDataDevice, [wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ())]);
}
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ignore WlDataDeviceManager);
