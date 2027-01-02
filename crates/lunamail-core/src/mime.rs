//! Turns Gmail API message payloads into LunaMail models, and builds RFC 2822
//! messages for the Gmail send/drafts endpoints.

use crate::models::{Address, AttachmentMeta, InlinePart, MessageFull};
use base64::Engine;
use mailparse::MailHeaderMap;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GmailMessage {
    pub id: String,
    #[serde(rename = "threadId")]
    pub thread_id: String,
    #[serde(rename = "labelIds", default)]
    pub label_ids: Vec<String>,
    #[serde(default)]
    pub snippet: String,
    #[serde(rename = "internalDate", default)]
    pub internal_date: Option<String>,
    #[serde(default)]
    pub payload: Option<Payload>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct Payload {
    #[serde(rename = "partId", default)]
    pub part_id: String,
    #[serde(rename = "mimeType", default)]
    pub mime_type: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub headers: Vec<Header>,
    #[serde(default)]
    pub body: Body,
    #[serde(default)]
    pub parts: Vec<Payload>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct Header {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct Body {
    #[serde(rename = "attachmentId")]
    pub attachment_id: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub data: Option<String>,
}

fn b64url_decode(data: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(data.trim_end_matches('='))
        .ok()
}

pub fn b64url_encode(data: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

fn header<'a>(payload: &'a Payload, name: &str) -> Option<&'a str> {
    payload
        .headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

/// Parses an address header list ("Ada <ada@example.com>, bob@example.com").
pub fn parse_addresses(value: &str) -> Vec<Address> {
    let mut out = Vec::new();
    let Ok(list) = mailparse::addrparse(value) else {
        return out;
    };
    let mut push = |single: &mailparse::SingleInfo| {
        out.push(Address {
            name: single
                .display_name
                .as_deref()
                .unwrap_or("")
                .trim()
                .trim_matches('"')
                .to_string(),
            email: single.addr.trim().to_string(),
        });
    };
    for addr in list.iter() {
        match addr {
            mailparse::MailAddr::Single(single) => push(single),
            mailparse::MailAddr::Group(group) => {
                for single in &group.addrs {
                    push(single);
                }
            }
        }
    }
    out
}

/// Decodes a text part. Valid UTF-8 is taken as is; anything else is read with
/// the charset the part declares.
fn decode_text(payload: &Payload, bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    let label = header(payload, "Content-Type")
        .and_then(|v| mailparse::parse_content_type(v).params.get("charset").cloned());
    match label.and_then(|l| charset::Charset::for_label(l.as_bytes())) {
        Some(cs) => cs.decode(bytes).0.into_owned(),
        None => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Body parts that Gmail left out of the payload because of their size, as
/// attachment ids still to be downloaded.
pub(crate) fn deferred_bodies(payload: &mut Payload) -> Vec<&mut Body> {
    let mime = payload.mime_type.to_ascii_lowercase();
    let attached = header(payload, "Content-Disposition")
        .is_some_and(|d| d.to_ascii_lowercase().contains("attachment"));
    let mut out = Vec::new();
    if (mime == "text/html" || mime == "text/plain")
        && payload.filename.trim().is_empty()
        && !attached
        && payload.body.data.is_none()
        && payload.body.attachment_id.is_some()
    {
        out.push(&mut payload.body);
    }
    // Forwarded messages are attachments, not part of this body.
    if !mime.starts_with("message/") {
        for part in &mut payload.parts {
            out.extend(deferred_bodies(part));
        }
    }
    out
}

fn collect_bodies(payload: &Payload, text: &mut String, html: &mut String) {
    collect_bodies_inner(payload, text, html, false);
}

fn collect_bodies_inner(payload: &Payload, text: &mut String, html: &mut String, embedded: bool) {
    // Use the canonical body parts as-is. Never concatenate multiple HTML or
    // plain parts: that corrupts document structure and mixes in quoted/forwarded
    // messages or attached text files.
    let mime = payload.mime_type.to_ascii_lowercase();
    let filename = payload.filename.trim();
    let is_named = !filename.is_empty();
    let disp = header(payload, "Content-Disposition")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let is_attachment_disp = disp.contains("attachment");
    let child_embedded = embedded
        || mime.starts_with("message/rfc822")
        || mime == "multipart/digest";

    if !embedded && !is_named && !is_attachment_disp {
        if mime == "text/plain" && text.is_empty() {
            if let Some(data) = &payload.body.data {
                if let Some(bytes) = b64url_decode(data) {
                    text.push_str(&decode_text(payload, &bytes));
                }
            }
        } else if mime == "text/html" && html.is_empty() {
            if let Some(data) = &payload.body.data {
                if let Some(bytes) = b64url_decode(data) {
                    html.push_str(&decode_text(payload, &bytes));
                }
            }
        }
    }
    for part in &payload.parts {
        if !text.is_empty() && !html.is_empty() && !child_embedded {
            // Only embedded parts might still hold a body if both are empty,
            // but here we already have canonical text + HTML.
            if !embedded {
                break;
            }
        }
        collect_bodies_inner(part, text, html, child_embedded);
    }
}

fn normalize_content_id(value: &str) -> String {
    value.trim().trim_matches('<').trim_matches('>').trim().to_string()
}

fn collect_attachments(payload: &Payload, message_id: &str, out: &mut Vec<AttachmentMeta>) {
    let filename = payload.filename.trim().to_string();
    let mime = if payload.mime_type.is_empty() {
        "application/octet-stream".to_string()
    } else {
        payload.mime_type.clone()
    };
    let content_id = header(payload, "Content-ID")
        .or_else(|| header(payload, "X-Attachment-Id"))
        .map(normalize_content_id)
        .unwrap_or_default();
    let disp = header(payload, "Content-Disposition")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let inline = disp.contains("inline") || (!content_id.is_empty() && !disp.contains("attachment"));
    let has_data = payload.body.attachment_id.is_some() || payload.body.data.is_some() || payload.body.size.unwrap_or(0) > 0;
    let is_image = mime.to_ascii_lowercase().starts_with("image/");

    // Keep downloadable attachments and inline/CID parts needed for HTML rendering.
    let should_keep = has_data && (!filename.is_empty() || !content_id.is_empty() || (inline && is_image) || disp.contains("attachment"));
    if should_keep {
        if let Some(att_id) = &payload.body.attachment_id {
            out.push(AttachmentMeta {
                message_id: message_id.to_string(),
                attachment_id: att_id.clone(),
                filename: if filename.is_empty() && !content_id.is_empty() {
                    format!("inline-{}", content_id.replace(|c: char| !c.is_ascii_alphanumeric(), "_"))
                } else {
                    filename
                },
                mime,
                size: payload.body.size.unwrap_or(0),
                part_id: payload.part_id.clone(),
                content_id,
                inline,
            });
        }
    }
    for child in &payload.parts {
        collect_attachments(child, message_id, out);
    }
}

pub fn collect_inline_data(payload: &Payload, out: &mut Vec<(String, String, Vec<u8>)>) {
    // (content_id, mime, bytes) for parts that have inline body.data (no attachmentId).
    let mime = if payload.mime_type.is_empty() { "application/octet-stream".to_string() } else { payload.mime_type.clone() };
    let content_id = header(payload, "Content-ID")
        .or_else(|| header(payload, "X-Attachment-Id"))
        .map(normalize_content_id)
        .unwrap_or_default();
    if !content_id.is_empty() {
        if let Some(data) = &payload.body.data {
            if let Some(bytes) = b64url_decode(data) {
                if !bytes.is_empty() {
                    out.push((content_id, mime, bytes));
                }
            }
        }
    }
    for child in &payload.parts {
        collect_inline_data(child, out);
    }
}

/// Removes all occurrences of a `<start>...<end>` block, case-insensitively.
fn strip_block_ci(input: &str, start: &str, end: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while pos < input.len() {
        let Some(rel) = lower[pos..].find(start) else {
            out.push_str(&input[pos..]);
            break;
        };
        let s = pos + rel;
        out.push_str(&input[pos..s]);
        let after = s + start.len();
        match lower[after..].find(end) {
            Some(e) => pos = after + e + end.len(),
            None => break,
        }
    }
    out
}

/// Keeps inline tags for html2text but turns block boundaries into newlines and
/// removes comments (including MSO conditional comments), `<style>` and `<script>`.
fn clean_html(html: &str) -> String {
    let mut s = html.replace('\r', "");
    s = strip_block_ci(&s, "<!--", "-->");
    s = strip_block_ci(&s, "<style", "</style>");
    s = strip_block_ci(&s, "<script", "</script>");
    s = strip_block_ci(&s, "<head", "</head>");
    s = strip_block_ci(&s, "<title", "</title>");

    let block_names = [
        "p", "div", "tr", "li", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "table",
        "section", "article", "header", "footer", "ul", "ol",
    ];
    let mut out = String::with_capacity(s.len() + 64);
    let mut i = 0usize;
    while i < s.len() {
        let Some(rel) = s[i..].find('<') else {
            out.push_str(&s[i..]);
            break;
        };
        let start = i + rel;
        out.push_str(&s[i..start]);
        let Some(gt) = s[start..].find('>') else {
            out.push_str(&s[start..]);
            break;
        };
        let end = start + gt + 1;
        let tag = &s[start..end];
        let inner = tag
            .trim_start_matches('<')
            .trim_end_matches('>')
            .trim()
            .to_ascii_lowercase();
        let (closing, body) = match inner.strip_prefix('/') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, inner.as_str()),
        };
        let name: String = body
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        let is_br = !closing && name == "br";
        let is_block = block_names.contains(&name.as_str());
        if is_br || is_block {
            out.push('\n');
        } else {
            out.push_str(tag);
        }
        i = end;
    }
    out
}

fn plain_fallback(cleaned: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in cleaned.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

pub fn html_to_text(html: &str) -> String {
    let cleaned = clean_html(html);
    let raw = match std::panic::catch_unwind(|| html2text::from_read(cleaned.as_bytes(), 100)) {
        Ok(text) => text,
        Err(_) => plain_fallback(&cleaned),
    };
    // Normalize whitespace: trim lines and collapse runs of blank lines.
    let mut lines: Vec<String> = Vec::new();
    let mut blank_streak = 0usize;
    for line in raw.replace('\u{a0}', " ").lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            blank_streak += 1;
            if blank_streak > 1 {
                continue;
            }
        } else {
            blank_streak = 0;
        }
        lines.push(trimmed.to_string());
    }
    while lines.last().map(|l| l.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    lines.join("\n")
}

pub fn message_from_api(msg: &GmailMessage, account_id: &str) -> MessageFull {
    let payload = msg.payload.clone().unwrap_or_default();
    let mut text = String::new();
    let mut html = String::new();
    collect_bodies(&payload, &mut text, &mut html);
    if text.trim().is_empty() && !html.trim().is_empty() {
        text = html_to_text(&html);
    }
    let mut attachments = Vec::new();
    collect_attachments(&payload, &msg.id, &mut attachments);
    let mut inline_data = Vec::new();
    collect_inline_data(&payload, &mut inline_data);
    let inline_parts = inline_data
        .into_iter()
        .filter(|(cid, _mime, bytes)| !cid.is_empty() && bytes.iter().any(|b| *b != 0))
        .map(|(content_id, mime, bytes)| InlinePart {
            content_id,
            mime,
            data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        })
        .collect();

    let date_ms = msg
        .internal_date
        .as_deref()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());

    let from = parse_addresses(header(&payload, "From").unwrap_or(""))
        .into_iter()
        .next()
        .unwrap_or_else(|| Address::new("", "Unknown sender"));

    MessageFull {
        id: msg.id.clone(),
        thread_id: msg.thread_id.clone(),
        account_id: account_id.to_string(),
        subject: header(&payload, "Subject").unwrap_or("").to_string(),
        from,
        to: parse_addresses(header(&payload, "To").unwrap_or("")),
        cc: parse_addresses(header(&payload, "Cc").unwrap_or("")),
        bcc: parse_addresses(header(&payload, "Bcc").unwrap_or("")),
        date: date_ms,
        body_text: text.trim().to_string(),
        body_html: if html.trim().is_empty() { None } else { Some(html) },
        attachments,
        inline_parts,
        label_ids: msg.label_ids.clone(),
        snippet: msg.snippet.clone(),
        message_id_header: header(&payload, "Message-ID")
            .or_else(|| header(&payload, "Message-Id"))
            .unwrap_or("")
            .to_string(),
        references: header(&payload, "References").unwrap_or("").to_string(),
        list_unsubscribe: header(&payload, "List-Unsubscribe").unwrap_or("").to_string(),
        unread: msg.label_ids.iter().any(|l| l == "UNREAD"),
        starred: msg.label_ids.iter().any(|l| l == "STARRED"),
    }
}

#[derive(Debug, Clone, Default)]
pub struct OutgoingAttachment {
    pub filename: String,
    pub mime: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct OutgoingMessage {
    pub from: Address,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub bcc: Vec<Address>,
    pub subject: String,
    pub body: String,
    /// When present, the message is sent as multipart/alternative with a
    /// text/plain fallback and this text/html body.
    pub body_html: Option<String>,
    pub in_reply_to: String,
    pub references: String,
    pub attachments: Vec<OutgoingAttachment>,
}

/// RFC 2047 encoded-word for header text that is not plain ASCII.
fn encode_header(value: &str) -> String {
    if value.is_ascii() && !value.contains('\n') && !value.contains('\r') {
        return value.to_string();
    }
    format!("=?UTF-8?B?{}?=", base64::engine::general_purpose::STANDARD.encode(value.as_bytes()))
}

fn wrap_base64(data: &[u8]) -> String {
    let encoded = base64::engine::general_purpose::STANDARD.encode(data);
    let mut out = String::with_capacity(encoded.len() + encoded.len() / 76 * 2);
    for chunk in encoded.as_bytes().chunks(76) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or(""));
        out.push_str("\r\n");
    }
    out
}

fn sanitize_header(value: &str) -> String {
    value.replace(['\r', '\n'], " ").trim().to_string()
}

/// Builds a complete RFC 2822 message. Text bodies use base64 content transfer
/// encoding. An HTML body produces multipart/alternative (plain + HTML), and
/// attachments wrap the body in multipart/mixed.
pub fn build_raw_message(msg: &OutgoingMessage) -> Vec<u8> {
    let mut out = String::new();
    let addr_list = |list: &[Address]| list.iter().map(|a| a.label()).collect::<Vec<_>>().join(", ");

    if !msg.to.is_empty() {
        out.push_str(&format!("To: {}\r\n", addr_list(&msg.to)));
    }
    if !msg.cc.is_empty() {
        out.push_str(&format!("Cc: {}\r\n", addr_list(&msg.cc)));
    }
    if !msg.bcc.is_empty() {
        out.push_str(&format!("Bcc: {}\r\n", addr_list(&msg.bcc)));
    }
    out.push_str(&format!("Subject: {}\r\n", encode_header(&sanitize_header(&msg.subject))));
    if !msg.in_reply_to.is_empty() {
        out.push_str(&format!("In-Reply-To: {}\r\n", sanitize_header(&msg.in_reply_to)));
    }
    if !msg.references.is_empty() {
        out.push_str(&format!("References: {}\r\n", sanitize_header(&msg.references)));
    }
    out.push_str("MIME-Version: 1.0\r\n");
    out.push_str("X-Mailer: LunaMail\r\n");

    let boundary = format!("lunamail-{}", uuid::Uuid::new_v4().simple());
    let alt_boundary = format!("lunamail-alt-{}", uuid::Uuid::new_v4().simple());
    // "[image: name]" in the text places that attachment inside the HTML body.
    let mut rich = msg.body_html.clone();
    let mut inline = std::collections::HashMap::new();
    if let Some(h) = rich.as_mut() {
        for (i, att) in msg.attachments.iter().enumerate() {
            let name = att.filename.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            let marker = format!("[image: {name}]");
            if h.contains(&marker) {
                let cid = format!("inline{i}@lunamail");
                *h = h.replace(&marker, &format!("<img src=\"cid:{cid}\" style=\"max-width:100%\">"));
                inline.insert(i, cid);
            }
        }
    }
    let html = rich.as_deref().filter(|h| !h.trim().is_empty());
    let mut plain = msg.body.clone();
    for i in inline.keys() {
        plain = plain.replace(&format!("[image: {}]", msg.attachments[*i].filename), "(image)");
    }
    let mut body_part = String::new();
    if let Some(html) = html {
        body_part.push_str(&format!(
            "Content-Type: multipart/alternative; boundary=\"{alt_boundary}\"\r\n\r\n"
        ));
        body_part.push_str(&format!("--{alt_boundary}\r\n"));
        body_part.push_str("Content-Type: text/plain; charset=UTF-8\r\n");
        body_part.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
        body_part.push_str(&wrap_base64(plain.as_bytes()));
        body_part.push_str("\r\n");
        body_part.push_str(&format!("--{alt_boundary}\r\n"));
        body_part.push_str("Content-Type: text/html; charset=UTF-8\r\n");
        body_part.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
        body_part.push_str(&wrap_base64(html.as_bytes()));
        body_part.push_str("\r\n");
        body_part.push_str(&format!("--{alt_boundary}--\r\n"));
    } else {
        body_part.push_str("Content-Type: text/plain; charset=UTF-8\r\n");
        body_part.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
        body_part.push_str(&wrap_base64(plain.as_bytes()));
    }
    if msg.attachments.is_empty() {
        out.push_str(&body_part);
    } else {
        out.push_str(&format!(
            "Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n"
        ));
        out.push_str(&format!("--{boundary}\r\n"));
        out.push_str(&body_part);
        if !body_part.ends_with("\r\n") {
            out.push_str("\r\n");
        }
        for (i, att) in msg.attachments.iter().enumerate() {
            let mime = if att.mime.is_empty() {
                mime_guess::from_path(&att.filename)
                    .first_or_octet_stream()
                    .to_string()
            } else {
                att.mime.clone()
            };
            let name = sanitize_header(&att.filename).replace('"', "'");
            out.push_str(&format!("--{boundary}\r\n"));
            out.push_str(&format!(
                "Content-Type: {mime}; name=\"{}\"\r\n",
                encode_header(&name)
            ));
            out.push_str("Content-Transfer-Encoding: base64\r\n");
            let disposition = match inline.get(&i) {
                Some(cid) => {
                    out.push_str(&format!("Content-ID: <{cid}>\r\n"));
                    "inline"
                }
                None => "attachment",
            };
            out.push_str(&format!(
                "Content-Disposition: {disposition}; filename=\"{}\"\r\n\r\n",
                encode_header(&name)
            ));
            out.push_str(&wrap_base64(&att.data));
            out.push_str("\r\n");
        }
        out.push_str(&format!("--{boundary}--\r\n"));
    }
    out.into_bytes()
}

pub fn raw_message_b64(msg: &OutgoingMessage) -> String {
    b64url_encode(&build_raw_message(msg))
}

/// Finds a body part from a raw RFC 2822 message (used by tests and imported .eml).
pub fn parse_raw_message(raw: &[u8], account_id: &str) -> Option<MessageFull> {
    let parsed = mailparse::parse_mail(raw).ok()?;
    let subject = parsed.headers.get_first_value("Subject").unwrap_or_default();
    let from = parse_addresses(&parsed.headers.get_first_value("From").unwrap_or_default())
        .into_iter()
        .next()
        .unwrap_or_else(|| Address::new("", "Unknown sender"));
    let message_id = parsed.headers.get_first_value("Message-ID").unwrap_or_default();
    Some(MessageFull {
        id: message_id.clone(),
        thread_id: message_id.clone(),
        account_id: account_id.to_string(),
        subject,
        from,
        to: parse_addresses(&parsed.headers.get_first_value("To").unwrap_or_default()),
        cc: parse_addresses(&parsed.headers.get_first_value("Cc").unwrap_or_default()),
        bcc: Vec::new(),
        date: chrono::Utc::now().timestamp_millis(),
        body_text: parsed.get_body().unwrap_or_default(),
        body_html: None,
        attachments: Vec::new(),
        inline_parts: Vec::new(),
        label_ids: Vec::new(),
        snippet: String::new(),
        message_id_header: message_id,
        references: parsed.headers.get_first_value("References").unwrap_or_default(),
        list_unsubscribe: parsed.headers.get_first_value("List-Unsubscribe").unwrap_or_default(),
        unread: false,
        starred: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_addresses() {
        let list = parse_addresses("Ada Lovelace <ada@example.com>, \"Bob\" <bob@example.com>, carol@example.com");
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].name, "Ada Lovelace");
        assert_eq!(list[0].email, "ada@example.com");
        assert_eq!(list[2].email, "carol@example.com");
    }

    #[test]
    fn builds_plain_message() {
        let msg = OutgoingMessage {
            from: Address::new("Luna", "luna@example.com"),
            to: vec![Address::new("Ada", "ada@example.com")],
            subject: "Hello ✨".into(),
            body: "Hi there!\nSecond line.".into(),
            ..Default::default()
        };
        let raw = String::from_utf8(build_raw_message(&msg)).unwrap();
        assert!(raw.contains("To: Ada <ada@example.com>"));
        assert!(raw.contains("Subject: =?UTF-8?B?"));
        assert!(raw.contains("Content-Type: text/plain; charset=UTF-8"));
        assert!(raw.contains("X-Mailer: LunaMail"));
    }

    #[test]
    fn builds_multipart_with_attachment() {
        let msg = OutgoingMessage {
            to: vec![Address::new("", "ada@example.com")],
            subject: "File".into(),
            body: "See attached".into(),
            attachments: vec![OutgoingAttachment {
                filename: "note.txt".into(),
                mime: "text/plain".into(),
                data: b"hello".to_vec(),
            }],
            ..Default::default()
        };
        let raw = String::from_utf8(build_raw_message(&msg)).unwrap();
        assert!(raw.contains("multipart/mixed; boundary=\"lunamail-"));
        assert!(raw.contains("Content-Disposition: attachment; filename=\"note.txt\""));
        assert!(raw.ends_with("--\r\n"));
    }

    #[test]
    fn html_to_text_strips_comments_and_style() {
        let html = r#"<html><head><style>p{margin:0;color:red}</style><title>Ignore</title></head><body>
            <!--[if !mso]><!--><p>Keep track of your Google Account data</p><!--<![endif]-->
            <!--[if false]><!--><p>Second line</p><!--<![endif]-->
            <div>Third<br>line</div><script>alert(1)</script></body></html>"#;
        let text = html_to_text(html);
        assert!(!text.contains("<!--"), "comments leaked: {text}");
        assert!(!text.contains("margin"), "style leaked: {text}");
        assert!(!text.contains("alert"), "script leaked: {text}");
        assert!(!text.contains("Ignore"), "title leaked: {text}");
        assert!(text.contains("Keep track of your Google Account data"));
        assert!(text.contains("Second line"));
        assert!(text.contains("Third"));
        assert!(text.contains("line"));
    }

    #[test]
    fn multipart_related_html_and_cid_inline() {
        let msg: GmailMessage = serde_json::from_value(serde_json::json!({
            "id": "m2", "threadId": "t2", "labelIds": ["INBOX"], "snippet": "Hi",
            "internalDate": "1700000000000",
            "payload": {
                "mimeType": "multipart/alternative",
                "headers": [{"name": "Subject", "value": "Security alert"}],
                "parts": [
                    {"mimeType": "text/plain", "body": {"data": b64url_encode(b"Plain fallback")}},
                    {"mimeType": "multipart/related", "parts": [
                        {"mimeType": "text/html", "body": {"data": b64url_encode(b"<html><body><img src=\"cid:logo@x\"></body></html>")}},
                        {"mimeType": "image/png", "filename": "logo.png",
                         "headers": [{"name": "Content-ID", "value": "<logo@x>"}, {"name": "Content-Disposition", "value": "inline"}],
                         "body": {"attachmentId": "att-inline", "size": 42}}
                    ]}
                ]
            }
        })).unwrap();
        let parsed = message_from_api(&msg, "acct");
        let html = parsed.body_html.expect("html part");
        assert!(html.contains("cid:logo@x"), "{html}");
        assert_eq!(parsed.body_text, "Plain fallback");
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].content_id, "logo@x");
        assert!(parsed.attachments[0].inline);
    }

    #[test]
    fn decodes_gmail_payload() {
        let msg: GmailMessage = serde_json::from_value(serde_json::json!({
            "id": "m1", "threadId": "t1", "labelIds": ["INBOX", "UNREAD"], "snippet": "Hi",
            "internalDate": "1700000000000",
            "payload": {
                "mimeType": "multipart/mixed",
                "headers": [
                    {"name": "Subject", "value": "Test"},
                    {"name": "From", "value": "Ada <ada@example.com>"}
                ],
                "parts": [
                    {"partId": "0", "mimeType": "text/plain", "body": {"data": b64url_encode(b"Hello body")}},
                    {"partId": "1", "mimeType": "application/pdf", "filename": "a.pdf",
                     "body": {"attachmentId": "att1", "size": 1234}}
                ]
            }
        })).unwrap();
        let parsed = message_from_api(&msg, "acct");
        assert_eq!(parsed.subject, "Test");
        assert_eq!(parsed.body_text, "Hello body");
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].attachment_id, "att1");
        assert!(parsed.unread);
    }
}

#[cfg(test)]
mod body_tests {
    use super::*;

    fn part(mime: &str, content_type: &str, body: &[u8]) -> Payload {
        Payload {
            mime_type: mime.into(),
            headers: vec![Header { name: "Content-Type".into(), value: content_type.into() }],
            body: Body { data: Some(b64url_encode(body)), ..Default::default() },
            ..Default::default()
        }
    }

    #[test]
    fn picks_html_from_related_inside_alternative() {
        let html = "<table><tr><td style=\"a:b\">x</td></tr></table>";
        let related = Payload {
            mime_type: "multipart/related".into(),
            parts: vec![part("text/html", "text/html; charset=utf-8", html.as_bytes())],
            ..Default::default()
        };
        let root = Payload {
            mime_type: "multipart/alternative".into(),
            parts: vec![part("text/plain", "text/plain", b"plain"), related],
            ..Default::default()
        };
        let (mut text, mut out) = (String::new(), String::new());
        collect_bodies(&root, &mut text, &mut out);
        assert_eq!((text.as_str(), out.as_str()), ("plain", html));
    }

    #[test]
    fn honours_declared_charset() {
        let p = part("text/html", "text/html; charset=ISO-8859-1", b"caf\xe9");
        assert_eq!(decode_text(&p, b"caf\xe9"), "caf\u{e9}");
    }

    #[test]
    fn finds_large_bodies_left_out_of_the_payload() {
        let mut big = part("text/html", "text/html", b"");
        big.body = Body { attachment_id: Some("A1".into()), ..Default::default() };
        let mut root = Payload { mime_type: "multipart/alternative".into(), parts: vec![big], ..Default::default() };
        assert_eq!(deferred_bodies(&mut root).len(), 1);
    }
}
