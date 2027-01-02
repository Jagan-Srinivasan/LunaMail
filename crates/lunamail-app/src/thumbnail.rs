//! Gmail-style previews of received attachments.
//!
//! Attachments are untrusted files, and release builds abort on any panic, so
//! they are parsed in a short-lived child process (`lunamail --thumbnail KIND`):
//! a malformed file can only cost its own preview, never the running app.

use base64::Engine;
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Largest attachment downloaded just to draw a preview.
pub const MAX_BYTES: u64 = 10 * 1024 * 1024;
const MAX_XML: u64 = 4 * 1024 * 1024;
const WIDTH: f32 = 400.0;
const MAX_SIDE: f32 = 800.0;
pub const GRID_ROWS: usize = 12;
pub const GRID_COLS: usize = 5;
const TEXT_LINES: usize = 28;
const LINE_CHARS: usize = 90;
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Sheet,
    Doc,
    Image,
}

impl Kind {
    /// The kind of file, from its name first and its MIME type second.
    pub fn of(filename: &str, mime: &str) -> Option<Kind> {
        let ext = extension(filename);
        let by_name = match ext.as_str() {
            "pdf" => Some(Kind::Pdf),
            "xlsx" | "xlsm" | "xls" | "ods" | "csv" | "tsv" => Some(Kind::Sheet),
            "docx" | "odt" | "txt" => Some(Kind::Doc),
            "png" | "jpg" | "jpeg" | "gif" | "webp" => Some(Kind::Image),
            _ => None,
        };
        by_name.or_else(|| match mime.to_ascii_lowercase().as_str() {
            "application/pdf" => Some(Kind::Pdf),
            "text/csv" => Some(Kind::Sheet),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp" => Some(Kind::Image),
            _ => None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Pdf => "pdf",
            Kind::Sheet => "sheet",
            Kind::Doc => "doc",
            Kind::Image => "image",
        }
    }

    fn parse(name: &str) -> Option<Kind> {
        [Kind::Pdf, Kind::Sheet, Kind::Doc, Kind::Image].into_iter().find(|k| k.name() == name)
    }
}

fn extension(filename: &str) -> String {
    filename.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Preview {
    /// A picture: PDF first page or an image. PNG, base64.
    Picture(String),
    /// Top-left cells of the first worksheet.
    Grid(Vec<Vec<String>>),
    /// First paragraphs of a document.
    Text(Vec<String>),
}

impl Preview {
    pub fn png(&self) -> Option<Vec<u8>> {
        match self {
            Preview::Picture(b64) => base64::engine::general_purpose::STANDARD.decode(b64).ok(),
            _ => None,
        }
    }
}

fn picture(image: image::RgbaImage) -> Result<Preview, String> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(Preview::Picture(base64::engine::general_purpose::STANDARD.encode(out.into_inner())))
}

/// Parses the file. Only call this inside the child process (or tests).
pub fn generate(kind: Kind, filename: &str, bytes: Vec<u8>) -> Result<Preview, String> {
    match kind {
        Kind::Pdf => pdf(bytes),
        Kind::Image => {
            let mut reader = image::ImageReader::new(Cursor::new(bytes))
                .with_guessed_format()
                .map_err(|e| e.to_string())?;
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(128 * 1024 * 1024);
            reader.limits(limits);
            let full = reader.decode().map_err(|e| e.to_string())?;
            picture(full.thumbnail(WIDTH as u32, MAX_SIDE as u32).to_rgba8())
        }
        Kind::Sheet => match extension(filename).as_str() {
            "csv" => Ok(delimited(&bytes, ',')),
            "tsv" => Ok(delimited(&bytes, '\t')),
            _ => workbook(bytes),
        },
        Kind::Doc => match extension(filename).as_str() {
            "txt" => Ok(Preview::Text(clip_lines(
                String::from_utf8_lossy(&bytes[..bytes.len().min(16 * 1024)]).lines(),
            ))),
            "odt" => document(bytes, "content.xml"),
            _ => document(bytes, "word/document.xml"),
        },
    }
}

fn pdf(bytes: Vec<u8>) -> Result<Preview, String> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::hayro_syntax::Pdf;
    use hayro::vello_cpu::color::palette::css::WHITE;
    use hayro::{render, PixmapSettings, RenderCache, RenderSettings};

    let pdf = Pdf::new(bytes).map_err(|_| "unreadable or password-protected PDF".to_string())?;
    let page = pdf.pages().first().ok_or("PDF has no pages")?;
    let (w, h) = page.render_dimensions();
    if !(w >= 1.0 && h >= 1.0) {
        return Err("PDF page has no size".into());
    }
    let scale = (WIDTH / w).min(MAX_SIDE / h);
    let pixmap = render(
        page,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
    );
    let image = image::RgbaImage::from_raw(
        pixmap.width() as u32,
        pixmap.height() as u32,
        pixmap.data_as_u8_slice().to_vec(),
    )
    .ok_or("PDF raster has an unexpected size")?;
    picture(image)
}

fn clip(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

fn clip_lines<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<String> {
    lines.take(TEXT_LINES).map(|l| clip(l.trim_end(), LINE_CHARS)).collect()
}

/// CSV/TSV, including quoted fields.
fn delimited(bytes: &[u8], separator: char) -> Preview {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(64 * 1024)]);
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == separator && !quoted => row.push(clip(&std::mem::take(&mut cell), 24)),
            '\n' if !quoted => {
                row.push(clip(&std::mem::take(&mut cell), 24));
                row.truncate(GRID_COLS);
                rows.push(std::mem::take(&mut row));
                if rows.len() == GRID_ROWS {
                    return Preview::Grid(rows);
                }
            }
            '\r' => {}
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(clip(&cell, 24));
        row.truncate(GRID_COLS);
        rows.push(row);
    }
    Preview::Grid(rows)
}

fn workbook(bytes: Vec<u8>) -> Result<Preview, String> {
    use calamine::{open_workbook_auto_from_rs, Reader};
    let mut book = open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let range = book
        .worksheet_range_at(0)
        .ok_or("workbook has no sheets")?
        .map_err(|e| e.to_string())?;
    let rows = range
        .rows()
        .take(GRID_ROWS)
        .map(|r| r.iter().take(GRID_COLS).map(|c| clip(&c.to_string(), 24)).collect())
        .collect();
    Ok(Preview::Grid(rows))
}

/// Paragraph text of a DOCX or ODT body.
fn document(bytes: Vec<u8>, part: &str) -> Result<Preview, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut xml = Vec::new();
    archive
        .by_name(part)
        .map_err(|e| e.to_string())?
        .take(MAX_XML)
        .read_to_end(&mut xml)
        .map_err(|e| e.to_string())?;
    Ok(Preview::Text(paragraphs(&String::from_utf8_lossy(&xml))))
}

fn paragraphs(xml: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    // DOCX keeps visible text in <w:t>; ODT keeps it directly in <text:*>.
    let mut visible = false;
    for (i, piece) in xml.split('<').enumerate() {
        let (tag, text) = if i == 0 { ("", piece) } else { piece.split_once('>').unwrap_or((piece, "")) };
        let closing = tag.starts_with('/');
        let name = tag.trim_start_matches('/').split([' ', '/']).next().unwrap_or("");
        match name {
            "w:t" => visible = !closing && !tag.ends_with('/'),
            "text:p" | "text:h" => visible = !closing && !tag.ends_with('/'),
            "w:tab" | "text:tab" => line.push(' '),
            "text:s" => line.push(' '),
            _ => {}
        }
        if closing && matches!(name, "w:p" | "text:p" | "text:h") {
            lines.push(clip(line.trim(), LINE_CHARS * 3));
            line.clear();
            if lines.len() >= TEXT_LINES {
                break;
            }
        }
        if visible && line.len() < LINE_CHARS * 12 {
            line.push_str(
                &text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
                    .replace("&apos;", "'").replace("&amp;", "&"),
            );
        }
    }
    lines
}

/// Entry point of the child process: file on stdin, preview JSON on stdout.
pub fn child(kind: &str, filename: &str) -> bool {
    let Some(kind) = Kind::parse(kind) else { return false };
    let mut bytes = Vec::new();
    if std::io::stdin().take(MAX_BYTES + 1).read_to_end(&mut bytes).is_err() {
        return false;
    }
    let Ok(preview) = generate(kind, filename, bytes) else { return false };
    serde_json::to_writer(std::io::stdout(), &preview).is_ok()
}

/// Runs the child process and waits for its preview. Blocking.
pub fn in_child(kind: Kind, filename: &str, bytes: Vec<u8>) -> Option<Preview> {
    let mut command = Command::new(std::env::current_exe().ok()?);
    command
        .arg("--thumbnail")
        .arg(kind.name())
        .arg(format!("file.{}", extension(filename)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&bytes);
    });
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        out
    });
    let started = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if started.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let _ = writer.join();
    let out = reader.join().ok()?;
    ok.then(|| serde_json::from_slice(&out).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zipped(name: &str, body: &str) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(body.as_bytes()).unwrap();
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn kinds_come_from_name_then_mime() {
        assert_eq!(Kind::of("A.PDF", "application/octet-stream"), Some(Kind::Pdf));
        assert_eq!(Kind::of("b.xlsx", ""), Some(Kind::Sheet));
        assert_eq!(Kind::of("c.docx", ""), Some(Kind::Doc));
        assert_eq!(Kind::of("noext", "application/pdf"), Some(Kind::Pdf));
        assert_eq!(Kind::of("d.zip", "application/zip"), None);
    }

    #[test]
    fn docx_paragraphs_are_extracted() {
        let xml = r#"<w:document><w:body><w:p><w:r><w:t>Hello </w:t></w:r><w:r><w:t xml:space="preserve">R&amp;D</w:t></w:r></w:p><w:p><w:pPr/><w:r><w:instrText>HIDDEN</w:instrText><w:t>Second</w:t></w:r></w:p></w:body></w:document>"#;
        let Preview::Text(lines) = generate(Kind::Doc, "a.docx", zipped("word/document.xml", xml)).unwrap() else { panic!() };
        assert_eq!(lines, ["Hello R&D", "Second"]);
    }

    #[test]
    fn csv_quotes_and_limits() {
        let mut csv = String::from("\"a,b\",\"say \"\"hi\"\"\",3,4,5,6\r\n");
        csv.push_str(&"x,y\n".repeat(50));
        let Preview::Grid(rows) = generate(Kind::Sheet, "a.csv", csv.into_bytes()).unwrap() else { panic!() };
        assert_eq!(rows.len(), GRID_ROWS);
        assert_eq!(rows[0], ["a,b", "say \"hi\"", "3", "4", "5"]);
    }

    #[test]
    fn broken_files_are_errors() {
        for (kind, name) in [(Kind::Pdf, "a.pdf"), (Kind::Sheet, "a.xlsx"), (Kind::Doc, "a.docx"), (Kind::Image, "a.png")] {
            assert!(generate(kind, name, b"not a real file".to_vec()).is_err(), "{name}");
        }
    }
}
