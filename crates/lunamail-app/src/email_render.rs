//! Lays out and rasterises one HTML email with the litehtml engine.
//!
//! This is the isolation boundary: the engine sees only the message's own HTML
//! and CSS plus a fixed email user-agent sheet. It runs no scripts and performs
//! no I/O; images are only available if the caller supplies their bytes.

use litehtml::pixbuf::PixbufContainer;
use litehtml::{Document, DrawContext, Element, Position};
use std::sync::Arc;

/// Initial viewport height, used to resolve viewport-relative CSS.
const VIEWPORT_H: u32 = 600;
/// Upper bounds on the raster, in physical pixels, to bound memory use.
const MAX_PHYS_H: f32 = 16_000.0;
const MAX_LOGICAL_W: f32 = 2_000.0;

/// Browser-like defaults that email clients rely on. Author CSS overrides these.
const DEFAULTS: &str = "
body { margin: 0; padding: 8px 0; font-family: Arial, Helvetica, sans-serif; font-size: 13px; color: #222222; }
a:link { color: #1155cc; }
center > table, div[align=center] > table, td[align=center] > table, th[align=center] > table { margin-left: auto; margin-right: auto; }
";

fn master_css() -> String {
    // The engine's standard sheet. Deliberately not `EMAIL_MASTER_CSS`: its
    // extra rules zero paragraph margins and force `max-width`/`height:auto` on
    // images, which changes the sender's layout and can collapse images that
    // sit in auto-width table cells.
    let full = litehtml::email::EMAIL_MASTER_CSS;
    let standard = full.split("/***************** EMAIL").next().unwrap_or(full);
    format!("{standard}\n{DEFAULTS}")
}

#[derive(Clone, Debug)]
pub struct Link {
    pub url: String,
    /// Clickable areas in document (logical pixel) coordinates.
    pub areas: Vec<Position>,
}

pub struct Rendered {
    /// Premultiplied RGBA, `phys_w * phys_h * 4` bytes.
    pub pixels: Vec<u8>,
    pub phys_w: usize,
    pub phys_h: usize,
    /// Logical size of the document.
    pub width: f32,
    pub height: f32,
    pub links: Vec<Link>,
    /// Image URLs the document asked for that were not supplied.
    pub missing: Vec<String>,
}

/// Only web and mail links may be handed to the operating system.
fn openable(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    ["https://", "http://", "mailto:"].iter().any(|s| lower.starts_with(s))
}

/// Byte offset just past the `>` closing the tag that starts at `from`.
fn tag_end(html: &str, from: usize) -> Option<usize> {
    let mut quote = None;
    let mut after_eq = false;
    for (i, c) in html[from..].char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if after_eq && (c == '"' || c == '\'') => quote = Some(c),
            None if c == '>' => return Some(from + i + 1),
            None => {}
        }
        if !c.is_whitespace() {
            after_eq = c == '=';
        }
    }
    None
}

/// The value of the last `name` declaration in an inline style.
fn declared<'a>(style: &'a str, name: &str) -> Option<&'a str> {
    style.rsplit(';').find_map(|d| {
        let (key, value) = d.split_once(':')?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim().trim_end_matches("!important").trim())
    })
}

/// litehtml ignores `max-width` on tables, so a fluid table that should stop at
/// N pixels fills the whole column. Where the column is wider than N, returns a
/// style that pins the table to N. Only inline styles are covered.
fn capped_table_style(tag: &str, column: u32) -> Option<String> {
    let fragment = scraper::Html::parse_fragment(tag);
    let table = scraper::Selector::parse("table").expect("static selector");
    let el = fragment.select(&table).next()?;
    let style = el.value().attr("style")?;
    let max: f32 = declared(style, "max-width")?.strip_suffix("px")?.trim().parse().ok()?;
    let width = declared(style, "width").or_else(|| el.value().attr("width"))?;
    (width.ends_with('%') && max > 0.0 && max < column as f32)
        .then(|| format!("{style};width:{max}px !important"))
}

/// Marks every openable anchor with `data-lm-link="N"` so its laid-out position
/// can be found afterwards, and applies `capped_table_style`. The rest of the
/// document is left exactly as sent.
fn prepare(html: &str, column: u32) -> (String, Vec<String>) {
    let lower = html.to_ascii_lowercase();
    let anchor = scraper::Selector::parse("a[href]").expect("static selector");
    let mut out = String::with_capacity(html.len());
    let mut urls = Vec::new();
    let (mut copied, mut pos) = (0, 0);
    while let Some(rel) = lower[pos..].find('<') {
        let start = pos + rel;
        let rest = &lower[start..];
        pos = start + 1;
        // Skip comments and raw-text elements, where `<a` is not a tag.
        let skip = [("<!--", "-->"), ("<style", "</style"), ("<script", "</script")]
            .iter()
            .find(|(open, _)| rest.starts_with(open));
        if let Some((open, close)) = skip {
            pos = lower[start + open.len()..]
                .find(close)
                .map_or(html.len(), |e| start + open.len() + e + close.len());
            continue;
        }
        let is_tag = |name: &str| {
            rest.strip_prefix(name).is_some_and(|r| r.starts_with(char::is_whitespace))
        };
        if is_tag("<table") {
            let Some(end) = tag_end(html, start) else { break };
            if let Some(style) = capped_table_style(&html[start..end], column) {
                // The first of two `style` attributes wins in HTML.
                let escaped = style.replace('&', "&amp;").replace('"', "&quot;");
                out.push_str(&html[copied..start + "<table".len()]);
                out.push_str(&format!(" style=\"{escaped}\""));
                copied = start + "<table".len();
            }
            pos = end;
            continue;
        }
        if !is_tag("<a") {
            continue;
        }
        let Some(end) = tag_end(html, start) else { break };
        let fragment = scraper::Html::parse_fragment(&html[start..end]);
        let href = fragment.select(&anchor).next().and_then(|a| a.value().attr("href"));
        if let Some(href) = href.filter(|h| openable(h)) {
            out.push_str(&html[copied..start + 2]);
            out.push_str(&format!(" data-lm-link=\"{}\"", urls.len()));
            copied = start + 2;
            urls.push(href.trim().to_string());
        }
        pos = end;
    }
    out.push_str(&html[copied..]);
    (out, urls)
}

fn collect_areas(el: &Element<'_>, depth: usize, out: &mut Vec<Position>) {
    let p = el.placement();
    if el.children_count() == 0 || depth > 64 {
        if p.width > 0.0 && p.height > 0.0 {
            out.push(p);
        }
        return;
    }
    for i in 0..el.children_count() {
        if let Some(child) = el.child_at(i) {
            collect_areas(&child, depth + 1, out);
        }
    }
}

/// Renders `html` into a column `width` logical pixels wide. A message with a
/// wider fixed layout yields a wider result, for the caller to scale down.
pub fn render(
    html: &str,
    width: u32,
    scale: f32,
    images: &[(String, Arc<Vec<u8>>)],
) -> Result<Rendered, String> {
    let (html, urls) = prepare(&html.replace('\0', ""), width);
    let css = master_css();
    let mut container = PixbufContainer::new_with_scale(width, VIEWPORT_H, scale);
    for (url, bytes) in images {
        container.load_image_data(url, bytes);
    }

    // First pass: measure.
    let (content_w, content_h) = {
        let mut doc = Document::from_html(&html, &mut container, Some(&css), None)
            .map_err(|e| e.to_string())?;
        let _ = doc.render(width as f32);
        (doc.width(), doc.height())
    };
    let out_w = content_w.ceil().clamp(width as f32, MAX_LOGICAL_W);
    let out_h = content_h.ceil().clamp(1.0, MAX_PHYS_H);
    // Very long or very wide messages are drawn less sharply, never cut off.
    let scale = scale.min(MAX_PHYS_H / out_h).min(MAX_LOGICAL_W * 3.0 / out_w);

    // Second pass: paint at the measured size.
    container.resize_with_scale(out_w as u32, out_h as u32, scale);
    let mut links = Vec::new();
    {
        let mut doc = Document::from_html(&html, &mut container, Some(&css), None)
            .map_err(|e| e.to_string())?;
        let _ = doc.render(out_w);
        let clip = Position { x: 0.0, y: 0.0, width: out_w, height: out_h };
        doc.draw(DrawContext::default(), 0.0, 0.0, Some(clip));
        if let Some(root) = doc.root() {
            for (i, url) in urls.into_iter().enumerate() {
                let Some(el) = root.select_one(&format!("[data-lm-link=\"{i}\"]")) else { continue };
                let mut areas = Vec::new();
                collect_areas(&el, 0, &mut areas);
                links.push(Link { url, areas });
            }
        }
    }
    let mut missing: Vec<String> =
        container.take_pending_images().into_iter().map(|(url, _)| url).collect();
    missing.retain(|url| !images.iter().any(|(have, _)| have == url));

    Ok(Rendered {
        phys_w: container.width() as usize,
        phys_h: container.height() as usize,
        pixels: container.pixels().to_vec(),
        width: out_w,
        height: out_h,
        links,
        missing,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Arc<Vec<u8>> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        Arc::new(out.into_inner())
    }

    /// Bounding box of pure red pixels: (left, top, width, height).
    fn red_box(r: &Rendered) -> (usize, usize, usize, usize) {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for (i, p) in r.pixels.chunks(4).enumerate() {
            if p == [255, 0, 0, 255] {
                let (x, y) = (i % r.phys_w, i / r.phys_w);
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
        assert!(x1 > 0, "image was not painted");
        (x0, y0, x1 - x0, y1 - y0)
    }

    fn with_image(html: &str, w: u32, h: u32) -> (usize, usize, usize, usize) {
        red_box(&render(html, 800, 1.0, &[("cid:i".into(), png(w, h))]).unwrap())
    }

    #[test]
    fn images_keep_intrinsic_and_declared_sizes() {
        let (_, _, w, h) = with_image(r#"<img src="cid:i">"#, 240, 120);
        assert_eq!((w, h), (240, 120));
        let (_, _, w, h) = with_image(r#"<img src="cid:i" width="92" height="30">"#, 184, 60);
        assert_eq!((w, h), (92, 30));
    }

    #[test]
    fn percentage_width_is_not_read_as_pixels() {
        let (_, _, w, h) =
            with_image(r#"<div style="width:400px"><img src="cid:i" style="width:100%"></div>"#, 800, 200);
        assert_eq!((w, h), (400, 100));
    }

    #[test]
    fn fixed_width_table_stays_centred() {
        let (x, ..) = with_image(
            r#"<table width="600" align="center" cellpadding="0" cellspacing="0"><tr><td align="center"><img src="cid:i" width="100" height="40"></td></tr></table>"#,
            100,
            40,
        );
        assert_eq!(x, 350);
    }

    #[test]
    fn hidpi_and_wide_layouts() {
        let r = render(r#"<table width="700"><tr><td>x</td></tr></table>"#, 400, 2.0, &[]).unwrap();
        assert!(r.width >= 700.0);
        assert_eq!(r.phys_w, r.width as usize * 2);
        assert_eq!(r.pixels.len(), r.phys_w * r.phys_h * 4);
    }

    #[test]
    fn reports_missing_images() {
        let r = render(r#"<img src="https://example.com/a.png?x=1&amp;y=2">"#, 600, 1.0, &[]).unwrap();
        assert_eq!(r.missing, ["https://example.com/a.png?x=1&y=2"]);
    }

    #[test]
    fn links_are_clickable_and_unsafe_schemes_ignored() {
        let html = r##"<!-- <a href="https://no.test"> --><a title="a > b" href="https://ok.test/?a=1&amp;b=2">Go</a>
            <a href="file:///etc/passwd">f</a> <a href="javascript:alert(1)">j</a>
            <a href="https://btn.test" style="display:inline-block;padding:12px 24px;background:#0b57d0">Button</a>"##;
        let r = render(html, 600, 1.0, &[]).unwrap();
        let urls: Vec<_> = r.links.iter().map(|l| l.url.as_str()).collect();
        assert_eq!(urls, ["https://ok.test/?a=1&b=2", "https://btn.test"]);
        assert!(r.links.iter().all(|l| !l.areas.is_empty()), "{:?}", r.links);
    }

    #[test]
    fn table_max_width_is_honoured() {
        for inner in ["max-width:516px;width:100%", "width:100%;max-width:516px"] {
            let html = format!(r#"<table width="100%" cellpadding="0" cellspacing="0"><tr><td align="center"><table style="{inner}" cellpadding="0" cellspacing="0"><tr><td><img src="cid:i" style="width:100%"></td></tr></table></td></tr></table>"#);
            let (x, _, w, _) = with_image(&html, 1200, 100);
            assert!(x.abs_diff(142) <= 2 && w.abs_diff(516) <= 2, "{inner}: {x} {w}");
        }
    }
}
