//! Gmail-style attachment cards in the reader: a preview on top, then the file
//! name, size and actions.

use crate::theme::{self, Palette};
use crate::thumbnail::{Kind, Preview, GRID_COLS, MAX_BYTES};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};
use lunamail_core::AttachmentMeta;
use std::collections::HashMap;

const CARD_W: f32 = 200.0;
const PREVIEW_H: f32 = 128.0;
pub const GAP: f32 = 10.0;

/// How many cards fit side by side (each has a 1pt border on both sides).
pub fn per_row(width: f32) -> usize {
    (((width + GAP) / (CARD_W + 2.0 + GAP)).floor() as usize).max(1)
}

enum Thumb {
    Loading,
    Failed,
    Picture(egui::TextureHandle),
    Other(Preview),
}

/// Previews of the attachments seen so far. Held in memory only.
#[derive(Default)]
pub struct ThumbStore {
    thumbs: HashMap<String, Thumb>,
}

impl ThumbStore {
    pub fn finish(&mut self, ctx: &egui::Context, key: String, preview: Option<Preview>) {
        let thumb = match preview {
            Some(p @ Preview::Picture(_)) => p
                .png()
                .and_then(|png| image::load_from_memory(&png).ok())
                .map(|img| {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let color = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
                    Thumb::Picture(ctx.load_texture(format!("thumb-{key}"), color, egui::TextureOptions::LINEAR))
                })
                .unwrap_or(Thumb::Failed),
            Some(other) => Thumb::Other(other),
            None => Thumb::Failed,
        };
        self.thumbs.insert(key, thumb);
    }

    /// Lets failed previews (for example while offline) be tried again.
    pub fn retry_failed(&mut self) {
        self.thumbs.retain(|_, t| !matches!(t, Thumb::Failed));
    }
}

/// What the user or the card asks the app to do.
pub enum CardEvent {
    Open,
    Save,
    /// The card is on screen and has no preview yet.
    Load { key: String, kind: Kind },
}

fn badge(filename: &str, kind: Option<Kind>) -> (String, Color32) {
    let ext = filename.rsplit_once('.').map(|(_, e)| e.to_ascii_uppercase()).unwrap_or_default();
    let ext: String = if ext.is_empty() { "FILE".into() } else { ext.chars().take(4).collect() };
    let color = match kind {
        Some(Kind::Pdf) => Color32::from_rgb(217, 48, 37),
        Some(Kind::Sheet) => Color32::from_rgb(24, 128, 56),
        Some(Kind::Doc) => Color32::from_rgb(26, 115, 232),
        Some(Kind::Image) => Color32::from_rgb(147, 52, 230),
        None => Color32::from_rgb(95, 99, 104),
    };
    (ext, color)
}

pub fn card(ui: &mut Ui, p: &Palette, account_id: &str, att: &AttachmentMeta, store: &mut ThumbStore) -> Option<CardEvent> {
    let kind = Kind::of(&att.filename, &att.mime);
    let key = format!("{account_id}/{}/{}", att.message_id, att.part_id);
    let (label, color) = badge(&att.filename, kind);
    let mut event = None;

    egui::Frame::new()
        .fill(p.surface_alt)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(12))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(CARD_W);
                ui.spacing_mut().item_spacing.y = 0.0;
                let (rect, response) = ui.allocate_exact_size(Vec2::new(CARD_W, PREVIEW_H), Sense::click());
                if ui.is_rect_visible(rect) {
                    if let Some(kind) = kind.filter(|_| att.size <= MAX_BYTES) {
                        if !store.thumbs.contains_key(&key) {
                            if store.thumbs.len() >= 80 {
                                store.thumbs.clear();
                            }
                            store.thumbs.insert(key.clone(), Thumb::Loading);
                            event = Some(CardEvent::Load { key: key.clone(), kind });
                        }
                    }
                    draw_preview(ui, p, rect, store.thumbs.get(&key), &label, color);
                }
                if response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Open").clicked() {
                    event = Some(CardEvent::Open);
                }

                egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                    ui.set_width(CARD_W - 20.0);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.horizontal(|ui| {
                        let (tag, _) = ui.allocate_exact_size(Vec2::new(30.0, 18.0), Sense::hover());
                        ui.painter().rect_filled(tag, 4.0, color);
                        ui.painter().text(tag.center(), Align2::CENTER_CENTER, &label, FontId::proportional(9.0), Color32::WHITE);
                        ui.add(egui::Label::new(RichText::new(&att.filename).size(12.5).color(p.text)).truncate())
                            .on_hover_text(&att.filename);
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(theme::human_size(att.size)).size(11.0).color(p.text_faint));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let button = |text: &str, color: Color32| {
                                egui::Button::new(RichText::new(text).size(11.5).color(color)).frame(false)
                            };
                            if ui.add(button("Save", p.accent)).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                event = Some(CardEvent::Save);
                            }
                            if ui.add(button("Open", p.accent)).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                event = Some(CardEvent::Open);
                            }
                        });
                    });
                });
            });
        });
    event
}

fn draw_preview(ui: &Ui, p: &Palette, rect: Rect, thumb: Option<&Thumb>, label: &str, color: Color32) {
    let top = CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let ink = Color32::from_rgb(60, 64, 67);
    let placeholder = |note: &str| {
        painter.rect_filled(rect, top, p.surface);
        painter.text(rect.center() - Vec2::new(0.0, 6.0), Align2::CENTER_CENTER, label, FontId::proportional(26.0), color);
        painter.text(rect.center() + Vec2::new(0.0, 22.0), Align2::CENTER_CENTER, note, FontId::proportional(11.0), p.text_faint);
    };
    match thumb {
        Some(Thumb::Picture(texture)) => {
            // Fill the width and keep the top of the page, as Gmail does.
            painter.rect_filled(rect, top, Color32::WHITE);
            let size = texture.resolution_vec2();
            let scale = (rect.width() / size.x).max(rect.height() / size.y);
            let shown = size * scale;
            let origin = Pos2::new(rect.center().x - shown.x * 0.5, rect.top());
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            painter.image(texture.id(), Rect::from_min_size(origin, shown), uv, Color32::WHITE);
        }
        Some(Thumb::Other(Preview::Grid(rows))) if !rows.is_empty() => {
            painter.rect_filled(rect, top, Color32::WHITE);
            let cols = rows.iter().map(Vec::len).max().unwrap_or(1).clamp(1, GRID_COLS);
            let cell = Vec2::new(rect.width() / cols as f32, 16.0);
            for (r, row) in rows.iter().enumerate() {
                let y = rect.top() + r as f32 * cell.y;
                if r == 0 {
                    painter.rect_filled(
                        Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), cell.y)),
                        0.0,
                        Color32::from_rgb(232, 240, 234),
                    );
                }
                for c in 0..cols {
                    let area = Rect::from_min_size(Pos2::new(rect.left() + c as f32 * cell.x, y), cell);
                    painter.rect_stroke(area, 0.0, Stroke::new(0.5, Color32::from_rgb(218, 220, 224)), StrokeKind::Middle);
                    if let Some(text) = row.get(c) {
                        painter.with_clip_rect(area.shrink(2.0).intersect(painter.clip_rect())).text(
                            area.left_center() + Vec2::new(3.0, 0.0),
                            Align2::LEFT_CENTER,
                            text,
                            FontId::proportional(8.0),
                            ink,
                        );
                    }
                }
            }
        }
        Some(Thumb::Other(Preview::Text(lines))) if lines.iter().any(|l| !l.is_empty()) => {
            painter.rect_filled(rect, top, Color32::WHITE);
            let width = rect.width() - 24.0;
            let mut y = rect.top() + 10.0;
            for line in lines {
                if y > rect.bottom() {
                    break;
                }
                if line.is_empty() {
                    y += 6.0;
                    continue;
                }
                let galley = painter.layout(line.clone(), FontId::proportional(8.0), ink, width);
                let height = galley.size().y;
                painter.galley(Pos2::new(rect.left() + 12.0, y), galley, ink);
                y += height + 2.0;
            }
        }
        Some(Thumb::Loading) => placeholder("Loading preview…"),
        _ => placeholder("No preview"),
    }
}
