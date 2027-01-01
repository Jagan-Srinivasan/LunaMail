use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub email: String,
    pub name: String,
    pub picture: Option<String>,
    pub added_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Address {
    pub name: String,
    pub email: String,
}

impl Address {
    pub fn new(name: impl Into<String>, email: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            email: email.into(),
        }
    }

    pub fn label(&self) -> String {
        if self.name.trim().is_empty() {
            self.email.clone()
        } else {
            format!("{} <{}>", self.name, self.email)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Label {
    pub id: String,
    pub account_id: String,
    pub name: String,
    pub kind: LabelKind,
    pub color: Option<String>,
    pub unread: u32,
    pub total: u32,
    pub position: i32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum LabelKind {
    System,
    User,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ThreadSummary {
    pub id: String,
    pub account_id: String,
    pub subject: String,
    pub snippet: String,
    pub from_name: String,
    pub from_email: String,
    pub participants: Vec<Address>,
    pub date: i64,
    pub unread: bool,
    pub starred: bool,
    pub important: bool,
    pub has_attachment: bool,
    pub label_ids: Vec<String>,
    pub message_count: i32,
}

impl ThreadSummary {
    pub fn sender_display(&self) -> String {
        if self.from_name.trim().is_empty() {
            self.from_email.clone()
        } else {
            self.from_name.clone()
        }
    }

    pub fn initials(&self) -> String {
        let base = self.sender_display();
        let mut out = String::new();
        for word in base.split(|c: char| c.is_whitespace() || c == '.' || c == '@' || c == '_') {
            if let Some(c) = word.chars().next() {
                if c.is_alphanumeric() {
                    out.extend(c.to_uppercase());
                }
            }
            if out.chars().count() >= 2 {
                break;
            }
        }
        if out.is_empty() {
            "?".into()
        } else {
            out
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AttachmentMeta {
    pub message_id: String,
    pub attachment_id: String,
    pub filename: String,
    pub mime: String,
    pub size: u64,
    pub part_id: String,
    #[serde(default)]
    pub content_id: String,
    #[serde(default)]
    pub inline: bool,
}

/// Inline MIME part carried directly in the Gmail API payload (no attachmentId).
/// Used to resolve `cid:` image references without an extra network fetch.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InlinePart {
    pub content_id: String,
    pub mime: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct MessageFull {
    pub id: String,
    pub thread_id: String,
    pub account_id: String,
    pub subject: String,
    pub from: Address,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub bcc: Vec<Address>,
    pub date: i64,
    pub body_text: String,
    pub body_html: Option<String>,
    pub attachments: Vec<AttachmentMeta>,
    #[serde(default)]
    pub inline_parts: Vec<InlinePart>,
    pub label_ids: Vec<String>,
    pub snippet: String,
    pub message_id_header: String,
    pub references: String,
    #[serde(default)]
    pub list_unsubscribe: String,
    pub unread: bool,
    pub starred: bool,
}

/// What the UI sees. `messages` holds the cached messages for the selected thread.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ThreadDetail {
    pub summary: ThreadSummary,
    pub messages: Vec<MessageFull>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Draft {
    pub account_id: String,
    pub thread_id: Option<String>,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    /// Optional HTML body generated from the rich-text compose editor.
    #[serde(default)]
    pub body_html: Option<String>,
    pub in_reply_to: String,
    pub references: String,
    pub attachments: Vec<String>,
    pub editing_draft_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewMailNotice {
    pub account_id: String,
    pub thread_id: String,
    pub subject: String,
    pub from: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Folder {
    Inbox,
    Starred,
    Sent,
    Drafts,
    Spam,
    Trash,
    AllMail,
    Label,
}

impl Folder {
    pub fn label_id(&self) -> Option<&'static str> {
        match self {
            Folder::Inbox => Some("INBOX"),
            Folder::Starred => Some("STARRED"),
            Folder::Sent => Some("SENT"),
            Folder::Drafts => Some("DRAFT"),
            Folder::Spam => Some("SPAM"),
            Folder::Trash => Some("TRASH"),
            Folder::AllMail => None,
            Folder::Label => None,
        }
    }
}
