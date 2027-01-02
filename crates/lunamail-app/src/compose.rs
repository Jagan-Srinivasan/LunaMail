//! Rich-text compose helpers: inline styles, lightweight line formatting,
//! HTML body generation and recipient validation.
//!
//! The editable body stays a plain `String` (so existing draft storage, MIME
//! fallback and keyboard editing keep working). Formatting is stored as
//! character-index spans in the compose state and converted to HTML on save
//! and send.

use eframe::egui::{
    Color32, FontId, Stroke, TextFormat, text::ByteIndex, text::LayoutJob, text::LayoutSection,
};

#[derive(Clone, Debug, PartialEq)]
pub enum InlineStyle {
    Bold,
    Italic,
    Underline,
    Link(String),
}

impl InlineStyle {
    pub fn family(&self) -> u8 {
        match self {
            Self::Bold => 0,
            Self::Italic => 1,
            Self::Underline => 2,
            Self::Link(_) => 3,
        }
    }
}

#[derive(Clone, Debug)]
pub struct InlineSpan {
    pub start: usize,
    pub end: usize,
    pub style: InlineStyle,
}

impl InlineSpan {
    fn clamp(&mut self, len: usize) {
        self.start = self.start.min(len);
        self.end = self.end.min(len);
    }
}

fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map(|(i, _)| i)
        .unwrap_or(text.len())
}

/// True when `budget` allows the next style overlay.
fn normalize(start: usize, end: usize) -> (usize, usize) {
    if start <= end {
        (start, end)
    } else {
        (end, start)
    }
}

fn remove_family_in_range(
    spans: &mut Vec<InlineSpan>,
    start: usize,
    end: usize,
    family: u8,
) -> bool {
    let mut covered = false;
    let mut out = Vec::with_capacity(spans.len() + 2);
    for span in spans.drain(..) {
        if span.style.family() != family || span.end <= start || span.start >= end {
            out.push(span);
            continue;
        }
        if span.start <= start && span.end >= end {
            covered = true;
        }
        if span.start < start {
            out.push(InlineSpan {
                start: span.start,
                end: start,
                style: span.style.clone(),
            });
        }
        if span.end > end {
            out.push(InlineSpan {
                start: end,
                end: span.end,
                style: span.style,
            });
        }
    }
    *spans = out;
    covered
}

/// Toggles an inline style on the selected character range.
pub fn toggle_inline(
    spans: &mut Vec<InlineSpan>,
    start: usize,
    end: usize,
    style: InlineStyle,
    text_len: usize,
) {
    let (start, end) = normalize(start.min(text_len), end.min(text_len));
    if start == end {
        return;
    }
    let covered = remove_family_in_range(spans, start, end, style.family());
    if !covered {
        spans.push(InlineSpan { start, end, style });
    }
}

/// Sets (or replaces) a link on the selected character range.
pub fn set_link(
    spans: &mut Vec<InlineSpan>,
    start: usize,
    end: usize,
    url: String,
    text_len: usize,
) {
    let (start, end) = normalize(start.min(text_len), end.min(text_len));
    if start == end || url.trim().is_empty() {
        return;
    }
    remove_family_in_range(spans, start, end, InlineStyle::Link(String::new()).family());
    spans.push(InlineSpan {
        start,
        end,
        style: InlineStyle::Link(url),
    });
}

pub fn remove_links(spans: &mut Vec<InlineSpan>, start: usize, end: usize) {
    let (start, end) = normalize(start, end);
    remove_family_in_range(spans, start, end, InlineStyle::Link(String::new()).family());
}

/// Keeps style spans aligned after the body text changes by replacing a range.
pub fn adjust_spans(spans: &mut Vec<InlineSpan>, old: &str, new: &str) {
    if old == new {
        return;
    }
    let old_chars: Vec<char> = old.chars().collect();
    let new_chars: Vec<char> = new.chars().collect();
    let mut prefix = 0;
    while prefix < old_chars.len()
        && prefix < new_chars.len()
        && old_chars[prefix] == new_chars[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_chars.len() - prefix
        && suffix < new_chars.len() - prefix
        && old_chars[old_chars.len() - 1 - suffix]
            == new_chars[new_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_end = old_chars.len() - suffix;
    let new_end = new_chars.len() - suffix;
    let delta = new_end as isize - old_end as isize;
    let new_len = new_chars.len();
    for span in spans.iter_mut() {
        if span.end <= prefix {
            continue;
        } else if span.start >= old_end {
            span.start = (span.start as isize + delta).max(0) as usize;
            span.end = (span.end as isize + delta).max(0) as usize;
        } else {
            span.start = span.start.min(prefix);
            span.end = if span.end >= old_end {
                (span.end as isize + delta).max(0) as usize
            } else {
                new_end
            }
            .max(span.start);
        }
        span.clamp(new_len);
    }
    spans.retain(|s| s.start < s.end);
}

pub fn is_bold_at(spans: &[InlineSpan], pos: usize) -> bool {
    spans
        .iter()
        .any(|s| matches!(s.style, InlineStyle::Bold) && s.start <= pos && pos < s.end)
}
pub fn is_italic_at(spans: &[InlineSpan], pos: usize) -> bool {
    spans
        .iter()
        .any(|s| matches!(s.style, InlineStyle::Italic) && s.start <= pos && pos < s.end)
}
pub fn is_underline_at(spans: &[InlineSpan], pos: usize) -> bool {
    spans
        .iter()
        .any(|s| matches!(s.style, InlineStyle::Underline) && s.start <= pos && pos < s.end)
}

/// Builds a styled `LayoutJob` for the compose editor. Bold uses a slight
/// letter-spacing boost because the bundled UI font has a single weight.
pub fn layout_body(
    text: &str,
    spans: &[InlineSpan],
    base_font: FontId,
    text_color: Color32,
    accent: Color32,
    wrap_width: f32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    job.text = text.to_string();
    let len = text.len();
    let mut boundaries = vec![0usize, len];
    for span in spans {
        if span.start < span.end {
            let a = char_to_byte(text, span.start);
            let b = char_to_byte(text, span.end);
            boundaries.push(a.min(len));
            boundaries.push(b.min(len));
        }
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    let char_of = |byte: usize| text[..byte.min(len)].chars().count();
    for pair in boundaries.windows(2) {
        let a = pair[0];
        let b = pair[1];
        if a >= b {
            continue;
        }
        let c = char_of(a);
        let bold = is_bold_at(spans, c);
        let italic = is_italic_at(spans, c);
        let underline = is_underline_at(spans, c);
        let link = spans
            .iter()
            .find(|s| matches!(s.style, InlineStyle::Link(_)) && s.start <= c && c < s.end)
            .and_then(|s| match &s.style {
                InlineStyle::Link(u) => Some(u.clone()),
                _ => None,
            });
        let mut format = TextFormat {
            font_id: base_font.clone(),
            color: if link.is_some() { accent } else { text_color },
            italics: italic,
            extra_letter_spacing: if bold { 0.35 } else { 0.0 },
            line_height: Some((base_font.size * 1.55).round()),
            ..Default::default()
        };
        if underline || link.is_some() {
            format.underline = Stroke::new(1.0, format.color);
        }
        job.sections.push(LayoutSection {
            leading_space: 0.0,
            wrap_indent: 0.0,
            byte_range: ByteIndex(a)..ByteIndex(b),
            format,
        });
    }
    if job.sections.is_empty() {
        job.sections.push(LayoutSection {
            leading_space: 0.0,
            wrap_indent: 0.0,
            byte_range: ByteIndex(0)..ByteIndex(0),
            format: TextFormat {
                font_id: base_font,
                color: text_color,
                line_height: Some(22.0),
                ..Default::default()
            },
        });
    }
    job
}

/// Line-level formatting prefixes used in the editor and converted to HTML.
pub const BULLET_PREFIX: &str = "• ";
pub const QUOTE_PREFIX: &str = "> ";
pub const INDENT: &str = "  ";

fn line_bounds_for_selection(text: &str, start_char: usize, end_char: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let start = start_char.min(len);
    let mut end = end_char.min(len);
    if end > start && end > 0 && chars.get(end - 1) == Some(&'\n') {
        end -= 1;
    }
    let mut first = start;
    while first > 0 && chars[first - 1] != '\n' {
        first -= 1;
    }
    let mut last = end;
    while last < len && chars[last] != '\n' {
        last += 1;
    }
    (first, last)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LineAction {
    ToggleBullet,
    ToggleNumbered,
    ToggleQuote,
    Indent,
    Outdent,
}

/// Removes an ordered-list prefix such as `1. ` from a line.
fn strip_numbered(line: &str) -> Option<&str> {
    let mut end = 0usize;
    for (i, c) in line.char_indices() {
        if c.is_ascii_digit() {
            end = i + c.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    line[end..].strip_prefix(". ").map(|rest| rest)
}

/// Applies a line-based formatting action to every line touched by the
/// selection and keeps inline spans aligned.
pub fn apply_line_action(
    text: &mut String,
    spans: &mut Vec<InlineSpan>,
    start_char: usize,
    end_char: usize,
    action: LineAction,
) {
    let (start_char, end_char) = normalize(start_char, end_char);
    let (first, last) = line_bounds_for_selection(text, start_char, end_char);
    let chars: Vec<char> = text.chars().collect();
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|s| s.to_string())
        .collect();
    let mut line_starts = Vec::with_capacity(lines.len());
    let mut acc = 0usize;
    for line in &lines {
        line_starts.push((acc, acc + line.chars().count()));
        acc += line.chars().count() + 1;
    }
    let old = text.clone();
    let mut touched = false;
    let prefix = |l: &str, p: &str| l.starts_with(p);
    match action {
        LineAction::ToggleNumbered => {
            let idx: Vec<usize> = line_starts
                .iter()
                .enumerate()
                .filter(|(_, (a, b))| *a <= last && *b >= first || (*a >= first && *a <= last))
                .map(|(i, _)| i)
                .collect();
            let all = idx.iter().all(|&i| strip_numbered(&lines[i]).is_some());
            let mut counter = 1usize;
            for i in idx {
                if all {
                    lines[i] = strip_numbered(&lines[i]).unwrap_or(&lines[i]).to_string();
                } else {
                    let base = strip_numbered(&lines[i])
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| lines[i].clone());
                    lines[i] = format!("{counter}. {base}");
                    counter += 1;
                }
                touched = true;
            }
        }
        LineAction::ToggleBullet | LineAction::ToggleQuote => {
            let p = if action == LineAction::ToggleBullet {
                BULLET_PREFIX
            } else {
                QUOTE_PREFIX
            };
            let idx: Vec<usize> = line_starts
                .iter()
                .enumerate()
                .filter(|(_, (a, b))| *a <= last && *b >= first || (*a >= first && *a <= last))
                .map(|(i, _)| i)
                .collect();
            let all = idx.iter().all(|&i| prefix(&lines[i], p));
            for i in idx {
                if all {
                    lines[i] = lines[i].strip_prefix(p).unwrap_or(&lines[i]).to_string();
                } else if !prefix(&lines[i], p) {
                    lines[i] = format!("{p}{}", lines[i]);
                }
                touched = true;
            }
        }
        LineAction::Indent | LineAction::Outdent => {
            let idx: Vec<usize> = line_starts
                .iter()
                .enumerate()
                .filter(|(_, (a, b))| *a <= last && *b >= first || (*a >= first && *a <= last))
                .map(|(i, _)| i)
                .collect();
            for i in idx {
                if action == LineAction::Indent {
                    lines[i] = format!("{INDENT}{}", lines[i]);
                } else if let Some(rest) = lines[i].strip_prefix(INDENT) {
                    lines[i] = rest.to_string();
                } else if let Some(rest) = lines[i].strip_prefix('\t') {
                    lines[i] = rest.to_string();
                }
                touched = true;
            }
        }
    }
    if !touched {
        return;
    }
    *text = lines.join("\n");
    adjust_spans(spans, &old, text);
    let _ = chars;
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn safe_url(url: &str) -> String {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
    {
        escape_html(trimmed).replace('"', "%22")
    } else if trimmed.contains('@') && !trimmed.contains(' ') {
        format!("mailto:{}", escape_html(trimmed))
    } else {
        format!("https://{}", escape_html(trimmed).replace('"', "%22"))
    }
}

/// Renders inline text between character offsets `[line_start, line_end)` with
/// HTML tags for bold/italic/underline/link spans clipped to that range.
fn render_inline(
    text: &str,
    spans: &[InlineSpan],
    line_start: usize,
    line_end: usize,
) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut cuts = vec![line_start, line_end];
    for span in spans {
        let a = span.start.max(line_start);
        let b = span.end.min(line_end);
        if a < b {
            cuts.push(a);
            cuts.push(b);
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = String::new();
    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a >= b {
            continue;
        }
        let piece: String = chars[a..b].iter().collect();
        let mut inner = escape_html(&piece);
        let is_bold = spans
            .iter()
            .any(|s| matches!(s.style, InlineStyle::Bold) && s.start <= a && a < s.end);
        let is_italic = spans
            .iter()
            .any(|s| matches!(s.style, InlineStyle::Italic) && s.start <= a && a < s.end);
        let is_underline = spans
            .iter()
            .any(|s| matches!(s.style, InlineStyle::Underline) && s.start <= a && a < s.end);
        let link = spans.iter().find_map(|s| {
            if s.start <= a && a < s.end {
                if let InlineStyle::Link(u) = &s.style {
                    return Some(u.clone());
                }
            }
            None
        });
        if let Some(url) = link {
            inner = format!(
                "<a href=\"{}\" target=\"_blank\" style=\"color:#1a73e8;text-decoration:underline;\">{}</a>",
                safe_url(&url),
                inner
            );
        }
        if is_underline {
            inner = format!("<u>{inner}</u>");
        }
        if is_italic {
            inner = format!("<em>{inner}</em>");
        }
        if is_bold {
            inner = format!("<strong>{inner}</strong>");
        }
        out.push_str(&inner);
    }
    out
}

/// Converts the plain compose body plus inline styles into a complete HTML
/// document for multipart/alternative email and Gmail drafts.
pub fn render_html(text: &str, spans: &[InlineSpan]) -> String {
    if text.trim().is_empty() {
        return String::new();
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut body = String::new();
    let mut line_start_char = 0usize;
    let mut i = 0usize;
    while i < lines.len() {
        let raw = lines[i];
        let line_len = raw.chars().count();
        let trimmed = raw.trim_start_matches(' ');
        let indent_chars = raw.chars().count() - trimmed.chars().count();
        let indent_px = (indent_chars / 2).min(8) * 18;
        if trimmed.starts_with(BULLET_PREFIX) {
            body.push_str(&format!(
                "<ul style=\"margin:0 0 12px 0;padding-left:{}px;\">",
                24 + indent_px
            ));
            while i < lines.len() {
                let l = lines[i];
                let t = l.trim_start_matches(' ');
                if t.strip_prefix(BULLET_PREFIX).is_none() {
                    break;
                }
                let start = line_start_char + (l.chars().count() - t.chars().count()) + 2;
                let end = line_start_char + l.chars().count();
                body.push_str(&format!(
                    "<li style=\"margin:0 0 4px 0;line-height:1.55;\">{}</li>",
                    render_inline(text, spans, start, end)
                ));
                line_start_char += l.chars().count() + 1;
                i += 1;
            }
            body.push_str("</ul>");
            continue;
        }
        if strip_numbered(trimmed).is_some() {
            body.push_str(&format!(
                "<ol style=\"margin:0 0 12px 0;padding-left:{}px;\">",
                24 + indent_px
            ));
            while i < lines.len() {
                let l = lines[i];
                let t = l.trim_start_matches(' ');
                let Some(rest) = strip_numbered(t) else {
                    break;
                };
                let start = line_start_char + (l.chars().count() - rest.chars().count());
                let end = line_start_char + l.chars().count();
                body.push_str(&format!(
                    "<li style=\"margin:0 0 4px 0;line-height:1.55;\">{}</li>",
                    render_inline(text, spans, start, end)
                ));
                line_start_char += l.chars().count() + 1;
                i += 1;
            }
            body.push_str("</ol>");
            continue;
        }
        if trimmed.starts_with(QUOTE_PREFIX) {
            body.push_str(&format!(
                "<blockquote style=\"margin:0 0 12px 0;padding-left:{}px;border-left:2px solid #dadce0;color:#5f6368;\">",
                12 + indent_px
            ));
            let mut first = true;
            while i < lines.len() {
                let l = lines[i];
                let t = l.trim_start_matches(' ');
                let Some(item) = t.strip_prefix(QUOTE_PREFIX) else {
                    break;
                };
                if !first {
                    body.push_str("<br>");
                }
                first = false;
                let start = line_start_char + (l.chars().count() - t.chars().count()) + 2;
                let end = line_start_char + l.chars().count();
                body.push_str(&format!(
                    "<span style=\"line-height:1.55;\">{}</span>",
                    render_inline(text, spans, start, end)
                ));
                let _ = item;
                line_start_char += l.chars().count() + 1;
                i += 1;
            }
            body.push_str("</blockquote>");
            continue;
        }
        let start = line_start_char + indent_chars;
        let end = line_start_char + raw.chars().count();
        if trimmed.trim().is_empty() {
            body.push_str("<div style=\"height:14px;\"><br></div>");
        } else {
            body.push_str(&format!(
                "<p style=\"margin:0 0 12px 0;line-height:1.55;padding-left:{}px;\">{}</p>",
                indent_px,
                render_inline(text, spans, start, end)
            ));
        }
        line_start_char += line_len + 1;
        i += 1;
    }
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"></head><body style=\"margin:0;padding:0;background:#ffffff;\"><div style=\"font-family:Roboto,Arial,Helvetica,sans-serif;font-size:14px;line-height:1.55;color:#202124;word-wrap:break-word;\">{body}</div></body></html>"
    )
}

/// Extracts a bare email address from `Name <addr>` or a plain address.
pub fn email_address(item: &str) -> &str {
    let item = item.trim();
    if let Some(open) = item.rfind('<') {
        if let Some(close) = item[open + 1..].find('>') {
            return item[open + 1..open + 1 + close].trim();
        }
    }
    item
}

/// Checks that an address looks deliverable: local@domain.tld with no spaces.
pub fn valid_email(item: &str) -> bool {
    let addr = email_address(item);
    if addr.is_empty() || addr.contains(char::is_whitespace) {
        return false;
    }
    let Some((user, host)) = addr.split_once('@') else {
        return false;
    };
    if user.is_empty() || host.is_empty() || host.contains('@') {
        return false;
    }
    if !host.contains('.') || host.starts_with('.') || host.ends_with('.') {
        return false;
    }
    let ok_char = |c: char| c.is_ascii_alphanumeric() || "-._%+".contains(c);
    user.chars().all(ok_char)
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
}

pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}
