//! Background worker. Owns all Gmail network calls, token refreshes and sync.
//! The UI thread sends `Command` values and receives `Event` values; it never
//! blocks on the network.

use crate::thumbnail::{Kind, Preview};
use lunamail_core::sync::{self, SharedState, SyncReport};
use lunamail_core::{Account, Draft, ThreadDetail, ThreadSummary};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

#[derive(Debug, Clone)]
pub enum TrayAction {
    Open,
    OpenThread { account_id: String, thread_id: String },
    MarkRead { account_id: String, thread_id: String },
    CheckMail,
    TogglePause,
    Quit,
}

#[derive(Debug)]
#[allow(dead_code)]
pub enum Command {
    SignIn { hint: Option<String> },
    CancelSignIn,
    RemoveAccount { account_id: String },
    SignOutAll,
    ClearCache,
    RemoveAppData,
    Sync { notify: bool },
    List {
        key: String,
        account_id: String,
        label: Option<String>,
        query: Option<String>,
        page: Option<String>,
    },
    SetPaused(bool),
    SetInterval(u64),
    SetCacheDays(u32),
    LoadThread { account_id: String, thread_id: String },
    MarkRead { account_id: String, thread_id: String, unread: bool },
    ToggleStar { account_id: String, thread_id: String, starred: bool },
    Archive { account_id: String, thread_id: String },
    Trash { account_id: String, thread_id: String },
    Untrash { account_id: String, thread_id: String },
    DeleteForever { account_id: String, thread_id: String },
    Spam { account_id: String, thread_id: String, spam: bool },
    ChangeLabel { account_id: String, thread_id: String, label_id: String, add: bool },
    Send { request: u64, account_id: String, draft: Draft },
    SaveDraft { request: u64, account_id: String, draft: Draft },
    DeleteDraft { account_id: String, draft_id: String },
    OpenAttachment { request: u64, account_id: String, message_id: String, attachment_id: String, filename: String },
    SaveAttachment { request: u64, account_id: String, message_id: String, attachment_id: String, filename: String, path: String },
    FetchInline { account_id: String, message_id: String, attachment_id: String, content_id: String, mime: String },
    Thumbnail { key: String, account_id: String, message_id: String, attachment_id: String, filename: String, kind: Kind },
}

#[derive(Debug)]
#[allow(dead_code)]
pub enum Event {
    Listed {
        key: String,
        result: Result<(Vec<lunamail_core::models::ThreadSummary>, Option<String>), String>,
    },
    SignInStatus(String),
    SignedIn(Account),
    SignInFailed(String),
    AppDataRemoved,
    SyncStarted { account_id: String },
    SyncProgress(String),
    SyncFinished(SyncReport),
    SyncError { account_id: String, message: String },
    SyncIdle,
    Refresh,
    ThreadLoaded(ThreadDetail),
    ThreadRemoved { account_id: String, thread_id: String },
    Sent { request: u64, detail: ThreadDetail },
    SentFailed { request: u64 },
    DraftSaved { request: u64, draft_id: String },
    AttachmentOpened { request: u64, ok: bool, message: String },
    Thumbnail { key: String, preview: Option<Preview> },
    InlineImage { content_id: String, mime: String, bytes: Vec<u8> },
    Toast { message: String, error: bool },
}

#[allow(dead_code)]
pub struct Worker {
    pub tx: UnboundedSender<Command>,
    pub events: UnboundedReceiver<Event>,
    pub paused: Arc<AtomicBool>,
}

fn account_by_id(state: &SharedState, account_id: &str) -> Option<Account> {
    state
        .db
        .accounts()
        .ok()?
        .into_iter()
        .find(|a| a.id == account_id)
}

async fn run_sync_task(
    state: SharedState,
    accounts: Vec<Account>,
    cache_days: u32,
    notify: bool,
    paused: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    tx: UnboundedSender<Event>,
) {
    for account in accounts {
        if paused.load(Ordering::Relaxed) {
            break;
        }
        let _ = tx.send(Event::SyncStarted {
            account_id: account.id.clone(),
        });
        let progress_tx = tx.clone();
        let result = sync::sync_account(&state, &account, cache_days, move |msg| {
            let _ = progress_tx.send(Event::SyncProgress(msg.to_string()));
        })
        .await;
        match result {
            Ok(report) => {
                if !notify {
                    // Manual/initial syncs do not raise new-mail notifications.
                    let mut report = report;
                    report.new_mail.clear();
                    let _ = tx.send(Event::SyncFinished(report));
                } else {
                    let _ = tx.send(Event::SyncFinished(report));
                }
            }
            Err(message) => {
                let _ = tx.send(Event::SyncError {
                    account_id: account.id.clone(),
                    message,
                });
            }
        }
    }
    running.store(false, Ordering::Relaxed);
    let _ = tx.send(Event::SyncIdle);
    let _ = tx.send(Event::Refresh);
}

pub fn spawn(state: SharedState, interval_secs: u64, cache_days: u32) -> Worker {
    let (cmd_tx, mut cmd_rx) = unbounded_channel::<Command>();
    let (evt_tx, evt_rx) = unbounded_channel::<Event>();
    let paused = Arc::new(AtomicBool::new(false));
    let paused_flag = paused.clone();

    tokio::spawn(async move {
        let sync_running = Arc::new(AtomicBool::new(false));
        let mut interval = interval_secs.max(15);
        let mut cache_days = cache_days;
        let mut ticker = tokio::time::interval(Duration::from_secs(5));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_sync_ms: i64 = 0;
        let mut cancel_sign_in: Option<Arc<tokio::sync::Notify>> = None;
        // Previews are downloaded two at a time, without holding up commands.
        let thumbnail_slots = Arc::new(tokio::sync::Semaphore::new(2));

        // Initial refresh so the UI can paint cached mail before any network work.
        let _ = evt_tx.send(Event::Refresh);
        if !state.db.accounts().unwrap_or_default().is_empty() {
            let accounts = state.db.accounts().unwrap_or_default();
            let tx = evt_tx.clone();
            let st = state.clone();
            let pf = paused_flag.clone();
            let running = sync_running.clone();
            running.store(true, Ordering::Relaxed);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(600)).await;
                run_sync_task(st, accounts, cache_days, false, pf, running, tx).await;
            });
            last_sync_ms = chrono::Utc::now().timestamp_millis();
        }

        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if !paused_flag.load(Ordering::Relaxed) && !sync_running.load(Ordering::Relaxed) {
                        let due = chrono::Utc::now().timestamp_millis() - last_sync_ms >= (interval as i64) * 1000;
                        if due {
                            let accounts = state.db.accounts().unwrap_or_default();
                            if !accounts.is_empty() {
                                sync_running.store(true, Ordering::Relaxed);
                                last_sync_ms = chrono::Utc::now().timestamp_millis();
                                let tx = evt_tx.clone();
                                let st = state.clone();
                                let pf = paused_flag.clone();
                                let running = sync_running.clone();
                                tokio::spawn(async move {
                                    run_sync_task(st, accounts, cache_days, true, pf, running, tx).await;
                                });
                            }
                        }
                    }
                }
                cmd = cmd_rx.recv() => {
                    let Some(cmd) = cmd else { break };
                    match cmd {
                        Command::SignIn { hint } => {
                            let cancel = Arc::new(tokio::sync::Notify::new());
                            cancel_sign_in = Some(cancel.clone());
                            let st = state.clone();
                            let tx = evt_tx.clone();
                            tokio::spawn(async move {
                                let status_tx = tx.clone();
                                let res = sync::sign_in_account(&st, hint.as_deref(), cancel, move |msg| {
                                    let _ = status_tx.send(Event::SignInStatus(msg.to_string()));
                                }).await;
                                match res {
                                    Ok(signed) => {
                                        let _ = tx.send(Event::SignedIn(signed.account.clone()));
                                        let _ = tx.send(Event::Refresh);
                                        // Immediately sync the new account.
                                        let st2 = st.clone();
                                        let tx2 = tx.clone();
                                        tokio::spawn(async move {
                                            let _ = tx2.send(Event::SyncStarted { account_id: signed.account.id.clone() });
                                            match sync::sync_account(&st2, &signed.account, cache_days, |m| {
                                                let _ = tx2.send(Event::SyncProgress(m.to_string()));
                                            }).await {
                                                Ok(report) => { let _ = tx2.send(Event::SyncFinished(report)); }
                                                Err(message) => { let _ = tx2.send(Event::SyncError { account_id: signed.account.id.clone(), message }); }
                                            }
                                            let _ = tx2.send(Event::SyncIdle);
                                            let _ = tx2.send(Event::Refresh);
                                        });
                                    }
                                    Err(e) => { let _ = tx.send(Event::SignInFailed(e)); }
                                }
                            });
                        }
                        Command::CancelSignIn => {
                            if let Some(c) = cancel_sign_in.take() {
                                c.notify_waiters();
                            }
                        }
                        Command::RemoveAccount { account_id } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                sync::remove_account(&state, &account).await;
                                let _ = evt_tx.send(Event::Toast { message: format!("Removed {}", account.email), error: false });
                                let _ = evt_tx.send(Event::Refresh);
                            }
                        }
                        Command::SignOutAll => {
                            let accounts = state.db.accounts().unwrap_or_default();
                            for account in &accounts {
                                sync::remove_account(&state, account).await;
                            }
                            let _ = evt_tx.send(Event::Toast { message: "Signed out of all accounts".into(), error: false });
                            let _ = evt_tx.send(Event::Refresh);
                        }
                        Command::ClearCache => {
                            match state.db.clear_cache() {
                                Ok(()) => {
                                    let _ = evt_tx.send(Event::Toast { message: "Cache cleared".into(), error: false });
                                }
                                Err(e) => {
                                    let _ = evt_tx.send(Event::Toast { message: format!("Could not clear the cache: {e}"), error: true });
                                }
                            }
                            let _ = evt_tx.send(Event::Refresh);
                        }
                        Command::RemoveAppData => {
                            let accounts = state.db.accounts().unwrap_or_default();
                            for account in &accounts {
                                sync::remove_account(&state, account).await;
                            }
                            let _ = state.db.clear_all();
                            crate::settings::remove_local_files();
                            let _ = evt_tx.send(Event::AppDataRemoved);
                            let _ = evt_tx.send(Event::Refresh);
                        }
                        Command::Sync { notify } => {
                            if !sync_running.load(Ordering::Relaxed) {
                                let accounts = state.db.accounts().unwrap_or_default();
                                if !accounts.is_empty() {
                                    sync_running.store(true, Ordering::Relaxed);
                                    last_sync_ms = chrono::Utc::now().timestamp_millis();
                                    let st = state.clone();
                                    let tx = evt_tx.clone();
                                    let pf = paused_flag.clone();
                                    let running = sync_running.clone();
                                    tokio::spawn(async move {
                                        run_sync_task(st, accounts, cache_days, notify, pf, running, tx).await;
                                    });
                                }
                            }
                        }
                        Command::List { key, account_id, label, query, page } => {
                            let account = state.db.accounts().unwrap_or_default().into_iter().find(|a| a.id == account_id);
                            let st = state.clone();
                            let tx = evt_tx.clone();
                            tokio::spawn(async move {
                                let Some(account) = account else { return };
                                let client = st.client(&account.id);
                                let result = match client.list_threads(label.as_deref(), query.as_deref(), 40, page.as_deref()).await {
                                    Ok(list) => {
                                        let mut rows = Vec::new();
                                        let mut failed = None;
                                        // Small batches keep within Gmail's per-user rate limit.
                                        for chunk in list.threads.chunks(6) {
                                            let mut set = tokio::task::JoinSet::new();
                                            for t in chunk {
                                                let (st, account, id) = (st.clone(), account.clone(), t.id.clone());
                                                set.spawn(async move { sync::refresh_thread(&st, &account, &id).await });
                                            }
                                            while let Some(r) = set.join_next().await {
                                                match r {
                                                    Ok(Ok(d)) => rows.push(d.summary),
                                                    Ok(Err(e)) => failed = Some(e),
                                                    Err(e) => failed = Some(e.to_string()),
                                                }
                                            }
                                        }
                                        // A partly failed page is retried as a whole.
                                        match failed {
                                            Some(e) => Err(e),
                                            None => Ok((rows, list.next_page_token)),
                                        }
                                    }
                                    Err(e) => Err(e.to_string()),
                                };
                                let _ = tx.send(Event::Listed { key, result });
                            });
                        }
                        Command::SetPaused(p) => {
                            paused_flag.store(p, Ordering::Relaxed);
                        }
                        Command::SetInterval(s) => { interval = s.max(15); }
                        Command::SetCacheDays(days) => {
                            cache_days = days;
                            let cutoff = chrono::Utc::now().timestamp_millis()
                                - (days as i64) * 24 * 60 * 60 * 1000;
                            let _ = state.db.prune_before(cutoff);
                            // Force the next sync to fetch mail for the new period.
                            for account in state.db.accounts().unwrap_or_default() {
                                let history = state
                                    .db
                                    .sync_state(&account.id)
                                    .ok()
                                    .flatten()
                                    .and_then(|s| s.0);
                                let _ = state.db.set_sync_state(
                                    &account.id,
                                    history.as_deref(),
                                    chrono::Utc::now().timestamp_millis(),
                                    false,
                                );
                            }
                            last_sync_ms = 0;
                            let _ = evt_tx.send(Event::Toast {
                                message: format!("Cache now keeps mail from the last {days} days"),
                                error: false,
                            });
                            let _ = evt_tx.send(Event::Refresh);
                        }
                        Command::LoadThread { account_id, thread_id } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                match sync::refresh_thread(&state, &account, &thread_id).await {
                                    Ok(detail) => { let _ = evt_tx.send(Event::ThreadLoaded(detail)); }
                                    Err(e) => {
                                        // Offline or deleted: fall back to cache.
                                        if let Ok(Some(detail)) = state.db.thread_detail(&account_id, &thread_id) {
                                            let _ = evt_tx.send(Event::ThreadLoaded(detail));
                                        } else if e.contains("404") || e.contains("Not Found") {
                                            let _ = state.db.remove_thread(&account_id, &thread_id);
                                            let _ = evt_tx.send(Event::ThreadRemoved { account_id, thread_id });
                                        } else {
                                            let _ = evt_tx.send(Event::Toast { message: format!("Could not load the conversation: {e}"), error: true });
                                        }
                                    }
                                }
                            }
                        }
                        Command::MarkRead { account_id, thread_id, unread } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                run_op(&evt_tx, sync::mark_unread(&state, &account, &thread_id, unread)).await;
                            }
                        }
                        Command::ToggleStar { account_id, thread_id, starred } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                run_op(&evt_tx, sync::toggle_star(&state, &account, &thread_id, starred)).await;
                            }
                        }
                        Command::Archive { account_id, thread_id } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                run_op(&evt_tx, sync::archive_thread(&state, &account, &thread_id)).await;
                            }
                        }
                        Command::Trash { account_id, thread_id } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                match sync::trash_thread(&state, &account, &thread_id).await {
                                    Ok(detail) => { let _ = evt_tx.send(Event::ThreadLoaded(detail)); let _ = evt_tx.send(Event::Refresh); }
                                    Err(e) => { let _ = evt_tx.send(Event::Toast { message: format!("Could not move to trash: {e}"), error: true }); }
                                }
                            }
                        }
                        Command::Untrash { account_id, thread_id } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                run_op(&evt_tx, sync::untrash_thread(&state, &account, &thread_id)).await;
                            }
                        }
                        Command::DeleteForever { account_id, thread_id } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                match sync::delete_thread_permanently(&state, &account, &thread_id).await {
                                    Ok(_) => { let _ = evt_tx.send(Event::ThreadRemoved { account_id, thread_id }); let _ = evt_tx.send(Event::Refresh); }
                                    Err(e) => { let _ = evt_tx.send(Event::Toast { message: format!("Could not delete: {e}"), error: true }); }
                                }
                            }
                        }
                        Command::Spam { account_id, thread_id, spam } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                run_op(&evt_tx, sync::mark_spam(&state, &account, &thread_id, spam)).await;
                            }
                        }
                        Command::ChangeLabel { account_id, thread_id, label_id, add } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                run_op(&evt_tx, sync::change_thread_label(&state, &account, &thread_id, &label_id, add)).await;
                            }
                        }
                        Command::Send { request, account_id, draft } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                let from = lunamail_core::Address::new(account.name.clone(), account.email.clone());
                                match sync::send_draft(&state, &account, &draft, from).await {
                                    Ok(detail) => { let _ = evt_tx.send(Event::Sent { request, detail }); let _ = evt_tx.send(Event::Refresh); }
                                    Err(e) => { let _ = evt_tx.send(Event::Toast { message: format!("Could not send: {e}"), error: true }); let _ = evt_tx.send(Event::SentFailed { request }); }
                                }
                            }
                        }
                        Command::SaveDraft { request, account_id, draft } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                let from = lunamail_core::Address::new(account.name.clone(), account.email.clone());
                                match sync::save_draft(&state, &account, &draft, from).await {
                                    Ok(draft_id) => {
                                        let _ = evt_tx.send(Event::DraftSaved { request, draft_id });
                                        // Update the cached draft list quietly.
                                        if let Some(thread) = draft.thread_id.clone() {
                                            let _ = sync::refresh_thread(&state, &account, &thread).await;
                                        }
                                        let _ = evt_tx.send(Event::Refresh);
                                    }
                                    Err(e) => { let _ = evt_tx.send(Event::Toast { message: format!("Could not save the draft: {e}"), error: true }); }
                                }
                            }
                        }
                        Command::DeleteDraft { account_id, draft_id } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                match sync::delete_draft(&state, &account, &draft_id).await {
                                    Ok(_) => { let _ = evt_tx.send(Event::Refresh); }
                                    Err(e) => { let _ = evt_tx.send(Event::Toast { message: format!("Could not delete the draft: {e}"), error: true }); }
                                }
                            }
                        }
                        Command::OpenAttachment { request, account_id, message_id, attachment_id, filename } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                match sync::fetch_attachment(&state, &account, &message_id, &attachment_id).await {
                                    Ok(bytes) => {
                                        let dir = std::env::temp_dir().join("lunamail-attachments");
                                        let _ = std::fs::create_dir_all(&dir);
                                        let safe_name = std::path::Path::new(&filename)
                                            .file_name()
                                            .map(|s| s.to_string_lossy().to_string())
                                            .filter(|s| !s.is_empty())
                                            .unwrap_or_else(|| "attachment".into());
                                        let safe = safe_name.replace(['/', '\\'], "_");
                                        let path = dir.join(if safe.is_empty() { "attachment".into() } else { safe });
                                        match std::fs::write(&path, &bytes) {
                                            Ok(_) => {
                                                let open_res = open::that_detached(&path);
                                                let _ = evt_tx.send(Event::AttachmentOpened {
                                                    request,
                                                    ok: open_res.is_ok(),
                                                    message: if open_res.is_ok() { format!("Opened {}", path.display()) } else { format!("Saved to {}", path.display()) },
                                                });
                                            }
                                            Err(e) => { let _ = evt_tx.send(Event::AttachmentOpened { request, ok: false, message: format!("Could not save the attachment: {e}") }); }
                                        }
                                    }
                                    Err(e) => { let _ = evt_tx.send(Event::AttachmentOpened { request, ok: false, message: format!("Could not download the attachment: {e}") }); }
                                }
                            }
                        }
                        Command::SaveAttachment { request, account_id, message_id, attachment_id, filename, path } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                match sync::fetch_attachment(&state, &account, &message_id, &attachment_id).await {
                                    Ok(bytes) => match std::fs::write(&path, &bytes) {
                                        Ok(_) => { let _ = evt_tx.send(Event::AttachmentOpened { request, ok: true, message: format!("Saved {} to {}", filename, path) }); }
                                        Err(e) => { let _ = evt_tx.send(Event::AttachmentOpened { request, ok: false, message: format!("Could not save: {e}") }); }
                                    },
                                    Err(e) => { let _ = evt_tx.send(Event::AttachmentOpened { request, ok: false, message: format!("Could not download: {e}") }); }
                                }
                            }
                        }
                        Command::Thumbnail { key, account_id, message_id, attachment_id, filename, kind } => {
                            let account = account_by_id(&state, &account_id);
                            let (st, tx, slots) = (state.clone(), evt_tx.clone(), thumbnail_slots.clone());
                            tokio::spawn(async move {
                                let _slot = slots.acquire_owned().await;
                                let bytes = match account {
                                    Some(account) => sync::fetch_attachment(&st, &account, &message_id, &attachment_id).await.ok(),
                                    None => None,
                                };
                                let preview = match bytes {
                                    Some(bytes) => tokio::task::spawn_blocking(move || crate::thumbnail::in_child(kind, &filename, bytes))
                                        .await
                                        .ok()
                                        .flatten(),
                                    None => None,
                                };
                                let _ = tx.send(Event::Thumbnail { key, preview });
                            });
                        }
                        Command::FetchInline { account_id, message_id, attachment_id, content_id, mime } => {
                            if let Some(account) = account_by_id(&state, &account_id) {
                                if let Ok(bytes) = sync::fetch_attachment(&state, &account, &message_id, &attachment_id).await {
                                    let _ = evt_tx.send(Event::InlineImage { content_id, mime, bytes });
                                }
                            }
                        }
                    }
                }
            }
        }
    });

    Worker {
        tx: cmd_tx,
        events: evt_rx,
        paused,
    }
}

async fn run_op(tx: &UnboundedSender<Event>, fut: impl std::future::Future<Output = Result<ThreadDetail, String>>) {
    match fut.await {
        Ok(detail) => {
            let _ = tx.send(Event::ThreadLoaded(detail));
            let _ = tx.send(Event::Refresh);
        }
        Err(e) => {
            let _ = tx.send(Event::Toast {
                message: format!("Action failed: {e}"),
                error: true,
            });
        }
    }
}

#[allow(dead_code)]
pub fn thread_in_db(state: &SharedState, account_id: &str, thread_id: &str) -> Option<ThreadSummary> {
    state
        .db
        .thread_detail(account_id, thread_id)
        .ok()
        .flatten()
        .map(|d| d.summary)
}
