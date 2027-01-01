//! Sender pictures: the account's own photo, or the logo of the sender's domain.
use eframe::egui::{self, Align2, Color32, FontId, Painter, Pos2, Rect, TextureHandle, Vec2};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};

const PERSONAL: [&str; 8] = ["gmail.com", "googlemail.com", "outlook.com", "hotmail.com",
    "yahoo.com", "icloud.com", "live.com", "proton.me"];

pub struct AvatarStore {
    items: HashMap<String, Option<TextureHandle>>,
    tx: Sender<(String, egui::ColorImage)>,
    rx: Receiver<(String, egui::ColorImage)>,
}

fn circle(bytes: &[u8]) -> Option<egui::ColorImage> {
    let img = image::load_from_memory(bytes).ok()?;
    // Tiny results are placeholders; initials look better.
    if img.width() < 24 {
        return None;
    }
    let mut rgba = img.resize_exact(96, 96, image::imageops::FilterType::Lanczos3).to_rgba8();
    for (x, y, px) in rgba.enumerate_pixels_mut() {
        let d = ((x as f32 - 47.5).powi(2) + (y as f32 - 47.5).powi(2)).sqrt();
        px[3] = (px[3] as f32 * (48.0 - d).clamp(0.0, 1.0)) as u8;
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([96, 96], rgba.as_raw()))
}

impl AvatarStore {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self { items: HashMap::new(), tx, rx }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, painter: &Painter, center: Pos2, radius: f32, email: &str,
        picture: Option<&str>, initials: &str, fallback: Color32, remote: bool) {
        let ctx = painter.ctx().clone();
        while let Ok((url, img)) = self.rx.try_recv() {
            let tex = ctx.load_texture(url.clone(), img, egui::TextureOptions::LINEAR
                .with_mipmap_mode(Some(egui::TextureFilter::Linear)));
            self.items.insert(url, Some(tex));
        }
        let url = picture.map(str::to_string).or_else(|| {
            let domain = email.rsplit_once('@')?.1.to_ascii_lowercase();
            (!PERSONAL.contains(&domain.as_str()))
                .then(|| format!("https://www.google.com/s2/favicons?sz=64&domain={domain}"))
        });
        if let Some(url) = url.filter(|_| remote) {
            match self.items.get(&url) {
                Some(Some(tex)) => {
                    let rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
                    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    // White backing for logos only; behind a photo it leaves a pale rim.
                    if picture.is_none() {
                        painter.circle_filled(center, radius - 0.5, Color32::WHITE);
                    }
                    painter.image(tex.id(), rect, uv, Color32::WHITE);
                    return;
                }
                Some(None) => {}
                None => {
                    self.items.insert(url.clone(), None);
                    let (tx, ctx) = (self.tx.clone(), ctx.clone());
                    std::thread::spawn(move || {
                        if let Some(img) = crate::html_view::fetch_image(&url).ok().and_then(|b| circle(&b)) {
                            let _ = tx.send((url, img));
                            ctx.request_repaint();
                        }
                    });
                }
            }
        }
        painter.circle_filled(center, radius, fallback);
        painter.text(center, Align2::CENTER_CENTER, initials, FontId::proportional(radius * 0.72), Color32::WHITE);
    }
}
