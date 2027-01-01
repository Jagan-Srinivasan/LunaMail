//! LunaMail visual language: Material You (Material 3) tonal surfaces, pill
//! shapes, seed-derived accents and subtle elevation.

use chrono::Datelike;
use eframe::egui::{
    self, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin,
    Painter, Pos2, Rect, Shadow, Stroke, TextStyle, Vec2,
};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Palette {
    pub dark: bool,
    /// Window / app background.
    pub bg: Color32,
    /// Card, dialog and reading-pane surface.
    pub surface: Color32,
    /// Higher tonal container (inputs, chips, tonal buttons).
    pub surface_alt: Color32,
    /// Navigation rail / sidebar container.
    pub surface_low: Color32,
    pub surface_glass: Color32,
    pub sidebar: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    /// Primary accent (seed color, lightened in dark mode).
    pub accent: Color32,
    /// Text and icons placed on a filled accent surface.
    pub on_accent: Color32,
    /// Primary container: soft tonal fill for selected rows and chips.
    pub accent_soft: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub danger: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub shadow: Shadow,
}

/// Perceptual lightness (CIE L*) of an sRGB colour, 0..=100.
fn lstar(c: [u8; 3]) -> f32 {
    let lin = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let y = 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]);
    if y <= 0.008856 { y * 903.3 } else { 116.0 * y.cbrt() - 16.0 }
}

fn hue_of(c: [u8; 3]) -> f32 {
    let [r, g, b] = c.map(|v| v as f32 / 255.0);
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    if d == 0.0 {
        return 0.72;
    }
    let h = if max == r {
        (g - b) / d
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0).rem_euclid(1.0)
}

/// A Material 3 style tone: the seed's hue at a given saturation and L*.
fn tone(hue: f32, sat: f32, target: f32) -> Color32 {
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for _ in 0..12 {
        let mid = (lo + hi) / 2.0;
        if lstar(hsl_to_rgb(hue, sat, mid)) < target { lo = mid } else { hi = mid }
    }
    let c = hsl_to_rgb(hue, sat, (lo + hi) / 2.0);
    Color32::from_rgb(c[0], c[1], c[2])
}

fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Material 3 colour roles derived from the user's accent (the seed).
pub fn palette(dark: bool, accent: [u8; 3]) -> Palette {
    let h = hue_of(accent);
    // (light tone, dark tone), following the M3 baseline scheme.
    let pick = |light: f32, dim: f32| if dark { dim } else { light };
    let primary = |l, d| tone(h, 0.55, pick(l, d));
    let secondary = |l, d| tone(h, 0.28, pick(l, d));
    let neutral = |l, d| tone(h, 0.12, pick(l, d));
    let variant = |l, d| tone(h, 0.16, pick(l, d));
    let surface = neutral(98.0, 6.0);
    let text = neutral(10.0, 90.0);
    let container = variant(94.0, 12.0);
    Palette {
        dark,
        bg: container,
        surface,
        surface_alt: variant(92.0, 17.0),
        surface_low: container,
        surface_glass: alpha(surface, 242),
        sidebar: container,
        border: variant(80.0, 30.0),
        text,
        text_dim: variant(30.0, 80.0),
        text_faint: variant(50.0, 60.0),
        accent: primary(40.0, 80.0),
        on_accent: primary(100.0, 20.0),
        accent_soft: secondary(90.0, 30.0),
        hover: alpha(text, 20),
        selected: secondary(90.0, 30.0),
        danger: if dark { Color32::from_rgb(255, 180, 171) } else { Color32::from_rgb(186, 26, 26) },
        success: if dark { Color32::from_rgb(122, 219, 156) } else { Color32::from_rgb(20, 108, 60) },
        warning: if dark { Color32::from_rgb(242, 193, 78) } else { Color32::from_rgb(140, 90, 0) },
        shadow: Shadow {
            offset: [0, 1],
            blur: 6,
            spread: 0,
            color: Color32::from_black_alpha(if dark { 70 } else { 30 }),
        },
    }
}

/// Preset themes: name, dark, background, surface, raised, text, accent.
pub const SKINS: [(&str, bool, u32, u32, u32, u32, [u8; 3]); 8] = [
    ("AMOLED", true, 0x000000, 0x0b0b0d, 0x1a1a1f, 0xe8e8ea, [138, 180, 248]),
    ("Nord", true, 0x2e3440, 0x3b4252, 0x434c5e, 0xeceff4, [136, 192, 208]),
    ("Dracula", true, 0x21222c, 0x282a36, 0x44475a, 0xf8f8f2, [189, 147, 249]),
    ("Mocha", true, 0x181825, 0x1e1e2e, 0x313244, 0xcdd6f4, [203, 166, 247]),
    ("Solarized", false, 0xeee8d5, 0xfdf6e3, 0xe4ddc8, 0x073642, [38, 139, 210]),
    ("Rose", false, 0xf8e9ec, 0xfffafa, 0xf3dde2, 0x3b1f27, [180, 70, 105]),
    ("Forest", false, 0xe6efe6, 0xfbfdf9, 0xdbe8db, 0x14261a, [40, 115, 70]),
    ("Paper", false, 0xf6f8fc, 0xffffff, 0xeaf1fb, 0x1f1f1f, [11, 87, 208]),
];

pub fn skin_palette(name: &str) -> Option<Palette> {
    let &(_, dark, bg, surface, raised, text, accent) = SKINS.iter().find(|s| s.0 == name)?;
    let rgb = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
    let mut p = palette(dark, accent);
    p.bg = rgb(bg);
    p.sidebar = p.bg;
    p.surface_low = p.bg;
    p.surface = rgb(surface);
    p.surface_glass = alpha(p.surface, 242);
    p.surface_alt = rgb(raised);
    p.selected = rgb(raised);
    p.accent_soft = rgb(raised);
    p.text = rgb(text);
    p.hover = alpha(p.text, 20);
    Some(p)
}

pub fn load_fonts(ctx: &Context) {
    // Use a system UI font when one is installed; fall back to egui's default.
    let candidates = [
        "/usr/share/fonts/TTF/Roboto-Regular.ttf",
        "/usr/share/fonts/truetype/roboto/unhinted/RobotoTTF/Roboto-Regular.ttf",
        "/usr/share/fonts/TTF/Inter-Regular.ttf",
        "/usr/share/fonts/inter/Inter-Regular.ttf",
        "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
        "/usr/share/fonts/TTF/Roboto-Regular.ttf",
        "/usr/share/fonts/truetype/roboto/Roboto-Regular.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "C:\\Windows\\Fonts\\segoeui.ttf",
    ];
    let mut fonts = FontDefinitions::default();
    if let Some(bytes) = candidates.iter().find_map(|p| std::fs::read(p).ok()) {
        fonts
            .font_data
            .insert("luna-ui".into(), Arc::new(FontData::from_owned(bytes)));
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
            list.insert(0, "luna-ui".into());
        }
    }
    ctx.set_fonts(fonts);
}

pub fn apply(ctx: &Context, p: &Palette) {
    let theme = if p.dark { egui::Theme::Dark } else { egui::Theme::Light };
    let mut style = (*ctx.style_of(theme)).clone();
    style.visuals = if p.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let v = &mut style.visuals;
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(28);
    v.menu_corner_radius = CornerRadius::same(12);
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.widgets.noninteractive.bg_fill = p.surface;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_dim);
    v.widgets.inactive.bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.weak_bg_fill = p.surface_alt;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.weak_bg_fill = p.surface_alt;
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.active.bg_fill = p.selected;
    v.widgets.active.weak_bg_fill = p.selected;
    v.widgets.active.fg_stroke = Stroke::new(1.0, p.text);
    v.extreme_bg_color = p.surface_alt;
    v.faint_bg_color = p.surface_low;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(20);
    }
    v.window_shadow = p.shadow;
    v.popup_shadow = p.shadow;
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(18.0, 9.0);
    style.spacing.interact_size.y = 32.0;
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating = true;
    style.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(11.5));
    style.text_styles.insert(TextStyle::Heading, FontId::proportional(22.0));
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));
    ctx.all_styles_mut(move |s| *s = style.clone());
    ctx.set_theme(theme);
}

/// Flat Material You background with a very soft tonal wash at the top.
pub fn paint_backdrop(painter: &Painter, rect: Rect, p: &Palette) {
    painter.rect_filled(rect, 0.0, p.bg);
    let alpha = if p.dark { 10 } else { 8 };
    let glow = Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), alpha);
    painter.circle_filled(
        Pos2::new(rect.right() - rect.width() * 0.15, rect.top() - rect.height() * 0.2),
        rect.width() * 0.6,
        glow,
    );
}

pub fn card_frame(p: &Palette, glass: bool) -> egui::Frame {
    egui::Frame::new()
        .fill(if glass { p.surface_glass } else { p.surface })
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(24))
        .inner_margin(Margin::same(24))
        .shadow(p.shadow)
}

/// LunaMail mark: a crescent moon cradling a small envelope.
pub fn draw_logo(painter: &Painter, center: Pos2, size: f32, accent: Color32, moon_cut: Color32) {
    let r = size * 0.42;
    painter.circle_filled(center, r, accent);
    painter.circle_filled(
        center + Vec2::new(r * 0.42, -r * 0.22),
        r * 0.86,
        moon_cut,
    );
    painter.circle_filled(
        center + Vec2::new(r * 0.38, -r * 0.05),
        size * 0.05,
        Color32::from_rgb(255, 255, 255),
    );
    let w = size * 0.42;
    let h = w * 0.68;
    let env = Rect::from_center_size(center + Vec2::new(size * 0.14, size * 0.2), Vec2::new(w, h));
    painter.rect_filled(env, CornerRadius::same(4), Color32::from_rgb(245, 247, 255));
    let stroke_col = Color32::from_rgb(110, 120, 170);
    let top = env.left_top();
    let right = env.right_top();
    painter.line_segment(
        [top, env.center() + Vec2::new(0.0, h * 0.08)],
        Stroke::new(size * 0.035, stroke_col),
    );
    painter.line_segment(
        [right, env.center() + Vec2::new(0.0, h * 0.08)],
        Stroke::new(size * 0.035, stroke_col),
    );
}

pub fn relative_time(ms: i64) -> String {
    let Some(dt) = chrono::DateTime::from_timestamp_millis(ms) else {
        return String::new();
    };
    let now = chrono::Local::now();
    let local = dt.with_timezone(&chrono::Local);
    let date = local.date_naive();
    let today = now.date_naive();
    if date == today {
        local.format("%H:%M").to_string()
    } else if Some(date) == today.pred_opt() {
        "Yesterday".into()
    } else if date.year() == today.year() {
        local.format("%b %d").to_string()
    } else {
        local.format("%Y-%m-%d").to_string()
    }
}

pub fn full_date(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.with_timezone(&chrono::Local).format("%b %d, %Y at %H:%M").to_string())
        .unwrap_or_default()
}

pub fn avatar_color(seed: &str, dark: bool) -> Color32 {
    // Stable hue from the email address, in a soft Material tonal range.
    let mut hash: u32 = 2166136261;
    for b in seed.to_ascii_lowercase().bytes() {
        hash ^= b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    let h = (hash % 360) as f32;
    let (s, l) = if dark { (0.42, 0.58) } else { (0.46, 0.56) };
    let c = hsl_to_rgb(h / 360.0, s, l);
    Color32::from_rgb(c[0], c[1], c[2])
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h * 6.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [
        ((r + m) * 255.0) as u8,
        ((g + m) * 255.0) as u8,
        ((b + m) * 255.0) as u8,
    ]
}

pub fn human_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}
