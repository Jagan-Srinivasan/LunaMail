//! Minimal async client for the Gmail REST API v1 (gmail.googleapis.com).

use crate::mime::GmailMessage;
use crate::models::{Account, Address, AttachmentMeta, Label, LabelKind, MessageFull, ThreadSummary};
use base64::Engine;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

const API: &str = "https://gmail.googleapis.com/gmail/v1/users/me";

#[derive(Debug, thiserror::Error)]
pub enum GmailError {
    #[error("Network error: {0}")]
    Network(String),
    #[error("Gmail API error ({status}): {message}")]
    Api { status: u16, message: String },
    #[error("Not signed in")]
    NotSignedIn,
    #[error("Invalid response: {0}")]
    Invalid(String),
}

impl GmailError {
    pub fn is_auth(&self) -> bool {
        matches!(self, GmailError::Api { status: 401, .. })
    }
}

/// Provides a valid access token for one account, refreshing it when needed.
#[async_trait::async_trait]
pub trait TokenProvider: Send + Sync {
    async fn access_token(&self) -> Result<String, GmailError>;
}

#[derive(Clone)]
pub struct GmailClient {
    http: reqwest::Client,
    tokens: Arc<dyn TokenProvider>,
}

#[derive(Debug, Deserialize)]
pub struct LabelList {
    #[serde(default)]
    pub labels: Vec<LabelJson>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LabelJson {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    #[serde(rename = "color", default)]
    pub color: Option<LabelColor>,
    #[serde(rename = "messagesUnread", default)]
    pub messages_unread: Option<u32>,
    #[serde(rename = "messagesTotal", default)]
    pub messages_total: Option<u32>,
    #[serde(rename = "labelListVisibility", default)]
    pub visibility: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LabelColor {
    #[serde(rename = "textColor")]
    pub text_color: Option<String>,
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ThreadList {
    #[serde(default)]
    pub threads: Vec<ThreadRef>,
    #[serde(rename = "nextPageToken", default)]
    pub next_page_token: Option<String>,
    #[serde(rename = "resultSizeEstimate", default)]
    pub result_size_estimate: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThreadRef {
    pub id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThreadJson {
    pub id: String,
    #[serde(default)]
    pub messages: Vec<GmailMessage>,
}

#[derive(Debug, Deserialize)]
pub struct DraftJson {
    pub id: String,
    pub message: GmailMessage,
}

#[derive(Debug, Deserialize)]
pub struct DraftList {
    #[serde(default)]
    pub drafts: Vec<DraftRef>,
    #[serde(rename = "nextPageToken", default)]
    pub next_page_token: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DraftRef {
    pub id: String,
}

#[derive(Debug, Deserialize)]
pub struct AttachmentBody {
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub data: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Profile {
    #[serde(rename = "emailAddress")]
    pub email_address: String,
    #[serde(rename = "historyId", default)]
    pub history_id: Option<String>,
    #[serde(rename = "messagesTotal", default)]
    pub messages_total: u64,
}

#[derive(Debug, Deserialize)]
pub struct HistoryList {
    #[serde(default)]
    pub history: Vec<HistoryEntry>,
    #[serde(rename = "nextPageToken", default)]
    pub next_page_token: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct HistoryEntry {
    #[serde(rename = "messagesAdded", default)]
    pub messages_added: Vec<HistoryMessage>,
    #[serde(rename = "messagesDeleted", default)]
    pub messages_deleted: Vec<HistoryMessage>,
    #[serde(rename = "labelsAdded", default)]
    pub labels_added: Vec<HistoryLabel>,
    #[serde(rename = "labelsRemoved", default)]
    pub labels_removed: Vec<HistoryLabel>,
}

#[derive(Debug, Deserialize)]
pub struct HistoryMessage {
    pub message: HistoryMessageRef,
}

#[derive(Debug, Deserialize)]
pub struct HistoryMessageRef {
    pub id: String,
    #[serde(rename = "threadId")]
    pub thread_id: String,
    #[serde(rename = "labelIds", default)]
    pub label_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct HistoryLabel {
    pub message: HistoryMessageRef,
}

impl GmailClient {
    pub fn new(http: reqwest::Client, tokens: Arc<dyn TokenProvider>) -> Self {
        Self { http, tokens }
    }

    async fn request(
        &self,
        method: reqwest::Method,
        url: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<reqwest::Response, GmailError> {
        let token = self.tokens.access_token().await?;
        let method_is_post = method == reqwest::Method::POST;
        let mut req = self
            .http
            .request(method, url)
            .bearer_auth(token)
            .timeout(Duration::from_secs(30));
        if let Some(b) = body {
            req = req.json(b);
        } else if method_is_post {
            // Google rejects a POST without Content-Length (HTTP 411).
            req = req.header(reqwest::header::CONTENT_LENGTH, "0").body("");
        }
        let resp = req
            .send()
            .await
            .map_err(|e| GmailError::Network(e.to_string()))?;
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            return Err(GmailError::Api {
                status,
                message: api_error_message(&text),
            });
        }
        Ok(resp)
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(&self, url: &str) -> Result<T, GmailError> {
        let resp = self.request(reqwest::Method::GET, url, None).await?;
        let text = resp.text().await.map_err(|e| GmailError::Network(e.to_string()))?;
        serde_json::from_str(&text)
            .map_err(|e| GmailError::Invalid(format!("{e}: {}", truncate(&text, 300))))
    }

    pub async fn post_json<T: for<'de> Deserialize<'de>>(
        &self,
        url: &str,
        body: &serde_json::Value,
    ) -> Result<T, GmailError> {
        let resp = self.request(reqwest::Method::POST, url, Some(body)).await?;
        let text = resp.text().await.map_err(|e| GmailError::Network(e.to_string()))?;
        serde_json::from_str(&text)
            .map_err(|e| GmailError::Invalid(format!("{e}: {}", truncate(&text, 300))))
    }

    pub async fn profile(&self) -> Result<Profile, GmailError> {
        self.get_json(&format!("{API}/profile")).await
    }

    pub async fn labels(&self, account: &Account) -> Result<Vec<Label>, GmailError> {
        let list: LabelList = self.get_json(&format!("{API}/labels")).await?;
        let mut out: Vec<Label> = list
            .labels
            .into_iter()
            .map(|l| {
                let system = l.kind.as_deref().unwrap_or("user") == "system";
                Label {
                    color: l
                        .color
                        .as_ref()
                        .and_then(|c| c.background_color.clone())
                        .or_else(|| Some("#6b7cff".into())),
                    kind: if system { LabelKind::System } else { LabelKind::User },
                    position: 0,
                    id: l.id,
                    account_id: account.id.clone(),
                    name: l.name,
                    unread: l.messages_unread.unwrap_or(0),
                    total: l.messages_total.unwrap_or(0),
                }
            })
            .collect();
        out.sort_by(|a, b| {
            let rank = |id: &str| match id {
                "INBOX" => 0,
                "STARRED" => 1,
                "SNOOZED" => 2,
                "IMPORTANT" => 3,
                "SENT" => 4,
                "DRAFT" => 5,
                "SPAM" => 7,
                "TRASH" => 8,
                _ => 6,
            };
            rank(&a.id).cmp(&rank(&b.id)).then(a.name.cmp(&b.name))
        });
        for (i, l) in out.iter_mut().enumerate() {
            l.position = i as i32;
        }
        Ok(out)
    }

    /// Lists threads for a label and/or Gmail search query.
    pub async fn list_threads(
        &self,
        label_id: Option<&str>,
        query: Option<&str>,
        max_results: u32,
        page_token: Option<&str>,
    ) -> Result<ThreadList, GmailError> {
        let mut url = format!("{API}/threads?maxResults={max_results}");
        if let Some(l) = label_id {
            url.push_str("&labelIds=");
            url.push_str(&urlencoding(l));
        }
        if let Some(q) = query {
            if !q.trim().is_empty() {
                url.push_str("&q=");
                url.push_str(&urlencoding(q));
            }
        }
        if matches!(label_id, Some("SPAM" | "TRASH")) || query.is_some_and(|q| q.contains("in:anywhere")) {
            url.push_str("&includeSpamTrash=true");
        }
        if let Some(t) = page_token {
            url.push_str("&pageToken=");
            url.push_str(&urlencoding(t));
        }
        self.get_json(&url).await
    }

    pub async fn thread(&self, id: &str) -> Result<ThreadJson, GmailError> {
        let mut thread: ThreadJson = self
            .get_json(&format!("{API}/threads/{}?format=full", urlencoding(id)))
            .await?;
        for message in &mut thread.messages {
            let Some(payload) = message.payload.as_mut() else { continue };
            for body in crate::mime::deferred_bodies(payload) {
                let Some(attachment_id) = body.attachment_id.clone() else { continue };
                // A failed download costs this message its HTML (the plain
                // text still shows), not the whole conversation.
                if let Ok(bytes) = self.attachment(&message.id, &attachment_id).await {
                    body.data = Some(crate::mime::b64url_encode(&bytes));
                }
            }
        }
        Ok(thread)
    }

    pub async fn message(&self, id: &str) -> Result<GmailMessage, GmailError> {
        self.get_json(&format!("{API}/messages/{}?format=full", urlencoding(id)))
            .await
    }

    pub async fn history(&self, start_history_id: &str, page_token: Option<&str>) -> Result<HistoryList, GmailError> {
        let mut url = format!(
            "{API}/history?startHistoryId={}&historyTypes=messageAdded&historyTypes=messageDeleted&historyTypes=labelAdded&historyTypes=labelRemoved&maxResults=100",
            urlencoding(start_history_id)
        );
        if let Some(t) = page_token {
            url.push_str("&pageToken=");
            url.push_str(&urlencoding(t));
        }
        self.get_json(&url).await
    }

    async fn modify(
        &self,
        kind: &str,
        id: &str,
        add: &[String],
        remove: &[String],
    ) -> Result<(), GmailError> {
        let body = serde_json::json!({
            "addLabelIds": add,
            "removeLabelIds": remove,
        });
        self.request(
            reqwest::Method::POST,
            &format!("{API}/{}/{}/modify", kind, urlencoding(id)),
            Some(&body),
        )
        .await?;
        Ok(())
    }

    pub async fn modify_thread(
        &self,
        id: &str,
        add: &[String],
        remove: &[String],
    ) -> Result<(), GmailError> {
        self.modify("threads", id, add, remove).await
    }

    pub async fn modify_message(
        &self,
        id: &str,
        add: &[String],
        remove: &[String],
    ) -> Result<(), GmailError> {
        self.modify("messages", id, add, remove).await
    }

    pub async fn trash_thread(&self, id: &str) -> Result<(), GmailError> {
        self.request(
            reqwest::Method::POST,
            &format!("{API}/threads/{}/trash", urlencoding(id)),
            None,
        )
        .await?;
        Ok(())
    }

    pub async fn delete_thread(&self, id: &str) -> Result<(), GmailError> {
        self.request(
            reqwest::Method::DELETE,
            &format!("{API}/threads/{}", urlencoding(id)),
            None,
        )
        .await?;
        Ok(())
    }

    pub async fn untrash_thread(&self, id: &str) -> Result<(), GmailError> {
        self.request(
            reqwest::Method::POST,
            &format!("{API}/threads/{}/untrash", urlencoding(id)),
            None,
        )
        .await?;
        Ok(())
    }

    pub async fn attachment(&self, message_id: &str, attachment_id: &str) -> Result<Vec<u8>, GmailError> {
        let url = format!(
            "{API}/messages/{}/attachments/{}",
            urlencoding(message_id),
            urlencoding(attachment_id)
        );
        let body: AttachmentBody = self.get_json(&url).await?;
        let data = body.data.ok_or_else(|| GmailError::Invalid("attachment has no data".into()))?;
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(data.trim_end_matches('='))
            .map_err(|e| GmailError::Invalid(e.to_string()))
    }

    pub async fn create_draft(&self, raw_b64: &str) -> Result<DraftJson, GmailError> {
        self.post_json(
            &format!("{API}/drafts"),
            &serde_json::json!({ "message": { "raw": raw_b64 } }),
        )
        .await
    }

    pub async fn update_draft(&self, draft_id: &str, raw_b64: &str) -> Result<DraftJson, GmailError> {
        let resp = self.request(
            reqwest::Method::PUT,
            &format!("{API}/drafts/{}", urlencoding(draft_id)),
            Some(&serde_json::json!({ "message": { "raw": raw_b64 } })),
        )
        .await?;
        let text = resp.text().await.map_err(|e| GmailError::Network(e.to_string()))?;
        serde_json::from_str(&text).map_err(|e| GmailError::Invalid(format!("{e}: {}", truncate(&text, 300))))
    }

    /// Gmail's drafts.send endpoint takes the draft id in the body:
    /// `POST /users/me/drafts/send {"id": "..."}`. There is no `/drafts/{id}/send`.
    pub async fn send_draft(&self, draft_id: &str) -> Result<GmailMessage, GmailError> {
        self.post_json(
            &format!("{API}/drafts/send"),
            &serde_json::json!({ "id": draft_id }),
        )
        .await
    }

    pub async fn send_raw(&self, raw_b64: &str, thread_id: Option<&str>) -> Result<GmailMessage, GmailError> {
        let mut body = serde_json::json!({ "raw": raw_b64 });
        if let Some(t) = thread_id {
            body["threadId"] = serde_json::Value::String(t.to_string());
        }
        self.post_json(&format!("{API}/messages/send"), &body).await
    }

    pub async fn delete_draft(&self, draft_id: &str) -> Result<(), GmailError> {
        self.request(
            reqwest::Method::DELETE,
            &format!("{API}/drafts/{}", urlencoding(draft_id)),
            None,
        )
        .await?;
        Ok(())
    }
}

/// Extracts a short, readable message from a Gmail error response, which may be
/// JSON or a full HTML error page.
fn api_error_message(text: &str) -> String {
    if let Some(msg) = serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(|s| s.to_string()))
    {
        return truncate(&msg, 240).to_string();
    }
    let plain = if text.contains('<') {
        crate::mime::html_to_text(text)
    } else {
        text.to_string()
    };
    truncate(plain.trim(), 240).to_string()
}

fn truncate(s: &str, n: usize) -> &str {
    if s.len() <= n {
        s
    } else {
        // Do not split a UTF-8 character.
        let mut end = n;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        &s[..end]
    }
}

fn urlencoding(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// Builds a thread summary from its messages. Newest message supplies sender,
/// snippet and date; flags aggregate across the thread.
pub fn summary_from_messages(
    account_id: &str,
    thread_id: &str,
    messages: &mut [MessageFull],
) -> ThreadSummary {
    messages.sort_by_key(|m| m.date);
    let newest = messages.last().cloned().unwrap_or_default();
    let label_ids = newest.label_ids.clone();
    let unread = messages.iter().any(|m| m.unread);
    let starred = messages.iter().any(|m| m.starred);
    let has_attachment = messages.iter().any(|m| !m.attachments.is_empty());
    let important = label_ids.iter().any(|l| l == "IMPORTANT");

    let mut participants: Vec<Address> = Vec::new();
    for m in messages.iter() {
        for a in std::iter::once(&m.from).chain(m.to.iter()) {
            if !a.email.is_empty() && !participants.iter().any(|p| p.email.eq_ignore_ascii_case(&a.email)) {
                participants.push(a.clone());
            }
        }
    }

    ThreadSummary {
        id: thread_id.to_string(),
        account_id: account_id.to_string(),
        subject: if newest.subject.trim().is_empty() {
            "(no subject)".into()
        } else {
            newest.subject.clone()
        },
        snippet: newest.snippet.clone(),
        from_name: newest.from.name.clone(),
        from_email: newest.from.email.clone(),
        participants,
        date: newest.date,
        unread,
        starred,
        important,
        has_attachment,
        label_ids,
        message_count: messages.len() as i32,
    }
}

/// Maps API labels to attachment metadata is handled in mime; this re-export keeps
/// the public surface small for the app crate.
pub use crate::mime::b64url_encode as encode_raw;

pub fn _unused(_: &AttachmentMeta) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urlencoding_escapes_query() {
        assert_eq!(urlencoding("from:ada@example.com is:unread"), "from%3Aada%40example.com+is%3Aunread");
    }

    #[test]
    fn api_error_message_reads_json_and_html() {
        let json = r#"{"error":{"code":404,"message":"File not found: drafts/abc/send"}}"#;
        assert_eq!(api_error_message(json), "File not found: drafts/abc/send");
        let html = "<!DOCTYPE html><html><body><p><b>404.</b> <ins>That's an error.</ins></p></body></html>";
        let msg = api_error_message(html);
        assert!(!msg.contains('<'), "{msg}");
        assert!(msg.contains("404"), "{msg}");
    }

    #[test]
    fn summarises_thread_from_messages() {
        let base = MessageFull {
            account_id: "a".into(),
            thread_id: "t".into(),
            subject: "Plan".into(),
            ..Default::default()
        };
        let mut first = MessageFull {
            id: "1".into(),
            date: 100,
            from: Address::new("Ada", "ada@example.com"),
            unread: true,
            starred: true,
            ..base.clone()
        };
        first.label_ids = vec!["INBOX".into(), "UNREAD".into(), "STARRED".into()];
        let second = MessageFull {
            id: "2".into(),
            date: 200,
            from: Address::new("Bob", "bob@example.com"),
            subject: "Re: Plan".into(),
            unread: false,
            ..base
        };
        let mut messages = vec![second, first];
        let s = summary_from_messages("a", "t", &mut messages);
        assert_eq!(s.from_email, "bob@example.com");
        assert_eq!(s.subject, "Re: Plan");
        assert!(s.unread);
        assert!(s.starred);
        assert_eq!(s.message_count, 2);
        assert_eq!(s.participants.len(), 2);
        assert_eq!(s.id, "t");
    }
}
