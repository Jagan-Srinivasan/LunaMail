//! Shows message bodies in the reader.
//!
//! HTML bodies are laid out and rasterised by `email_render` on a background
//! thread, then painted into an egui canvas. Plain-text messages are drawn with
//! ordinary egui text.

use crate::email_render::{self, Rendered};
use crate::theme::Palette;
use eframe::egui::{
    self, Color32, Context, CursorIcon, Pos2, Rect, RichText, Sense, Ui, Vec2,
};
use lunamail_core::MessageFull;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

/// Reading column for HTML mail, in points.
const MIN_COLUMN: f32 = 260.0;
const MAX_COLUMN: f32 = 860.0;
const MAX_IMAGE_DOWNLOAD: usize = 12_000_000;

type Bytes = Arc<Vec<u8>>;

struct Job {
    id: String,
    html: Arc<String>,
    width: u32,
    scale: f32,
    zoom: f32,
    images: Vec<(String, Bytes)>,
    max_texture_side: usize,
    ctx: Context,
}

struct Done {
    id: String,
    width: u32,
    zoom: f32,
    result: Result<Rendered, String>,
    max_texture_side: usize,
}

/// Remote image: `None` while loading.
type Remote = Option<Result<Bytes, ()>>;

struct View {
    html: Arc<String>,
    /// (layout width, scale bits) of the latest submitted job.
    size: (u32, u32),
    in_flight: bool,
    /// An image arrived since the latest job was submitted.
    dirty: bool,
    /// Every image URL the document has asked for.
    wanted: HashSet<String>,
    shown: Option<Shown>,
    failed: bool,
}

struct Shown {
    /// Horizontal strips with their height in points, top to bottom.
    strips: Vec<(egui::TextureHandle, f32)>,
    size: Vec2,
    links: Vec<email_render::Link>,
    /// Width the document was laid out for, and the zoom it was rendered at.
    layout_width: f32,
    zoom: f32,
}

/// Renders HTML messages and caches their pictures.
pub struct ImageStore {
    views: HashMap<String, View>,
    remote: HashMap<String, Remote>,
    remote_tx: Sender<(String, Result<Bytes, ()>)>,
    remote_rx: Receiver<(String, Result<Bytes, ()>)>,
    jobs: Sender<Job>,
    done: Receiver<Done>,
    /// Inline images by normalised Content-ID.
    cid: HashMap<String, Bytes>,
    cid_pending: HashSet<String>,
}

fn spawn_renderer() -> (Sender<Job>, Receiver<Done>) {
    let (job_tx, job_rx) = channel::<Job>();
    let (done_tx, done_rx) = channel();
    // A large stack, because layout recurses over deeply nested email tables.
    std::thread::Builder::new()
        .name("email-render".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(move || {
            while let Ok(job) = job_rx.recv() {
                let result = std::panic::catch_unwind(|| {
                    email_render::render(&job.html, job.width, job.scale, &job.images)
                })
                .unwrap_or_else(|_| Err("renderer panicked".into()));
                let done = Done { id: job.id, width: job.width, zoom: job.zoom, result, max_texture_side: job.max_texture_side };
                if done_tx.send(done).is_err() {
                    break;
                }
                job.ctx.request_repaint();
            }
        })
        .expect("spawn email renderer");
    (job_tx, done_rx)
}

fn upload(ctx: &Context, id: &str, r: Rendered, max_side: usize, layout_width: u32, zoom: f32) -> Shown {
    let scale = r.phys_h as f32 / r.height;
    let row_bytes = r.phys_w * 4;
    let rows = max_side.clamp(256, 2048);
    let strips = r
        .pixels
        .chunks(row_bytes * rows)
        .enumerate()
        .map(|(i, chunk)| {
            let h = chunk.len() / row_bytes;
            let image = egui::ColorImage::from_rgba_premultiplied([r.phys_w, h], chunk);
            let texture = ctx.load_texture(format!("mail-{id}-{i}"), image, egui::TextureOptions::LINEAR);
            (texture, h as f32 / scale)
        })
        .collect();
    Shown {
        strips,
        size: Vec2::new(r.width, r.height),
        links: r.links,
        layout_width: layout_width as f32,
        zoom,
    }
}

impl ImageStore {
    pub fn new() -> Self {
        let (remote_tx, remote_rx) = channel();
        let (jobs, done) = spawn_renderer();
        Self {
            views: HashMap::new(),
            remote: HashMap::new(),
            remote_tx,
            remote_rx,
            jobs,
            done,
            cid: HashMap::new(),
            cid_pending: HashSet::new(),
        }
    }

    /// True when the CID still needs to be fetched from the Gmail API.
    pub fn is_cid_missing(&self, content_id: &str) -> bool {
        let cid = normalize_cid(content_id);
        !cid.is_empty() && !self.cid.contains_key(&cid) && !self.cid_pending.contains(&cid)
    }

    pub fn mark_cid_pending(&mut self, content_id: &str) {
        let cid = normalize_cid(content_id);
        if !cid.is_empty() {
            self.cid_pending.insert(cid);
        }
    }

    /// Registers the bytes of an inline image so `cid:` references resolve.
    pub fn register_cid_data(&mut self, content_id: &str, _mime: &str, bytes: &[u8]) {
        let cid = normalize_cid(content_id);
        if cid.is_empty() || bytes.is_empty() {
            return;
        }
        self.cid_pending.remove(&cid);
        if self.cid.get(&cid).is_some_and(|old| old.as_slice() == bytes) {
            return;
        }
        for view in self.views.values_mut() {
            view.dirty |= view.wanted.iter().any(|u| cid_of(u).as_ref() == Some(&cid));
        }
        self.cid.insert(cid, Arc::new(bytes.to_vec()));
    }

    /// Height in points of the latest rendered layout for a message, if any.
    pub fn rendered_height(&self, id: &str) -> Option<f32> {
        self.views
            .get(id)
            .and_then(|v| v.shown.as_ref())
            .map(|s| s.size.y * s.zoom)
    }

    /// Collects downloaded images and finished renders. Call once per frame.
    pub fn poll(&mut self, ctx: &Context) {
        while let Ok((url, result)) = self.remote_rx.try_recv() {
            for view in self.views.values_mut() {
                view.dirty |= result.is_ok() && view.wanted.contains(&url);
            }
            self.remote.insert(url, Some(result));
            ctx.request_repaint();
        }
        while let Ok(done) = self.done.try_recv() {
            let Some(view) = self.views.get_mut(&done.id) else { continue };
            view.in_flight = false;
            match done.result {
                Ok(mut rendered) => {
                    for url in std::mem::take(&mut rendered.missing) {
                        // Already available (cached from an earlier message):
                        // render again with it.
                        view.dirty |= match cid_of(&url) {
                            Some(cid) => self.cid.contains_key(&cid),
                            None => {
                                url.starts_with("data:")
                                    || matches!(self.remote.get(&url), Some(Some(Ok(_))))
                            }
                        } && !view.wanted.contains(&url);
                        fetch_if_remote(&mut self.remote, &self.remote_tx, &url, ctx);
                        view.wanted.insert(url);
                    }
                    view.shown = Some(upload(ctx, &done.id, rendered, done.max_texture_side, done.width, done.zoom));
                }
                Err(_) => view.failed = true,
            }
            ctx.request_repaint();
        }
    }

    fn images_for(&self, wanted: &HashSet<String>) -> Vec<(String, Bytes)> {
        wanted
            .iter()
            .filter_map(|url| {
                let bytes = if let Some(cid) = cid_of(url) {
                    self.cid.get(&cid).cloned()
                } else if url.starts_with("data:") {
                    litehtml::html::decode_data_uri(url).map(Arc::new)
                } else {
                    self.remote.get(url).cloned().flatten().and_then(Result::ok)
                }?;
                Some((url.clone(), bytes))
            })
            .collect()
    }

    /// Returns the view for a message, submitting a render if it is stale.
    fn view(&mut self, ctx: &Context, id: &str, html: &str, column: f32, zoom: f32) -> &View {
        if self.views.len() > 30 && !self.views.contains_key(id) {
            self.views.clear();
            if self.remote.len() > 200 {
                self.remote.retain(|_, v| v.is_none());
            }
        }
        // Like browser zoom: lay out in a narrower (or wider) column, then
        // magnify, so text reflows. The raster is drawn at the final size.
        let width = (column / zoom).floor().max(1.0) as u32;
        let max_side = ctx.input(|i| i.max_texture_side);
        let scale = (ctx.pixels_per_point() * zoom)
            .min(max_side as f32 / column.max(1.0) * zoom.max(1.0))
            .clamp(0.5, 4.0);
        let size = (width, scale.to_bits());
        let stale = match self.views.get(id) {
            Some(v) => v.html.as_str() != html || (!v.in_flight && (v.dirty || v.size != size)),
            None => true,
        };
        if stale {
            let mut view = match self.views.remove(id) {
                Some(v) if v.html.as_str() == html => v,
                _ => View {
                    html: Arc::new(html.to_string()),
                    size,
                    in_flight: false,
                    dirty: false,
                    wanted: HashSet::new(),
                    shown: None,
                    failed: false,
                },
            };
            let job = Job {
                id: id.to_string(),
                html: view.html.clone(),
                width,
                scale,
                zoom,
                images: self.images_for(&view.wanted),
                max_texture_side: max_side,
                ctx: ctx.clone(),
            };
            view.size = size;
            view.dirty = false;
            view.failed = false;
            view.in_flight = self.jobs.send(job).is_ok();
            view.failed = !view.in_flight;
            self.views.insert(id.to_string(), view);
        }
        &self.views[id]
    }
}

fn normalize_cid(value: &str) -> String {
    value.trim().trim_matches('<').trim_matches('>').trim().to_ascii_lowercase()
}

/// The normalised Content-ID of a `cid:` URL, percent-decoded per RFC 2392.
fn cid_of(url: &str) -> Option<String> {
    let url = url.trim();
    if !url.get(..4)?.eq_ignore_ascii_case("cid:") {
        return None;
    }
    let raw = &url.as_bytes()[4..];
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let hex = raw.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(byte) if raw[i] == b'%' => {
                out.push(byte);
                i += 3;
            }
            _ => {
                out.push(raw[i]);
                i += 1;
            }
        }
    }
    Some(normalize_cid(&String::from_utf8_lossy(&out)))
}

/// Starts downloading a web image. The map is keyed by the URL exactly as the
/// document spells it, which is how the engine looks it up.
fn fetch_if_remote(
    remote: &mut HashMap<String, Remote>,
    tx: &Sender<(String, Result<Bytes, ()>)>,
    url: &str,
    ctx: &Context,
) {
    let trimmed = url.trim();
    let target = if trimmed.starts_with("//") {
        format!("https:{trimmed}")
    } else {
        trimmed.to_string()
    };
    let lower = target.to_ascii_lowercase();
    if !lower.starts_with("https://") || remote.contains_key(url) {
        return;
    }
    remote.insert(url.to_string(), None);
    let (url, tx, ctx) = (url.to_string(), tx.clone(), ctx.clone());
    std::thread::spawn(move || {
        let result = fetch_image(&target).map(Arc::new).map_err(|_| ());
        let _ = tx.send((url, result));
        ctx.request_repaint();
    });
}

pub(crate) fn fetch_image(url: &str) -> Result<Vec<u8>, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent("Mozilla/5.0 (X11; Linux x86_64) LunaMail/0.1")
            .build()
            .map_err(|e| e.to_string())?;
        let mut response = client.get(url).send().await.map_err(|e| e.to_string())?;
        if !response.status().is_success() {
            return Err(format!("HTTP {}", response.status()));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
            if bytes.len() + chunk.len() > MAX_IMAGE_DOWNLOAD {
                return Err("image too large".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    })
}

// ----------------------------------------------------------------------
// Plain text
// ----------------------------------------------------------------------

fn split_url(word: &str) -> Option<(String, String, String)> {
    let mut core = word;
    if core.starts_with('<') && core.ends_with('>') && core.len() > 2 {
        core = &core[1..core.len() - 1];
    } else if core.starts_with("&lt;") && core.ends_with("&gt;") {
        core = &core[4..core.len() - 4];
    }
    let mut suffix = String::new();
    while let Some(last) = core.chars().last() {
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '>' | '"' | '\'') {
            suffix.insert(0, last);
            core = &core[..core.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    let lower = core.to_ascii_lowercase();
    let href = if lower.starts_with("http://") || lower.starts_with("https://") {
        core.to_string()
    } else if lower.starts_with("www.") {
        format!("https://{core}")
    } else {
        return None;
    };
    if core.len() < 5 {
        return None;
    }
    Some((href, core.to_string(), suffix))
}

/// Splits a line into text and link segments.
fn segments(line: &str) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    let mut text = String::new();
    for (i, word) in line.split(' ').enumerate() {
        if i > 0 {
            text.push(' ');
        }
        match split_url(word) {
            Some((href, shown, suffix)) => {
                if !text.is_empty() {
                    out.push((std::mem::take(&mut text), None));
                }
                out.push((shown, Some(href)));
                text = suffix;
            }
            None => text.push_str(word),
        }
    }
    if !text.is_empty() {
        out.push((text, None));
    }
    out
}

fn render_plain_message(ui: &mut Ui, p: &Palette, body: &str, zoom: f32) {
    let font = 14.5 * zoom;
    if body.trim().is_empty() {
        ui.label(RichText::new("(This message has no text body)").size(14.0 * zoom).color(p.text_faint));
        return;
    }
    ui.spacing_mut().item_spacing.y = 4.0;
    // Batched plain lines become one label. This keeps long messages cheap to
    // lay out on every scroll frame.
    let flush = |ui: &mut Ui, plain: &mut String| {
        if plain.is_empty() {
            return;
        }
        let text = std::mem::take(plain);
        ui.add(egui::Label::new(RichText::new(text).size(font).color(p.text)).wrap());
    };
    let mut plain = String::new();
    for line in body.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            flush(ui, &mut plain);
            ui.add_space(8.0);
            continue;
        }
        let parts = segments(line);
        if parts.iter().all(|(_, href)| href.is_none()) {
            if !plain.is_empty() {
                plain.push('\n');
            }
            plain.push_str(line);
            continue;
        }
        flush(ui, &mut plain);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (text, href) in parts {
                match href {
                    Some(href) => {
                        ui.hyperlink_to(RichText::new(text).size(font), href);
                    }
                    None => {
                        ui.label(RichText::new(text).size(font).color(p.text));
                    }
                }
            }
        });
    }
    flush(ui, &mut plain);
}

// ----------------------------------------------------------------------
// Rendering
// ----------------------------------------------------------------------

/// Display factor for a laid-out document at `zoom`. Mail with a fixed width
/// larger than the column is first shrunk to fit it, then magnified.
fn display_scale(size_x: f32, layout_width: f32, zoom: f32) -> f32 {
    let column = layout_width * zoom;
    let fit = if size_x > layout_width + 1.0 { (column / size_x).min(1.0) } else { 1.0 };
    zoom * fit
}

/// Draws a message body into the available width, magnified by `zoom`.
pub fn render_message(ui: &mut Ui, p: &Palette, msg: &MessageFull, images: &mut ImageStore, zoom: f32) {
    let Some(html) = msg.body_html.as_deref().filter(|h| !h.trim().is_empty()) else {
        render_plain_message(ui, p, &msg.body_text, zoom);
        return;
    };
    let column = ui.available_width().clamp(MIN_COLUMN, MAX_COLUMN).floor();
    let ctx = ui.ctx().clone();
    let view = images.view(&ctx, &msg.id, html, column, zoom);
    let Some(shown) = &view.shown else {
        if view.failed {
            render_plain_message(ui, p, &msg.body_text, zoom);
        } else {
            ui.spinner();
        }
        return;
    };

    // Layouts wider than the column are shrunk to fit at 100%; zooming past
    // that scrolls sideways instead of cropping.
    let factor = display_scale(shown.size.x, shown.layout_width, shown.zoom);
    if shown.size.x * factor <= column + 1.0 {
        paint_mail(ui, msg, shown, factor);
    } else {
        egui::ScrollArea::horizontal()
            .id_salt(("mail_zoom_scroll", msg.id.as_str()))
            .show(ui, |ui| paint_mail(ui, msg, shown, factor));
    }
}

fn paint_mail(ui: &mut Ui, msg: &MessageFull, shown: &Shown, factor: f32) {
    let (rect, response) = ui.allocate_exact_size(shown.size * factor, Sense::click());
    // Mail is designed for a white page, in dark and light theme alike.
    ui.painter().rect_filled(rect, 4.0, Color32::WHITE);
    let clip = ui.clip_rect();
    let mut top = rect.top();
    for (texture, height) in &shown.strips {
        let strip = Rect::from_min_size(
            Pos2::new(rect.left(), top),
            Vec2::new(rect.width(), height * factor),
        );
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        // Skip parts of the message that are scrolled out of view.
        if strip.intersects(clip) {
            ui.painter().image(texture.id(), strip, uv, Color32::WHITE);
        }
        top = strip.bottom();
    }

    let link = response.hover_pos().and_then(|pos| {
        let at = (pos - rect.min) / factor;
        shown.links.iter().rev().find(|l| {
            l.areas.iter().any(|a| {
                at.x >= a.x && at.x <= a.x + a.width && at.y >= a.y && at.y <= a.y + a.height
            })
        })
    });
    let response = match link {
        Some(link) => {
            if response.clicked() {
                let _ = open::that_detached(&link.url);
            }
            response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(&link.url)
        }
        None => response,
    };
    // The message is a picture, so offer its text for copying.
    response.context_menu(|ui| {
        if ui.button("Copy message text").clicked() {
            ui.ctx().copy_text(msg.body_text.clone());
            ui.close();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_links() {
        let links: Vec<_> = segments("See https://example.com/x, and www.test.org.")
            .into_iter()
            .filter_map(|(_, href)| href)
            .collect();
        assert_eq!(links, ["https://example.com/x", "https://www.test.org"]);
    }

    #[test]
    fn zoom_magnifies_reflowed_and_fixed_mail() {
        // Reflowable mail: laid out at column / zoom, so it still fills it.
        assert!((400.0 * display_scale(400.0, 400.0, 2.0) - 800.0).abs() < 0.5);
        assert!((1600.0 * display_scale(1600.0, 1600.0, 0.5) - 800.0).abs() < 0.5);
        // A 600pt table in an 800pt column really doubles.
        assert!((600.0 * display_scale(600.0, 400.0, 2.0) - 1200.0).abs() < 0.5);
        // A 1000pt table fits the 500pt column at 100%, and doubles from there.
        assert!((1000.0 * display_scale(1000.0, 500.0, 1.0) - 500.0).abs() < 0.5);
        assert!((1000.0 * display_scale(1000.0, 250.0, 2.0) - 1000.0).abs() < 0.5);
    }

    #[test]
    fn content_ids_match_however_they_are_written() {
        assert_eq!(cid_of("cid:Logo%40Example.com").as_deref(), Some("logo@example.com"));
        assert_eq!(normalize_cid("<Logo@Example.com>"), "logo@example.com");
        assert_eq!(cid_of("https://example.com"), None);
    }
}
