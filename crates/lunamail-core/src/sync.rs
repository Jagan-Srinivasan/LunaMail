//! Account runtime and synchronization engine working against the Gmail API.

use crate::auth::{self, AccountTokens};
use crate::db::Db;
use crate::gmail::{self, GmailClient, GmailError};
use crate::mime::{self, OutgoingAttachment, OutgoingMessage};
use crate::models::*;
use crate::oauth;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type SharedDb = Db;

#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    pub account_id: String,
    pub unread: u32,
    pub labels: Vec<Label>,
    pub new_mail: Vec<NewMailNotice>,
    pub fetched_threads: usize,
    pub synced_at: i64,
}

#[derive(Clone)]
pub struct SharedState {
    pub db: Db,
    pub http: reqwest::Client,
    token_cache: Arc<Mutex<HashMap<String, oauth::TokenSet>>>,
}

impl SharedState {
    pub fn new(db: Db) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("LunaMail/", env!("CARGO_PKG_VERSION")))
            .pool_max_idle_per_host(8)
            .timeout(Duration::from_secs(30))
            .build()
            .expect("HTTP client");
        Self {
            db,
            http,
            token_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn tokens(&self, account_id: &str) -> Arc<AccountTokens> {
        Arc::new(AccountTokens::new(
            account_id,
            self.http.clone(),
            self.token_cache.clone(),
        ))
    }

    pub fn client(&self, account_id: &str) -> GmailClient {
        GmailClient::new(self.http.clone(), self.tokens(account_id))
    }
}

fn account_id_for_email(email: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(email.to_lowercase().as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Result of an interactive Google sign-in.
pub struct SignedIn {
    pub account: Account,
}

/// Runs browser sign-in and stores the new account. The caller gets progress via
/// `status` so the UI can show "waiting for browser".
pub async fn sign_in_account(
    state: &SharedState,
    login_hint: Option<&str>,
    cancel: Arc<tokio::sync::Notify>,
    status: impl Fn(&str),
) -> Result<SignedIn, String> {
    let opener = |url: &str| open::that_detached(url).map_err(|e| format!("Could not open the browser: {e}"));
    status("Waiting for Google sign-in in your browser…");
    let (tokens, user, _verifier) = oauth::sign_in(&state.http, opener, login_hint, &cancel)
        .await
        .map_err(|e| e.to_string())?;
    let refresh = tokens
        .refresh_token
        .clone()
        .ok_or_else(|| "Google did not return a refresh token.".to_string())?;

    let id = account_id_for_email(&user.email);
    let account = Account {
        id: id.clone(),
        email: user.email.clone(),
        name: user.name.unwrap_or_else(|| user.email.clone()),
        picture: user.picture,
        added_at: chrono::Utc::now().timestamp_millis(),
    };
    auth::store_refresh_token(&id, &refresh)?;
    state.db.upsert_account(&account).map_err(|e| e.to_string())?;
    state.tokens(&id).seed(&tokens);
    Ok(SignedIn { account })
}

/// Revokes the Google grant, deletes credentials and cached data.
pub async fn remove_account(state: &SharedState, account: &Account) {
    if let Ok(Some(token)) = auth::load_refresh_token(&account.id) {
        oauth::revoke(&state.http, &token).await;
    }
    auth::delete_refresh_token(&account.id);
    state.token_cache.lock().unwrap().remove(&account.id);
    let _ = state.db.remove_account(&account.id);
}

/// Gmail search query that limits results to the cache period.
fn cache_query(cache_days: u32) -> String {
    format!("newer_than:{cache_days}d")
}

/// Scale thread fetch counts with the cache period, so a longer period
/// fetches more old mail and a shorter period fetches less.
fn scaled_max(base: u32, cache_days: u32) -> u32 {
    let steps = (cache_days / 7).max(1);
    (base * steps).min(240)
}

fn label_fetch_plan(labels: &[Label], cache_days: u32) -> Vec<(Option<String>, u32)> {
    let mut plan: Vec<(Option<String>, u32)> = Vec::new();
    let has = |id: &str| labels.iter().any(|l| l.id == id);
    if has("INBOX") {
        plan.push((Some("INBOX".into()), scaled_max(60, cache_days)));
    }
    if has("STARRED") {
        plan.push((Some("STARRED".into()), scaled_max(30, cache_days)));
    }
    if has("SENT") {
        plan.push((Some("SENT".into()), scaled_max(30, cache_days)));
    }
    if has("DRAFT") {
        plan.push((Some("DRAFT".into()), scaled_max(30, cache_days)));
    }
    if has("SPAM") {
        plan.push((Some("SPAM".into()), scaled_max(15, cache_days)));
    }
    if has("TRASH") {
        plan.push((Some("TRASH".into()), scaled_max(15, cache_days)));
    }
    for l in labels.iter().filter(|l| l.kind == LabelKind::User) {
        plan.push((Some(l.id.clone()), scaled_max(15, cache_days)));
    }
    // All Mail catches archived threads that are in no other fetched label.
    plan.push((None, scaled_max(40, cache_days)));
    plan
}

/// Fetches a thread's messages from Gmail and stores the thread + messages.
/// Returns the refreshed detail.
pub async fn refresh_thread(
    state: &SharedState,
    account: &Account,
    thread_id: &str,
) -> Result<ThreadDetail, String> {
    let client = state.client(&account.id);
    let thread = client.thread(thread_id).await.map_err(|e| e.to_string())?;
    let mut messages: Vec<MessageFull> = thread
        .messages
        .iter()
        .map(|m| mime::message_from_api(m, &account.id))
        .collect();
    let summary = gmail::summary_from_messages(&account.id, thread_id, &mut messages);
    state
        .db
        .upsert_thread(&summary, &messages)
        .map_err(|e| e.to_string())?;
    Ok(ThreadDetail { summary, messages })
}

async fn handle_auth_error(state: &SharedState, account_id: &str, err: &GmailError) -> String {
    if err.is_auth() {
        // Drop the cached access token so the next attempt refreshes it.
        state.token_cache.lock().unwrap().remove(account_id);
    }
    err.to_string()
}

/// Main sync entry point. Does a full seed the first time an account is seen,
/// then incremental sync through the Gmail history API. Refreshes labels and
/// unread counts on every run.
pub async fn sync_account(
    state: &SharedState,
    account: &Account,
    cache_days: u32,
    progress: impl Fn(&str),
) -> Result<SyncReport, String> {
    let query = cache_query(cache_days);
    let client = state.client(&account.id);
    let old_unread: HashSet<String> = state
        .db
        .list_threads(&account.id, Some("INBOX"), None, 200, 0)
        .map(|list| list.into_iter().filter(|t| t.unread).map(|t| t.id).collect())
        .unwrap_or_default();

    let profile = client.profile().await.map_err(|e| e.to_string())?;
    progress("Updating labels…");
    let labels = match client.labels(account).await {
        Ok(l) => {
            let _ = state.db.replace_labels(&account.id, &l);
            l
        }
        Err(e) => return Err(handle_auth_error(state, &account.id, &e).await),
    };

    let sync_state = state.db.sync_state(&account.id).ok().flatten();
    let seeded = sync_state.as_ref().map(|s| s.2).unwrap_or(false);
    let stored_history = sync_state.as_ref().and_then(|s| s.0.clone());
    let mut touched: HashSet<String> = HashSet::new();
    let mut fetched_threads = 0usize;

    if !seeded {
        // First sync: fetch the most recent threads for every folder.
        let plan = label_fetch_plan(&labels, cache_days);
        let mut seen: HashSet<String> = HashSet::new();
        let total_labels = plan.len();
        for (idx, (label_id, max)) in plan.iter().enumerate() {
            progress(&format!("Syncing folders ({}/{})…", idx + 1, total_labels));
            let list = match client.list_threads(label_id.as_deref(), Some(&query), *max, None).await {
                Ok(l) => l,
                Err(e) => {
                    // A missing label should not abort the whole sync.
                    if e.is_auth() {
                        return Err(handle_auth_error(state, &account.id, &e).await);
                    }
                    continue;
                }
            };
            for tref in list.threads {
                if seen.contains(&tref.id) {
                    continue;
                }
                seen.insert(tref.id.clone());
                match refresh_thread(state, account, &tref.id).await {
                    Ok(_) => fetched_threads += 1,
                    Err(e) => {
                        if e.contains("401") {
                            return Err(e);
                        }
                    }
                }
                // Small yield keeps the UI responsive and avoids burst limits.
                tokio::task::yield_now().await;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    } else {
        progress("Checking for new mail…");
        let mut incremental_ok = false;
        if let Some(history_id) = &stored_history {
            let mut next_page: Option<String> = None;
            let mut history_ok = true;
            let mut ids: HashSet<String> = HashSet::new();
            loop {
                match client.history(history_id, next_page.as_deref()).await {
                    Ok(hist) => {
                        for entry in &hist.history {
                            for m in entry.messages_added.iter().chain(entry.messages_deleted.iter()) {
                                ids.insert(m.message.thread_id.clone());
                            }
                            for l in entry.labels_added.iter().chain(entry.labels_removed.iter()) {
                                ids.insert(l.message.thread_id.clone());
                            }
                        }
                        next_page = hist.next_page_token.clone();
                        if next_page.is_none() {
                            break;
                        }
                    }
                    Err(e) if e.is_auth() => {
                        return Err(handle_auth_error(state, &account.id, &e).await);
                    }
                    Err(_) => {
                        history_ok = false;
                        break;
                    }
                }
            }
            if history_ok {
                for id in ids {
                    match refresh_thread(state, account, &id).await {
                        Ok(_) => {
                            touched.insert(id.clone());
                            fetched_threads += 1;
                        }
                        Err(e) if e.contains("404") || e.contains("Not Found") => {
                            let _ = state.db.remove_thread(&account.id, &id);
                        }
                        Err(_) => {}
                    }
                }
                incremental_ok = true;
            }
        }
        if !incremental_ok {
            progress("Refreshing recent messages…");
            let mut plan = label_fetch_plan(&labels, cache_days);
            plan.truncate(6);
            for (label_id, max) in plan {
                let max = max.min(30);
                if let Ok(list) = client.list_threads(label_id.as_deref(), Some(&query), max, None).await {
                    for tref in list.threads {
                        if old_unread.contains(&tref.id) && touched.contains(&tref.id) {
                            continue;
                        }
                        if let Ok(_) = refresh_thread(state, account, &tref.id).await {
                            fetched_threads += 1;
                            touched.insert(tref.id);
                        }
                    }
                }
            }
        }
    }

    // Refresh counts from Gmail after modifying labels/trash.
    let labels = match client.labels(account).await {
        Ok(l) => {
            let _ = state.db.replace_labels(&account.id, &l);
            l
        }
        Err(_) => labels,
    };

    let now = chrono::Utc::now().timestamp_millis();
    // Drop cached mail that is older than the chosen cache period.
    let cutoff = now - (cache_days as i64) * 24 * 60 * 60 * 1000;
    let _ = state.db.prune_before(cutoff);
    let _ = state
        .db
        .set_sync_state(&account.id, profile.history_id.as_deref(), now, true);

    let inbox = state
        .db
        .list_threads(&account.id, Some("INBOX"), None, 100, 0)
        .unwrap_or_default();
    let mut new_mail = Vec::new();
    if seeded {
        for t in &inbox {
            if t.unread && !old_unread.contains(&t.id) {
                new_mail.push(NewMailNotice {
                    account_id: account.id.clone(),
                    thread_id: t.id.clone(),
                    subject: t.subject.clone(),
                    from: t.sender_display(),
                    snippet: t.snippet.clone(),
                });
            }
        }
    }
    let unread = state.db.unread_inbox_count(&account.id).unwrap_or(0);
    Ok(SyncReport {
        account_id: account.id.clone(),
        unread,
        labels,
        new_mail,
        fetched_threads,
        synced_at: now,
    })
}

async fn after_thread_change(
    state: &SharedState,
    account: &Account,
    thread_id: &str,
) -> Result<ThreadDetail, String> {
    match refresh_thread(state, account, thread_id).await {
        Ok(d) => Ok(d),
        Err(e) => {
            // The Gmail refresh can fail even though the action succeeded (for
            // example a transient network error). Fall back to the cached copy
            // so the caller does not report a spurious failure.
            if let Ok(Some(detail)) = state.db.thread_detail(&account.id, thread_id) {
                return Ok(detail);
            }
            if e.contains("404") || e.contains("Not Found") {
                let _ = state.db.remove_thread(&account.id, thread_id);
                Err("Thread is no longer available".to_string())
            } else {
                Err(e)
            }
        }
    }
}

pub async fn mark_unread(
    state: &SharedState,
    account: &Account,
    thread_id: &str,
    unread: bool,
) -> Result<ThreadDetail, String> {
    let client = state.client(&account.id);
    let add: Vec<String> = if unread { vec!["UNREAD".into()] } else { vec![] };
    let remove: Vec<String> = if unread { vec![] } else { vec!["UNREAD".into()] };
    client
        .modify_thread(thread_id, &add, &remove)
        .await
        .map_err(|e| e.to_string())?;
    state
        .db
        .set_thread_unread(&account.id, thread_id, unread)
        .map_err(|e| e.to_string())?;
    after_thread_change(state, account, thread_id).await
}

pub async fn toggle_star(
    state: &SharedState,
    account: &Account,
    thread_id: &str,
    starred: bool,
) -> Result<ThreadDetail, String> {
    let client = state.client(&account.id);
    let add: Vec<String> = if starred { vec!["STARRED".into()] } else { vec![] };
    let remove: Vec<String> = if starred { vec![] } else { vec!["STARRED".into()] };
    client
        .modify_thread(thread_id, &add, &remove)
        .await
        .map_err(|e| e.to_string())?;
    state
        .db
        .set_thread_starred(&account.id, thread_id, starred)
        .map_err(|e| e.to_string())?;
    after_thread_change(state, account, thread_id).await
}

pub async fn archive_thread(
    state: &SharedState,
    account: &Account,
    thread_id: &str,
) -> Result<ThreadDetail, String> {
    let client = state.client(&account.id);
    client
        .modify_thread(thread_id, &[], &["INBOX".into()])
        .await
        .map_err(|e| e.to_string())?;
    let mut labels = state.db.thread_labels(&account.id, thread_id).unwrap_or_default();
    labels.retain(|l| l != "INBOX");
    let _ = state.db.set_thread_labels(&account.id, thread_id, &labels);
    after_thread_change(state, account, thread_id).await
}

pub async fn trash_thread(
    state: &SharedState,
    account: &Account,
    thread_id: &str,
) -> Result<ThreadDetail, String> {
    let client = state.client(&account.id);
    client
        .trash_thread(thread_id)
        .await
        .map_err(|e| e.to_string())?;
    let mut detail = after_thread_change(state, account, thread_id).await?;
    // A trashed thread should leave every other folder view, including
    // Starred, Sent and Drafts.
    let labels = vec!["TRASH".to_string()];
    let _ = state.db.set_thread_labels(&account.id, thread_id, &labels);
    detail.summary.label_ids = labels;
    Ok(detail)
}

pub async fn untrash_thread(
    state: &SharedState,
    account: &Account,
    thread_id: &str,
) -> Result<ThreadDetail, String> {
    let client = state.client(&account.id);
    client
        .untrash_thread(thread_id)
        .await
        .map_err(|e| e.to_string())?;
    after_thread_change(state, account, thread_id).await
}

pub async fn delete_thread_permanently(
    state: &SharedState,
    account: &Account,
    thread_id: &str,
) -> Result<(), String> {
    let client = state.client(&account.id);
    client
        .delete_thread(thread_id)
        .await
        .map_err(|e| e.to_string())?;
    let _ = state.db.remove_thread(&account.id, thread_id);
    Ok(())
}

pub async fn mark_spam(
    state: &SharedState,
    account: &Account,
    thread_id: &str,
    spam: bool,
) -> Result<ThreadDetail, String> {
    let client = state.client(&account.id);
    let add: Vec<String> = if spam { vec!["SPAM".into()] } else { vec![] };
    let remove: Vec<String> = if spam {
        vec!["INBOX".into()]
    } else {
        vec!["SPAM".into()]
    };
    client
        .modify_thread(thread_id, &add, &remove)
        .await
        .map_err(|e| e.to_string())?;
    if !spam {
        client
            .modify_thread(thread_id, &["INBOX".into()], &[])
            .await
            .map_err(|e| e.to_string())?;
    }
    let mut detail = after_thread_change(state, account, thread_id).await?;
    if spam {
        // Spam should leave every folder view except Spam.
        let labels = vec!["SPAM".to_string()];
        let _ = state.db.set_thread_labels(&account.id, thread_id, &labels);
        detail.summary.label_ids = labels;
    }
    Ok(detail)
}

pub async fn change_thread_label(
    state: &SharedState,
    account: &Account,
    thread_id: &str,
    label_id: &str,
    add: bool,
) -> Result<ThreadDetail, String> {
    let client = state.client(&account.id);
    let (adds, removes) = if add {
        (vec![label_id.to_string()], vec![])
    } else {
        (vec![], vec![label_id.to_string()])
    };
    client
        .modify_thread(thread_id, &adds, &removes)
        .await
        .map_err(|e| e.to_string())?;
    after_thread_change(state, account, thread_id).await
}

/// Converts a UI draft into an outgoing message, loading attachments from disk.
pub fn outgoing_from_draft(draft: &Draft, from: Address) -> OutgoingMessage {
    let parse = |s: &str| mime::parse_addresses(s);
    let mut attachments = Vec::new();
    for path in &draft.attachments {
        if let Ok(data) = std::fs::read(path) {
            let filename = std::path::Path::new(path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "attachment".into());
            attachments.push(OutgoingAttachment {
                filename,
                mime: String::new(),
                data,
            });
        }
    }
    OutgoingMessage {
        from,
        to: parse(&draft.to),
        cc: parse(&draft.cc),
        bcc: parse(&draft.bcc),
        subject: draft.subject.clone(),
        body: draft.body.clone(),
        body_html: draft.body_html.clone(),
        in_reply_to: draft.in_reply_to.clone(),
        references: draft.references.clone(),
        attachments,
    }
}

pub async fn send_draft(
    state: &SharedState,
    account: &Account,
    draft: &Draft,
    from: Address,
) -> Result<ThreadDetail, String> {
    let client = state.client(&account.id);
    let outgoing = outgoing_from_draft(draft, from);
    let raw = mime::raw_message_b64(&outgoing);
    let sent = match &draft.editing_draft_id {
        Some(draft_id) => {
            // Replace the draft content, then send it so the draft is consumed.
            match client.update_draft(draft_id, &raw).await {
                Ok(_) => match client.send_draft(draft_id).await {
                    Ok(m) => m,
                    Err(e) => return Err(e.to_string()),
                },
                Err(_) => {
                    // The draft may have been deleted elsewhere. Send directly.
                    client
                        .send_raw(&raw, draft.thread_id.as_deref())
                        .await
                        .map_err(|e| e.to_string())?
                }
            }
        }
        None => client
            .send_raw(&raw, draft.thread_id.as_deref())
            .await
            .map_err(|e| e.to_string())?,
    };
    let thread_id = sent.thread_id.clone();
    after_thread_change(state, account, &thread_id).await
}

pub async fn save_draft(
    state: &SharedState,
    account: &Account,
    draft: &Draft,
    from: Address,
) -> Result<String, String> {
    let client = state.client(&account.id);
    let outgoing = outgoing_from_draft(draft, from);
    let raw = mime::raw_message_b64(&outgoing);
    let saved = match &draft.editing_draft_id {
        Some(id) => client
            .update_draft(id, &raw)
            .await
            .map_err(|e| e.to_string())?,
        None => {
            let mut body = serde_json::json!({ "message": { "raw": raw } });
            if let Some(t) = &draft.thread_id {
                body["message"]["threadId"] = serde_json::Value::String(t.clone());
            }
            client
                .post_json::<gmail::DraftJson>("https://gmail.googleapis.com/gmail/v1/users/me/drafts", &body)
                .await
                .map_err(|e| e.to_string())?
        }
    };
    Ok(saved.id)
}

pub async fn delete_draft(state: &SharedState, account: &Account, draft_id: &str) -> Result<(), String> {
    let client = state.client(&account.id);
    client
        .delete_draft(draft_id)
        .await
        .map_err(|e| e.to_string())?;
    let _ = state;
    Ok(())
}

pub async fn fetch_attachment(
    state: &SharedState,
    account: &Account,
    message_id: &str,
    attachment_id: &str,
) -> Result<Vec<u8>, String> {
    let client = state.client(&account.id);
    client
        .attachment(message_id, attachment_id)
        .await
        .map_err(|e| e.to_string())
}

/// Builds the draft for a reply or forward from a cached message.
pub fn build_reply_draft(detail: &ThreadDetail, from: &Address, forward: bool) -> Draft {
    let Some(last) = detail.messages.last() else {
        return Draft {
            account_id: from.email.clone(),
            ..Default::default()
        };
    };
    let date = chrono::DateTime::from_timestamp_millis(last.date)
        .map(|d| d.format("%b %d, %Y at %H:%M").to_string())
        .unwrap_or_default();
    if forward {
        let mut body = String::new();
        body.push_str(&format!(
            "\r\n\r\n---------- Forwarded message ----------\r\nFrom: {}\r\nDate: {}\r\nSubject: {}\r\nTo: {}\r\n\r\n{}",
            last.from.label(),
            date,
            last.subject,
            last.to.iter().map(|a| a.label()).collect::<Vec<_>>().join(", "),
            last.body_text
        ));
        Draft {
            account_id: String::new(),
            thread_id: None,
            to: String::new(),
            cc: String::new(),
            bcc: String::new(),
            subject: if last.subject.to_lowercase().starts_with("fwd:") {
                last.subject.clone()
            } else {
                format!("Fwd: {}", last.subject)
            },
            body,
            body_html: None,
            in_reply_to: String::new(),
            references: String::new(),
            attachments: Vec::new(),
            editing_draft_id: None,
        }
    } else {
        let mut references = last.references.clone();
        if !last.message_id_header.is_empty() {
            if !references.is_empty() {
                references.push(' ');
            }
            references.push_str(&last.message_id_header);
        }
        Draft {
            account_id: String::new(),
            thread_id: Some(last.thread_id.clone()),
            to: last.from.label(),
            cc: String::new(),
            bcc: String::new(),
            subject: if last.subject.to_lowercase().starts_with("re:") {
                last.subject.clone()
            } else {
                format!("Re: {}", last.subject)
            },
            body: format!("\r\n\r\nOn {date}, {} wrote:\r\n{}", last.from.label(), last.body_text.lines().map(|l| format!("> {l}")).collect::<Vec<_>>().join("\r\n")),
            body_html: None,
            in_reply_to: last.message_id_header.clone(),
            references,
            attachments: Vec::new(),
            editing_draft_id: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_id_is_stable_and_short() {
        assert_eq!(account_id_for_email("Me@Gmail.com"), account_id_for_email("me@gmail.com"));
        assert_eq!(account_id_for_email("me@gmail.com").len(), 16);
    }

    #[test]
    fn fetch_plan_orders_inbox_first() {
        let labels = vec![Label {
            id: "INBOX".into(),
            account_id: "a".into(),
            name: "INBOX".into(),
            kind: LabelKind::System,
            color: None,
            unread: 0,
            total: 0,
            position: 0,
        }];
        let plan = label_fetch_plan(&labels, 30);
        assert_eq!(plan[0].0.as_deref(), Some("INBOX"));
        assert_eq!(plan.last().unwrap().0, None);
    }

    #[test]
    fn reply_draft_sets_threading_headers() {
        let msg = crate::models::MessageFull {
            id: "m".into(),
            thread_id: "t".into(),
            subject: "Hi".into(),
            from: crate::models::Address::new("Ada", "ada@example.com"),
            body_text: "Hello".into(),
            message_id_header: "<abc@mail.gmail.com>".into(),
            ..Default::default()
        };
        let detail = ThreadDetail {
            summary: Default::default(),
            messages: vec![msg],
        };
        let draft = build_reply_draft(&detail, &Address::new("Me", "me@gmail.com"), false);
        assert_eq!(draft.subject, "Re: Hi");
        assert_eq!(draft.to, "Ada <ada@example.com>");
        assert_eq!(draft.in_reply_to, "<abc@mail.gmail.com>");
        assert_eq!(draft.thread_id.as_deref(), Some("t"));
    }
}
