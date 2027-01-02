use crate::compose;
use crate::attachment_cards;
use crate::html_view;
use crate::icons::{self, Icon};
use crate::notify;
use crate::settings::{step_zoom, 
    Settings, ThemeMode, CACHE_DAY_OPTIONS, DEFAULT_TRACKPAD_SCROLL_SPEED,
    DEFAULT_WHEEL_SCROLL_SPEED, TRACKPAD_SCROLL_RANGE, WHEEL_SCROLL_RANGE,
};
use crate::theme::{self, Palette};
use crate::tray::TrayHandle;
use crate::worker::{Command, Event, TrayAction};
use base64::Engine as _;
use eframe::egui::{
    self, Align, Align2, Color32, Context, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin,
    Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2, ViewportCommand,
};
use lunamail_core::sync::{self, SharedState};
use lunamail_core::{Account, Draft, Label, LabelKind, MessageFull, ThreadDetail, ThreadSummary};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

const SIDEBAR_COLLAPSED: f32 = 72.0;

#[derive(Debug, Clone, PartialEq)]
enum Selection {
    Inbox,
    Starred,
    Sent,
    Drafts,
    Important,
    Scheduled,
    Spam,
    Trash,
    AllMail,
    Label(String),
}

impl Selection {
    fn label_id(&self) -> Option<&str> {
        match self {
            Selection::Inbox => Some("INBOX"),
            Selection::Starred => Some("STARRED"),
            Selection::Sent => Some("SENT"),
            Selection::Drafts => Some("DRAFT"),
            Selection::Important => Some("IMPORTANT"),
            Selection::Scheduled => Some("SCHEDULED"),
            Selection::Spam => Some("SPAM"),
            Selection::Trash => Some("TRASH"),
            Selection::AllMail => None,
            Selection::Label(id) => Some(id.as_str()),
        }
    }
}

/// One Gmail listing (a folder or a search), loaded page by page.


#[derive(Default)]
struct Remote {
    key: String,
    account: String,
    label: Option<String>,
    query: Option<String>,
    rows: Vec<ThreadSummary>,
    next: Option<String>,
    requested: Option<String>,
    pages: u32,
    loading: bool,
    refreshing: bool,
    error: Option<String>,
    fetched: Option<std::time::Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SectionFilter {
    All,
    Unread,
    Starred,
    Attachment,
    Last7Days,
    From,
    To,
}

impl SectionFilter {
    const ALL: [SectionFilter; 7] = [
        Self::All,
        Self::Unread,
        Self::Starred,
        Self::Attachment,
        Self::Last7Days,
        Self::From,
        Self::To,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All mail",
            Self::Unread => "Unread only",
            Self::Starred => "Starred",
            Self::Attachment => "Has attachment",
            Self::Last7Days => "Last 7 days",
            Self::From => "From person",
            Self::To => "To person",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SizeOp {
    Greater,
    Less,
}

impl SizeOp {
    fn gmail(self) -> &'static str {
        match self {
            Self::Greater => "larger",
            Self::Less => "smaller",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SizeUnit {
    Kb,
    Mb,
    Gb,
}

impl SizeUnit {
    const ALL: [(Self, &'static str); 3] =
        [(Self::Kb, "KB"), (Self::Mb, "MB"), (Self::Gb, "GB")];

    fn gmail(self) -> &'static str {
        match self {
            Self::Kb => "K",
            Self::Mb => "M",
            Self::Gb => "G",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DateWithin {
    Any,
    Day1,
    Day3,
    Week1,
    Week2,
    Month1,
    Month3,
    Month6,
    Year1,
}

impl DateWithin {
    const ALL: [(Self, &'static str); 9] = [
        (Self::Any, "Any time"),
        (Self::Day1, "1 day"),
        (Self::Day3, "3 days"),
        (Self::Week1, "1 week"),
        (Self::Week2, "2 weeks"),
        (Self::Month1, "1 month"),
        (Self::Month3, "3 months"),
        (Self::Month6, "6 months"),
        (Self::Year1, "1 year"),
    ];

    fn days(self) -> Option<i64> {
        match self {
            Self::Any => None,
            Self::Day1 => Some(1),
            Self::Day3 => Some(3),
            Self::Week1 => Some(7),
            Self::Week2 => Some(14),
            Self::Month1 => Some(30),
            Self::Month3 => Some(90),
            Self::Month6 => Some(180),
            Self::Year1 => Some(365),
        }
    }

    fn gmail(self) -> Option<&'static str> {
        match self {
            Self::Any => None,
            Self::Day1 => Some("1d"),
            Self::Day3 => Some("3d"),
            Self::Week1 => Some("1w"),
            Self::Week2 => Some("2w"),
            Self::Month1 => Some("1m"),
            Self::Month3 => Some("3m"),
            Self::Month6 => Some("6m"),
            Self::Year1 => Some("1y"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchScope {
    AllMail,
    Inbox,
    Sent,
    Drafts,
    Spam,
    Trash,
    Starred,
}

impl SearchScope {
    const ALL: [(Self, &'static str); 7] = [
        (Self::AllMail, "All Mail"),
        (Self::Inbox, "Inbox"),
        (Self::Sent, "Sent"),
        (Self::Drafts, "Drafts"),
        (Self::Spam, "Spam"),
        (Self::Trash, "Trash"),
        (Self::Starred, "Starred"),
    ];

    fn in_operator(self) -> Option<&'static str> {
        match self {
            Self::AllMail | Self::Starred => None,
            Self::Inbox => Some("inbox"),
            Self::Sent => Some("sent"),
            Self::Drafts => Some("drafts"),
            Self::Spam => Some("spam"),
            Self::Trash => Some("trash"),
        }
    }

    fn selection(self) -> Selection {
        match self {
            Self::AllMail => Selection::AllMail,
            Self::Inbox => Selection::Inbox,
            Self::Sent => Selection::Sent,
            Self::Drafts => Selection::Drafts,
            Self::Spam => Selection::Spam,
            Self::Trash => Selection::Trash,
            Self::Starred => Selection::Starred,
        }
    }
}

#[derive(Debug, Clone)]
struct SearchOptions {
    from: String,
    to: String,
    subject: String,
    includes: String,
    excludes: String,
    size_op: SizeOp,
    size_value: String,
    size_unit: SizeUnit,
    date_within: DateWithin,
    after_date: String,
    scope: SearchScope,
    has_attachment: bool,
    exclude_chats: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            from: String::new(),
            to: String::new(),
            subject: String::new(),
            includes: String::new(),
            excludes: String::new(),
            size_op: SizeOp::Greater,
            size_value: String::new(),
            size_unit: SizeUnit::Mb,
            date_within: DateWithin::Any,
            after_date: String::new(),
            scope: SearchScope::AllMail,
            has_attachment: false,
            exclude_chats: false,
        }
    }
}

impl SearchOptions {
    fn clear(&mut self) {
        *self = Self::default();
    }

    fn is_active(&self) -> bool {
        !self.from.trim().is_empty()
            || !self.to.trim().is_empty()
            || !self.subject.trim().is_empty()
            || !self.includes.trim().is_empty()
            || !self.excludes.trim().is_empty()
            || !self.size_value.trim().is_empty()
            || self.date_within != DateWithin::Any
            || !self.after_date.trim().is_empty()
            || self.scope != SearchScope::AllMail
            || self.has_attachment
            || self.exclude_chats
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BulkAction {
    MarkAllRead,
    MarkRead,
    MarkUnread,
    Archive,
    Trash,
}

#[derive(Debug, Clone)]
enum LoginState {
    Idle,
    Waiting(String),
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecipientField {
    To,
    Cc,
    Bcc,
}

impl RecipientField {
    fn label(self) -> &'static str {
        match self {
            Self::To => "To",
            Self::Cc => "Cc",
            Self::Bcc => "Bcc",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::To => "compose_to_input",
            Self::Cc => "compose_cc_input",
            Self::Bcc => "compose_bcc_input",
        }
    }
}

#[derive(Clone, Copy)]
enum FmtAction {
    Bold,
    Italic,
    Underline,
    Link,
    Bullet,
    Numbered,
    Quote,
    Indent,
    Outdent,
}

#[derive(Debug, Clone)]
struct ComposeState {
    request: u64,
    account_id: String,
    draft: Draft,
    sending: bool,
    show_cc: bool,
    show_bcc: bool,
    saved_snapshot: String,
    last_autosave: Instant,
    show_attach: bool,
    /// Undo Send: when set, the message leaves at this time.
    send_at: Option<std::time::Instant>,
    /// Short status line for the last paste (text, image or files).
    paste_status: Option<String>,
    paste_status_at: Instant,
    contacts: Vec<(String, String)>,
    to_input: String,
    cc_input: String,
    bcc_input: String,
    suggest_field: Option<RecipientField>,
    suggestion_index: usize,
    recipient_error: Option<(RecipientField, String)>,
    spans: Vec<compose::InlineSpan>,
    body_selection: (usize, usize),
    body_cursor: usize,
    link_prompt: Option<(usize, usize, String)>,
    confirm_discard: bool,
    saving_draft: bool,
    manual_save: bool,
    pending_save_snapshot: Option<String>,
    attachment_note: Option<String>,
    /// Warning shown in a modal when an attachment is too large to add.
    attachment_warning: Option<String>,
    last_body: String,
    schedule_mode: bool,
    schedule_minutes: String,
}

impl ComposeState {
    fn snapshot(&self) -> String {
        let styles: String = self
            .spans
            .iter()
            .map(|s| format!("{:?}:{}:{};", s.style, s.start, s.end))
            .collect();
        format!(
            "{}|{}|{}|{}|{}|{}|{}",
            self.draft.to,
            self.draft.cc,
            self.draft.bcc,
            self.draft.subject,
            self.draft.body,
            self.draft.attachments.join(";"),
            styles
        )
    }

    fn recipients(&self, field: RecipientField) -> &str {
        match field {
            RecipientField::To => &self.draft.to,
            RecipientField::Cc => &self.draft.cc,
            RecipientField::Bcc => &self.draft.bcc,
        }
    }

    fn set_recipients(&mut self, field: RecipientField, value: String) {
        match field {
            RecipientField::To => self.draft.to = value,
            RecipientField::Cc => self.draft.cc = value,
            RecipientField::Bcc => self.draft.bcc = value,
        }
    }

    fn input(&self, field: RecipientField) -> &str {
        match field {
            RecipientField::To => &self.to_input,
            RecipientField::Cc => &self.cc_input,
            RecipientField::Bcc => &self.bcc_input,
        }
    }

    fn input_mut(&mut self, field: RecipientField) -> &mut String {
        match field {
            RecipientField::To => &mut self.to_input,
            RecipientField::Cc => &mut self.cc_input,
            RecipientField::Bcc => &mut self.bcc_input,
        }
    }

    fn set_input(&mut self, field: RecipientField, value: String) {
        *self.input_mut(field) = value;
    }

    fn add_recipient(&mut self, field: RecipientField, entry: &str) {
        let entry = entry.trim();
        if entry.is_empty() {
            return;
        }
        let current = self.recipients(field).to_string();
        let mut list: Vec<String> = split_recipients(&current)
            .into_iter()
            .map(|s| s.to_string())
            .collect();
        if list
            .iter()
            .any(|r| compose::email_address(r).eq_ignore_ascii_case(compose::email_address(entry)))
        {
            return;
        }
        list.push(entry.to_string());
        self.set_recipients(field, list.join(", "));
    }

    fn remove_recipient(&mut self, field: RecipientField, index: usize) {
        let current = self.recipients(field).to_string();
        let mut list: Vec<String> = split_recipients(&current)
            .into_iter()
            .map(|s| s.to_string())
            .collect();
        if index < list.len() {
            list.remove(index);
        }
        self.set_recipients(field, list.join(", "));
    }

    fn clear_input(&mut self, field: RecipientField) {
        self.set_input(field, String::new());
    }

    fn set_paste_status(&mut self, message: impl Into<String>) {
        self.paste_status = Some(message.into());
        self.paste_status_at = Instant::now();
    }

    fn has_content(&self) -> bool {
        !self.draft.to.trim().is_empty()
            || !self.cc_input.trim().is_empty()
            || !self.bcc_input.trim().is_empty()
            || !self.to_input.trim().is_empty()
            || !self.draft.subject.trim().is_empty()
            || !self.draft.body.trim().is_empty()
            || !self.draft.attachments.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyncState {
    Idle,
    Syncing,
    Paused,
    Error,
}

#[derive(Debug, Clone)]
struct Toast {
    text: String,
    error: bool,
    born: Instant,
}

enum RowAction {
    Open(String),
    ToggleStar { thread_id: String, starred: bool },
    ToggleRead { thread_id: String, unread: bool },
    Archive(String),
    Trash(String),
}

/// Cached card heights for one thread in the reader.
struct ReaderHeights {
    width: f32,
    keys: Vec<(usize, usize, u32)>,
    heights: Vec<f32>,
}

/// Fallback wheel pixels per line when the configured line scroll speed is not valid.
const SMOOTH_LINE_PX: f32 = 170.0;

/// Direct scrolling that follows the wheel, trackpad and momentum like a
/// scroll-bar drag: the view moves as soon as input arrives, with no glide lag.
struct SmoothScroll {
    current: f32,
    max: f32,
    viewport: f32,
    applied: bool,
}

impl Default for SmoothScroll {
    fn default() -> Self {
        Self {
            current: 0.0,
            max: 0.0,
            viewport: 0.0,
            applied: false,
        }
    }
}

impl SmoothScroll {
    fn pump(&mut self, ui: &Ui, hovered: bool, touchpad_scale: f32) {
        self.applied = false;
        // Follow the configured line scroll speed, so user sensitivity is kept.
        let line_px = ui.ctx().options(|o| o.input_options.line_scroll_speed);
        let line_px = if line_px.is_finite() && line_px > 0.0 {
            line_px
        } else {
            SMOOTH_LINE_PX
        };
        let page_px = if self.viewport.is_finite() && self.viewport > 0.0 {
            self.viewport
        } else {
            400.0
        };
        if hovered {
            ui.input(|i| {
                for event in &i.events {
                    if let egui::Event::MouseWheel {
                        unit,
                        delta,
                        phase,
                        source,
                        modifiers,
                    } = event
                    {
                        if matches!(phase, egui::TouchPhase::End | egui::TouchPhase::Cancel) {
                            continue;
                        }
                        if modifiers.shift || modifiers.alt {
                            continue;
                        }
                        // Positive Y moves content down, which scrolls toward the top.
                        let down = match unit {
                            egui::MouseWheelUnit::Point => -delta.y,
                            egui::MouseWheelUnit::Line => -delta.y * line_px,
                            egui::MouseWheelUnit::Page => -delta.y * page_px,
                        };
                        // On Linux and Windows egui reports trackpad events with an
                        // unknown source. A pixel delta or a fractional line delta
                        // comes from a touchpad, so apply the trackpad speed there.
                        let touchpad = match unit {
                            egui::MouseWheelUnit::Point => matches!(
                                source,
                                egui::MouseWheelSource::Trackpad
                                    | egui::MouseWheelSource::Momentum
                                    | egui::MouseWheelSource::Unknown
                            ),
                            egui::MouseWheelUnit::Line => {
                                matches!(source, egui::MouseWheelSource::Trackpad)
                                    || (matches!(source, egui::MouseWheelSource::Unknown)
                                        && delta.y.fract() != 0.0)
                            }
                            egui::MouseWheelUnit::Page => false,
                        };
                        if touchpad {
                            self.follow_direct(down * touchpad_scale);
                        } else {
                            self.follow_direct(down);
                        }
                    }
                }
            });
        }
    }

    /// Move the view at once by the input delta, clamped to the content bounds.
    fn follow_direct(&mut self, delta: f32) {
        if self.applied && delta == 0.0 {
            return;
        }
        let max = self.max.max(0.0);
        self.current = (self.current + delta).clamp(0.0, max);
        self.applied = true;
    }

    /// Offset to force on the scroll area this frame, if we are driving it.
    fn applied_offset(&self) -> Option<f32> {
        self.applied.then_some(self.current)
    }

    /// Follow any scroll change made by other means (scroll bar, focus, scroll-to).
    fn finish(&mut self, offset: f32, content: f32, viewport: f32) {
        self.viewport = viewport;
        self.max = (content - viewport).max(0.0);
        if !self.applied || (offset - self.current).abs() > 1.0 {
            self.current = offset.clamp(0.0, self.max);
        }
    }
}

#[derive(Clone)]
struct ScheduledSend {
    due: std::time::Instant,
    account_id: String,
    draft: Draft,
    request: u64,
}

pub struct LunaApp {
    /// Dropdown filter used outside search.
    section_filter: SectionFilter,
    /// Person filters for the section dropdown: sender and recipient.
    from_filter: String,
    to_filter: String,
    /// Gmail-style advanced search options.
    search_opts: SearchOptions,
    /// Thread ids ticked with the row checkboxes.
    checked: std::collections::HashSet<String>,
    widget_tick: std::time::Instant,
    state: SharedState,
    settings: Settings,
    cmd: UnboundedSender<Command>,
    events: UnboundedReceiver<Event>,
    tray: Option<TrayHandle>,
    tray_tx: UnboundedSender<TrayAction>,
    tray_actions: UnboundedReceiver<TrayAction>,
    accounts: Vec<Account>,
    active_account: Option<String>,
    labels: Vec<Label>,
    folder: Selection,
    threads: Vec<ThreadSummary>,
    search: String,
    last_search: String,
    selected: Option<ThreadDetail>,
    selected_id: Option<String>,
    loading_thread: bool,
    needs_refresh: bool,
    #[allow(dead_code)]
    needs_reload: bool,
    sync_state: SyncState,
    sync_message: String,
    paused: bool,
    last_sync: Option<i64>,
    login: LoginState,
    compose: Option<ComposeState>,
    scheduled: Vec<ScheduledSend>,
    settings_open: bool,
    toasts: Vec<Toast>,
    next_request: u64,
    last_theme_key: Option<(bool, [u8; 3])>,
    /// Cached texture for the application icon shown in the top bar and login card.
    logo_tex: Option<egui::TextureHandle>,
    last_tray_state: Option<(u32, bool, bool)>,
    quitting: bool,
    hidden: bool,
    #[allow(dead_code)]
    narrow_reader: bool,
    last_click: Option<(String, Instant)>,
    total_unread: u32,
    start_hidden: bool,
    screenshot_path: Option<std::path::PathBuf>,
    frame_count: u32,
    remote_query: Option<String>,
    remote: Remote,
    compose_min: bool,
    /// Other open drafts; `compose` is the one on screen.
    parked: Vec<ComposeState>,
    /// Commands that reverse the latest archive/delete batch, and its time.
    undo: std::cell::RefCell<(Vec<Command>, Option<std::time::Instant>)>,
    compose_full: bool,
    focus_search: bool,
    sidebar_collapsed: bool,
    images: html_view::ImageStore,
    avatars: crate::avatars::AvatarStore,
    thumbs: attachment_cards::ThumbStore,
    /// Measured heights of reader message cards, so off-screen cards are skipped.
    reader_heights: std::collections::HashMap<String, ReaderHeights>,
    inbox_scroll: SmoothScroll,
    reader_scroll: SmoothScroll,
    /// Raw source shown by "Show original" in the reader.
    reader_original: Option<String>,
    /// Action waiting for a second click in the Storage card.
    storage_confirm: Option<StorageConfirm>,
    /// Clipboard read running on the arboard worker thread.
    clip_paste_rx: Option<std::sync::mpsc::Receiver<ClipboardRead>>,
    /// Pasted files waiting for the compose page to add them.
    pending_paste_files: Vec<std::path::PathBuf>,
    /// A paste status produced outside the compose page (for example "Nothing to paste").
    paste_status_msg: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StorageConfirm {
    SignOut,
    RemoveAppData,
}

impl LunaApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        state: SharedState,
        settings: Settings,
        cmd: UnboundedSender<Command>,
        events: UnboundedReceiver<Event>,
        tray: Option<TrayHandle>,
        tray_tx: UnboundedSender<TrayAction>,
        tray_actions: UnboundedReceiver<TrayAction>,
        start_hidden: bool,
        screenshot_path: Option<std::path::PathBuf>,
    ) -> Self {
        theme::load_fonts(&cc.egui_ctx);
        let sidebar_collapsed = settings.sidebar_collapsed;
        let mut app = Self {
            state,
            settings,
            cmd,
            events,
            tray,
            tray_tx,
            tray_actions,
            accounts: Vec::new(),
            active_account: None,
            labels: Vec::new(),
            folder: Selection::Inbox,
            threads: Vec::new(),
            search: String::new(),
            last_search: String::new(),
            selected: None,
            selected_id: None,
            loading_thread: false,
            needs_refresh: true,
            needs_reload: true,
            sync_state: SyncState::Idle,
            sync_message: String::new(),
            paused: false,
            last_sync: None,
            login: LoginState::Idle,
            compose: None,
            scheduled: Vec::new(),
            section_filter: SectionFilter::All,
            from_filter: String::new(),
            to_filter: String::new(),
            search_opts: SearchOptions::default(),
            checked: std::collections::HashSet::new(),
            widget_tick: std::time::Instant::now(),
            settings_open: false,
            toasts: Vec::new(),
            next_request: 1,
            last_theme_key: None,
            logo_tex: None,
            last_tray_state: None,
            quitting: false,
            hidden: false,
            narrow_reader: false,
            last_click: None,
            total_unread: 0,
            start_hidden,
            screenshot_path,
            frame_count: 0,
            remote_query: None,
            remote: Remote::default(),
            compose_min: false,
            parked: Vec::new(),
            undo: Default::default(),
            compose_full: false,
            focus_search: false,
            sidebar_collapsed,
            images: html_view::ImageStore::new(),
            avatars: crate::avatars::AvatarStore::new(),
            thumbs: Default::default(),
            reader_heights: std::collections::HashMap::new(),
            inbox_scroll: SmoothScroll::default(),
            reader_scroll: SmoothScroll::default(),
            reader_original: None,
            storage_confirm: None,
            clip_paste_rx: None,
            pending_paste_files: Vec::new(),
            paste_status_msg: None,
        };
        app.reload();
        app
    }

    /// Handles Ctrl+C/X/V ourselves through one arboard worker. eframe's
    /// clipboard stays off, so egui-winit does not create a second Wayland data
    /// device that would steal file drops on Hyprland.
    fn handle_clipboard(&mut self, ctx: &Context) {
        if let Some(rx) = &self.clip_paste_rx {
            match rx.try_recv() {
                Ok(ClipboardRead::Files(files)) => {
                    self.clip_paste_rx = None;
                    if self.compose.is_some() {
                        self.pending_paste_files.extend(files);
                    } else {
                        self.toast("Open a new message to attach files", true);
                    }
                }
                Ok(ClipboardRead::Text(text)) => {
                    self.clip_paste_rx = None;
                    if let Some(files) = paths_from_pasted_text(&text) {
                        if self.compose.is_some() {
                            self.pending_paste_files.extend(files);
                        } else {
                            self.toast("Open a new message to attach files", true);
                        }
                    } else {
                        ctx.input_mut(|i| i.events.push(egui::Event::Paste(text)));
                    }
                }
                Ok(ClipboardRead::Empty) => {
                    self.clip_paste_rx = None;
                    self.paste_status_msg = Some("Nothing to paste".into());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.clip_paste_rx = None;
                    self.paste_status_msg = Some("Could not read the clipboard".into());
                }
            }
        }
        let (copy, cut, paste) = ctx.input(|i| {
            let (mut copy, mut cut, mut paste) = (false, false, false);
            for e in &i.events {
                if let egui::Event::Key { key, pressed: true, modifiers, .. } = e {
                    if modifiers.command && !modifiers.alt {
                        match key {
                            egui::Key::C => copy = true,
                            egui::Key::X => cut = true,
                            egui::Key::V => paste = true,
                            _ => {}
                        }
                    }
                }
            }
            (copy, cut, paste)
        });
        if copy || cut {
            ctx.input_mut(|i| {
                i.events.push(if cut { egui::Event::Cut } else { egui::Event::Copy });
            });
        }
        if paste && self.clip_paste_rx.is_none() {
            self.clip_paste_rx = Some(request_clipboard_read(ctx));
        }
    }

    /// Sends text copied inside the app to the OS clipboard.
    fn flush_clipboard_output(ctx: &Context) {
        let mut copied: Vec<String> = Vec::new();
        ctx.output_mut(|o| {
            o.commands.retain(|cmd| {
                if let egui::OutputCommand::CopyText(text) = cmd {
                    copied.push(text.clone());
                    false
                } else {
                    true
                }
            });
        });
        for text in copied {
            clipboard_write(text);
        }
    }

    fn remember_undo(&self, command: &Command) {
        let inverse = match command {
            Command::Archive { account_id, thread_id }
                if self.state.db.thread_labels(account_id, thread_id)
                    .is_ok_and(|l| l.iter().any(|l| l == "INBOX")) =>
            {
                Command::ChangeLabel {
                    account_id: account_id.clone(),
                    thread_id: thread_id.clone(),
                    label_id: "INBOX".into(),
                    add: true,
                }
            }
            Command::Trash { account_id, thread_id } => Command::Untrash {
                account_id: account_id.clone(),
                thread_id: thread_id.clone(),
            },
            _ => return,
        };
        let mut undo = self.undo.borrow_mut();
        // Commands sent within the same instant belong to one bulk action.
        if undo.1.map_or(true, |t| t.elapsed().as_millis() > 500) {
            undo.0.clear();
        }
        undo.0.push(inverse);
        undo.1 = Some(std::time::Instant::now());
    }

    /// Gmail-style "Undo" bar, bottom left, for eight seconds.
    fn ui_undo_bar(&mut self, ctx: &Context) {
        let count = {
            let undo = self.undo.borrow();
            match undo.1 {
                Some(t) if t.elapsed().as_secs() < 8 => undo.0.len(),
                _ => return,
            }
        };
        let mut clicked = false;
        egui::Area::new(egui::Id::unique("lunamail_undo_bar"))
            .order(egui::Order::Foreground)
            .anchor(Align2::LEFT_BOTTOM, Vec2::new(20.0, -20.0))
            .show(ctx, |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("{count} conversation(s) moved"));
                        clicked = ui.button("Undo").clicked();
                    });
                });
            });
        if clicked {
            let commands = std::mem::take(&mut *self.undo.borrow_mut()).0;
            for command in commands {
                self.send(command);
            }
            self.needs_refresh = true;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn send(&self, cmd: Command) {
        self.remember_undo(&cmd);
        let _ = self.cmd.send(cmd);
    }

    fn active_account(&self) -> Option<&Account> {
        let id = self.active_account.as_ref()?;
        self.accounts.iter().find(|a| &a.id == id)
    }

    /// Gmail query built from the search box text and advanced options.
    fn composed_query(&self) -> String {
        gmail_query(self.search.trim(), &self.search_opts)
    }

    fn run_search(&mut self) {
        let q = self.composed_query();
        if q.is_empty() {
            return;
        }
        self.remote_query = Some(q.clone());
        self.last_search = self.search.trim().to_string();
        self.folder = self.search_opts.scope.selection();
        self.checked.clear();
        self.needs_refresh = true;
        self.remote = Remote::default();
    }

    /// Gmail-style "Show search options" panel opened from the sliders icon.
    fn search_options_popup(&mut self, resp: &egui::Response, p: &Palette) {
        let mut changed = false;
        let mut run = false;
        // Keep the options panel open while clicking or typing inside its text
        // fields; the default menu behavior closes on any click.
        egui::Popup::menu(resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
            ui.set_width(560.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_space(6.0);
            changed |= option_text_row(ui, p, "From", &mut self.search_opts.from, "opt_from");
            changed |= option_text_row(ui, p, "To", &mut self.search_opts.to, "opt_to");
            changed |= option_text_row(ui, p, "Subject", &mut self.search_opts.subject, "opt_subject");
            changed |= option_text_row(
                ui,
                p,
                "Includes the words",
                &mut self.search_opts.includes,
                "opt_includes",
            );
            changed |= option_text_row(
                ui,
                p,
                "Doesn't have",
                &mut self.search_opts.excludes,
                "opt_excludes",
            );
            ui.horizontal(|ui| {
                option_label(ui, p, "Size");
                changed |= option_dropdown(
                    ui,
                    p,
                    "opt_size_op",
                    &mut self.search_opts.size_op,
                    &[(SizeOp::Greater, "greater than"), (SizeOp::Less, "less than")],
                    150.0,
                );
                ui.add_space(6.0);
                changed |= option_input(
                    ui,
                    p,
                    egui::Id::unique("opt_size_value"),
                    90.0,
                    |ui| {
                        ui.add(
                            TextEdit::singleline(&mut self.search_opts.size_value)
                                .id(egui::Id::unique("opt_size_value"))
                                .hint_text(RichText::new("0").color(p.text_faint))
                                .frame(Frame::new())
                                .desired_width(90.0)
                                .font(FontId::proportional(13.5)),
                        )
                        .changed()
                    },
                );
                ui.add_space(6.0);
                changed |= option_dropdown(
                    ui,
                    p,
                    "opt_size_unit",
                    &mut self.search_opts.size_unit,
                    &SizeUnit::ALL,
                    80.0,
                );
            });
            ui.horizontal(|ui| {
                option_label(ui, p, "Date within");
                changed |= option_dropdown(
                    ui,
                    p,
                    "opt_date_within",
                    &mut self.search_opts.date_within,
                    &DateWithin::ALL,
                    140.0,
                );
                ui.add_space(6.0);
                changed |= option_input(
                    ui,
                    p,
                    egui::Id::unique("opt_after_date"),
                    180.0,
                    |ui| {
                        ui.add(
                            TextEdit::singleline(&mut self.search_opts.after_date)
                                .id(egui::Id::unique("opt_after_date"))
                                .hint_text(
                                    RichText::new("After date (YYYY-MM-DD)")
                                        .color(p.text_faint),
                                )
                                .frame(Frame::new())
                                .desired_width(180.0)
                                .font(FontId::proportional(13.5)),
                        )
                        .changed()
                    },
                );
            });
            ui.horizontal(|ui| {
                option_label(ui, p, "Search");
                changed |= option_dropdown(
                    ui,
                    p,
                    "opt_scope",
                    &mut self.search_opts.scope,
                    &SearchScope::ALL,
                    200.0,
                );
            });
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                changed |= ui
                    .checkbox(
                        &mut self.search_opts.has_attachment,
                        RichText::new("Has attachment").size(13.0).color(p.text),
                    )
                    .changed();
                ui.add_space(14.0);
                changed |= ui
                    .checkbox(
                        &mut self.search_opts.exclude_chats,
                        RichText::new("Don't include chats").size(13.0).color(p.text),
                    )
                    .changed();
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(10.0);
                    let btn = egui::Button::new(
                        RichText::new("Search")
                            .size(13.5)
                            .strong()
                            .color(p.on_accent),
                    )
                    .fill(p.accent)
                    .corner_radius(CornerRadius::same(17))
                    .min_size(Vec2::new(98.0, 34.0));
                    if ui
                        .add(btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        run = true;
                        ui.close();
                    }
                    ui.add_space(6.0);
                    ui.add_enabled(
                        false,
                        egui::Button::new(RichText::new("Create filter").size(13.5))
                            .corner_radius(CornerRadius::same(17))
                            .min_size(Vec2::new(110.0, 34.0)),
                    )
                    .on_disabled_hover_text("Not available in LunaMail");
                });
            });
            ui.add_space(4.0);
        });
        if changed {
            self.remote_query = None;
            self.needs_refresh = true;
        }
        if run {
            self.run_search();
        }
    }

    fn apply_bulk_action(&mut self, action: BulkAction) {
        let targets: Vec<(String, String)> = match action {
            BulkAction::MarkAllRead => self
                .threads
                .iter()
                .filter(|t| t.unread)
                .map(|t| (t.account_id.clone(), t.id.clone()))
                .collect(),
            _ => self
                .threads
                .iter()
                .filter(|t| self.checked.contains(&t.id))
                .map(|t| (t.account_id.clone(), t.id.clone()))
                .collect(),
        };
        if targets.is_empty() {
            return;
        }
        for (account_id, thread_id) in targets {
            match action {
                BulkAction::MarkAllRead | BulkAction::MarkRead => {
                    let _ = self.state.db.set_thread_unread(&account_id, &thread_id, false);
                    self.send(Command::MarkRead {
                        account_id,
                        thread_id,
                        unread: false,
                    });
                }
                BulkAction::MarkUnread => {
                    let _ = self.state.db.set_thread_unread(&account_id, &thread_id, true);
                    self.send(Command::MarkRead {
                        account_id,
                        thread_id,
                        unread: true,
                    });
                }
                BulkAction::Archive => {
                    if Some(&thread_id) == self.selected_id.as_ref() {
                        self.selected = None;
                        self.selected_id = None;
                    }
                    self.send(Command::Archive {
                        account_id,
                        thread_id,
                    });
                }
                BulkAction::Trash => {
                    if Some(&thread_id) == self.selected_id.as_ref() {
                        self.selected = None;
                        self.selected_id = None;
                    }
                    self.send(Command::Trash {
                        account_id,
                        thread_id,
                    });
                }
            }
        }
        self.checked.clear();
        self.needs_refresh = true;
    }

    fn toast(&mut self, text: impl Into<String>, error: bool) {
        let text = clean_toast_text(&text.into());
        self.toasts.push(Toast {
            text,
            error,
            born: Instant::now(),
        });
        if self.toasts.len() > 5 {
            self.toasts.remove(0);
        }
    }

    pub fn tick(&mut self, ctx: &Context) {
        let mut outgoing = Vec::new();
        for comp in &mut self.parked {
            if comp.send_at.is_some_and(|at| at <= std::time::Instant::now()) {
                comp.send_at = None;
                outgoing.push(Command::Send {
                    request: comp.request,
                    account_id: comp.account_id.clone(),
                    draft: outgoing_from_ui(&comp.draft, &comp.spans),
                });
            }
        }
        for command in outgoing {
            self.send(command);
        }
        if let Some(comp) = &mut self.compose {
            if comp.send_at.is_some_and(|at| at <= std::time::Instant::now()) {
                comp.send_at = None;
                let command = Command::Send {
                    request: comp.request,
                    account_id: comp.account_id.clone(),
                    draft: outgoing_from_ui(&comp.draft, &comp.spans),
                };
                self.send(command);
            } else if comp.send_at.is_some() {
                ctx.request_repaint_after(Duration::from_millis(200));
            }
        }
        self.handle_events(ctx);
        self.handle_tray_actions(ctx);
        self.handle_widget_commands(ctx);
        // Send scheduled emails that are due.
        let now = std::time::Instant::now();
        let mut due: Vec<ScheduledSend> = Vec::new();
        self.scheduled.retain(|s| {
            if s.due <= now {
                due.push(s.clone());
                false
            } else {
                true
            }
        });
        for s in due {
            self.send(Command::Send {
                request: s.request,
                account_id: s.account_id,
                draft: s.draft,
            });
            self.toast("Sending scheduled message", false);
        }
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub fn is_quitting(&self) -> bool {
        self.quitting
    }

    /// Rebind to a new window: textures belong to the old egui context.
    pub fn attach(&mut self, cc: &eframe::CreationContext<'_>) {
        theme::load_fonts(&cc.egui_ctx);
        self.last_theme_key = None;
        self.logo_tex = None;
        self.images = html_view::ImageStore::new();
        self.thumbs = Default::default();
        self.avatars = crate::avatars::AvatarStore::new();
    }

    fn show_window(&mut self, ctx: &Context) {
        self.hidden = false;
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }

    /// Reloads accounts, labels, threads and unread counts from the local cache.
    fn fetch_page(&mut self, page: Option<String>) {
        self.remote.loading = true;
        self.remote.error = None;
        self.remote.requested = page.clone();
        let r = &self.remote;
        self.send(Command::List {
            key: r.key.clone(),
            account_id: r.account.clone(),
            label: r.label.clone(),
            query: r.query.clone(),
            page,
        });
    }

    fn reload(&mut self) {
        self.accounts = self.state.db.accounts().unwrap_or_default();
        if self.active_account.is_none()
            || !self.accounts.iter().any(|a| Some(&a.id) == self.active_account.as_ref())
        {
            self.active_account = self.accounts.first().map(|a| a.id.clone());
            self.selected = None;
            self.selected_id = None;
        }
        self.labels = self
            .active_account
            .as_deref()
            .and_then(|id| self.state.db.labels(id).ok())
            .unwrap_or_default();

        let label_id = self.folder.label_id().map(|s| s.to_string());
        let searching = !self.search.trim().is_empty() || self.search_opts.is_active();
        // A Gmail search (entered with Enter) returns full threads; show all of
        // them. Typing only filters the locally cached list by substring.
        let remote_query = self.composed_query();
        let remote_active = self
            .remote_query
            .as_deref()
            .map(|q| q == remote_query)
            .unwrap_or(false);
        let query = if !searching || remote_active {
            None
        } else {
            Some(self.search.trim().to_string())
        };
        let mut cached: Vec<ThreadSummary> = self
            .active_account
            .as_deref()
            .and_then(|id| {
                self.state
                    .db
                    .list_threads(id, label_id.as_deref(), query.as_deref(), 300, 0)
                    .ok()
            })
            .unwrap_or_default();
        // Gmail is the source of truth for search results and folder membership.
        // The cache is shown only until the first page arrives (or when offline).
        let wanted = match (&self.active_account, self.folder.label_id()) {
            (Some(_), _) if remote_active && searching => {
                let mut q = remote_query.clone();
                if !q.contains("in:") && !q.contains("label:") {
                    q.push_str(" in:anywhere");
                }
                Some((None, Some(q)))
            }
            (Some(_), label) if !searching && label != Some("SCHEDULED") => {
                Some((label.map(str::to_string), None))
            }
            _ => None,
        };
        let mut from_gmail = false;
        if let (Some((label, query)), Some(account)) = (wanted, self.active_account.clone()) {
            let key = format!("{account}|{label:?}|{query:?}");
            let stale = self.remote.pages <= 1
                && self.remote.fetched.is_some_and(|t| t.elapsed().as_secs() > 60);
            if self.remote.key != key {
                self.remote = Remote { key, account, label, query, ..Remote::default() };
                self.fetch_page(None);
            } else if stale && !self.remote.loading {
                self.remote.refreshing = true;
                self.fetch_page(None);
            }
            if self.remote.pages > 0 {
                from_gmail = true;
                // New mail that synced after the listing was fetched.
                let newest = self.remote.rows.iter().map(|t| t.date).max().unwrap_or(0);
                cached.retain(|t| {
                    (!searching) && t.date > newest
                        && self.remote.rows.iter().all(|r| r.id != t.id)
                });
                for row in &self.remote.rows {
                    // Prefer the cached copy: it reflects local actions at once.
                    let row = self.state.db.thread_detail(&row.account_id, &row.id)
                        .ok().flatten().map_or_else(|| row.clone(), |d| d.summary);
                    let keep = self.remote.label.as_ref().map_or(true, |l| row.label_ids.contains(l));
                    if keep {
                        cached.push(row);
                    }
                }
                cached.sort_by_key(|t| std::cmp::Reverse(t.date));
            }
        } else {
            self.remote = Remote::default();
        }
        self.threads = cached;
        let week_ago = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64 - 7 * 86_400_000);
        // Gmail already applied the query; do not filter its results again.
        if searching && !from_gmail {
            let opts = self.search_opts.clone();
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64);
            self.threads.retain(|t| thread_matches_options(t, &opts, now_ms));
        } else {
            self.threads.retain(|t| match self.section_filter {
                SectionFilter::All => true,
                SectionFilter::Unread => t.unread,
                SectionFilter::Starred => t.starred,
                SectionFilter::Attachment => t.has_attachment,
                SectionFilter::Last7Days => t.date >= week_ago,
                SectionFilter::From => thread_from_matches(t, &self.from_filter),
                SectionFilter::To => thread_to_matches(t, &self.to_filter),
            });
        }
        // Trashed and spam threads belong only in their own folders. Hide them
        // from Starred, Sent, Drafts, custom labels and All Mail.
        if !searching && !matches!(self.folder, Selection::Trash | Selection::Spam) {
            self.threads.retain(|t| {
                !t.label_ids
                    .iter()
                    .any(|l| l == "TRASH" || l == "SPAM")
            });
        }
        let blocked = self.settings.blocked_senders.clone();
        if !blocked.is_empty() {
            self.threads.retain(|t| {
                !blocked
                    .iter()
                    .any(|b| b.eq_ignore_ascii_case(t.from_email.trim()))
            });
        }
        self.total_unread = self
            .accounts
            .iter()
            .map(|a| self.state.db.unread_inbox_count(&a.id).unwrap_or(0))
            .sum();
        if let Some(tray) = &self.tray {
            let syncing = self.sync_state == SyncState::Syncing;
            let state = (self.total_unread, self.paused, syncing);
            if self.last_tray_state != Some(state) {
                tray.set_state(self.total_unread, self.paused, syncing);
                self.last_tray_state = Some(state);
            }
        }
    }

    /// Requests any inline CID images referenced by the HTML body that are not
    /// cached yet. Fetched bytes come back as `Event::InlineImage`.
    fn request_inline_images(&mut self, detail: &ThreadDetail) {
        let cid_key = |raw: &str| raw.trim().trim_matches('<').trim_matches('>').trim().trim_start_matches("cid:").to_ascii_lowercase();
        for msg in &detail.messages {
            // Inline parts embedded directly in the Gmail payload need no network fetch.
            for part in &msg.inline_parts {
                if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(part.data_base64.trim()) {
                    self.images.register_cid_data(&part.content_id, &part.mime, &bytes);
                }
            }
            let Some(html) = msg.body_html.as_deref() else { continue };
            let lower = html.to_ascii_lowercase();
            let mut pos = 0usize;
            while let Some(rel) = lower[pos..].find("cid:") {
                let start = pos + rel + 4;
                let end = html[start..].find(|c: char| matches!(c, '"' | '\'' | '>' | ' ' | '\n' | '\r'))
                    .map(|e| start + e)
                    .unwrap_or(html.len());
                let cid = cid_key(&html[start..end]);
                if self.images.is_cid_missing(&cid) {
                    if let Some(att) = msg.attachments.iter().find(|a| {
                        !a.content_id.is_empty() && cid_key(&a.content_id) == cid
                    }) {
                        self.send(Command::FetchInline {
                            account_id: msg.account_id.clone(),
                            message_id: att.message_id.clone(),
                            attachment_id: att.attachment_id.clone(),
                            content_id: cid.clone(),
                            mime: att.mime.clone(),
                        });
                        self.images.mark_cid_pending(&cid);
                    }
                }
                pos = end;
            }
        }
    }

    fn select_thread(&mut self, account_id: String, thread_id: String) {
        let was_unread = self
            .state
            .db
            .thread_detail(&account_id, &thread_id)
            .ok()
            .flatten()
            .map(|d| d.summary.unread)
            .unwrap_or(false);
        self.selected_id = Some(thread_id.clone());
        self.thumbs.retry_failed();
        self.reader_original = None;
        self.loading_thread = true;
        if let Some(cached) = self
            .state
            .db
            .thread_detail(&account_id, &thread_id)
            .ok()
            .flatten()
        {
            self.selected = Some(cached);
            self.loading_thread = false;
        }
        self.send(Command::LoadThread {
            account_id: account_id.clone(),
            thread_id: thread_id.clone(),
        });
        if was_unread {
            self.send(Command::MarkRead {
                account_id,
                thread_id,
                unread: false,
            });
        }
    }

    /// Close Compose when the user goes to another folder from the sidebar.
    fn close_compose_for_navigation(&mut self) {
        if self.compose.as_ref().is_some_and(|c| c.sending) {
            return;
        }
        let Some(comp) = self.compose.take() else { return };
        if comp.has_content() {
            let snap = comp.snapshot();
            if snap != comp.saved_snapshot {
                self.send(Command::SaveDraft {
                    request: comp.request,
                    account_id: comp.account_id.clone(),
                    draft: outgoing_from_ui(&comp.draft, &comp.spans),
                });
            }
            self.toast("Draft saved", false);
        } else if let Some(id) = comp.draft.editing_draft_id.clone() {
            self.send(Command::DeleteDraft {
                account_id: comp.account_id.clone(),
                draft_id: id,
            });
        }
    }

    fn park_compose(&mut self) {
        let Some(mut comp) = self.compose.take() else { return };
        if !comp.has_content() && !comp.sending {
            return;
        }
        let snapshot = comp.snapshot();
        if !comp.sending && snapshot != comp.saved_snapshot {
            comp.saving_draft = true;
            comp.pending_save_snapshot = Some(snapshot);
            self.send(Command::SaveDraft {
                request: comp.request,
                account_id: comp.account_id.clone(),
                draft: outgoing_from_ui(&comp.draft, &comp.spans),
            });
        }
        self.parked.push(comp);
    }

    fn open_compose(&mut self, draft: Draft, account_id: String) {
        self.compose_min = false;
        self.park_compose();
        let request = self.next_request;
        self.next_request += 1;
        let mut draft = draft;
        draft.account_id = account_id.clone();
        // Suggestions come from people in recently synced mail.
        let mut seen = std::collections::HashSet::new();
        let mut contacts = Vec::new();
        for t in self.state.db.list_threads(&account_id, None, None, 1000, 0).unwrap_or_default() {
            let from = (t.from_name.clone(), t.from_email.clone());
            for (name, email) in std::iter::once(from).chain(t.participants.into_iter().map(|a| (a.name, a.email))) {
                if email.contains('@') && seen.insert(email.to_ascii_lowercase()) {
                    contacts.push((name, email));
                }
            }
        }
        let mut state = ComposeState {
            contacts,
            request,
            account_id,
            draft,
            sending: false,
            show_cc: false,
            show_bcc: false,
            saved_snapshot: String::new(),
            last_autosave: Instant::now(),
            show_attach: false,
            send_at: None,
            paste_status: None,
            paste_status_at: Instant::now(),
            to_input: String::new(),
            cc_input: String::new(),
            bcc_input: String::new(),
            suggest_field: None,
            suggestion_index: 0,
            recipient_error: None,
            spans: Vec::new(),
            body_selection: (0, 0),
            body_cursor: 0,
            link_prompt: None,
            confirm_discard: false,
            saving_draft: false,
            manual_save: false,
            pending_save_snapshot: None,
            attachment_note: None,
            attachment_warning: None,
            last_body: String::new(),
            schedule_mode: false,
            schedule_minutes: String::from("60"),
        };
        state.last_body = state.draft.body.clone();
        state.show_cc = !state.draft.cc.is_empty();
        state.show_bcc = !state.draft.bcc.is_empty();
        state.saved_snapshot = state.snapshot();
        self.compose = Some(state);
    }

    fn toggle_sidebar(&mut self) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        self.settings.sidebar_collapsed = self.sidebar_collapsed;
        self.settings.save();
    }

    // ------------------------------------------------------------------
    // Events and tray actions
    // ------------------------------------------------------------------

    fn handle_events(&mut self, ctx: &Context) {
        while let Ok(event) = self.events.try_recv() {
            // Apply send and save results to a parked draft by swapping it in.
            let request = match &event {
                Event::Sent { request, .. } | Event::SentFailed { request } | Event::DraftSaved { request, .. } => Some(*request),
                _ => None,
            };
            let parked = request.and_then(|r| self.parked.iter().position(|c| c.request == r));
            let mut active = None;
            if let Some(i) = parked {
                let comp = self.parked.remove(i);
                active = self.compose.replace(comp);
            }
            match event {
                Event::SignInStatus(msg) => {
                    self.login = LoginState::Waiting(msg);
                }
                Event::SignedIn(account) => {
                    self.login = LoginState::Idle;
                    self.active_account = Some(account.id.clone());
                    self.folder = Selection::Inbox;
                    self.toast(format!("Signed in as {}", account.email), false);
                    self.needs_refresh = true;
                }
                Event::SignInFailed(err) => {
                    self.login = LoginState::Error(err);
                }
                Event::AppDataRemoved => {
                    self.settings = Settings::default();
                    self.last_theme_key = None;
                    self.accounts.clear();
                    self.active_account = None;
                    self.labels.clear();
                    self.threads.clear();
                    self.selected = None;
                    self.selected_id = None;
                    self.compose = None;
                    self.images = html_view::ImageStore::new();
                    self.thumbs = Default::default();
                    self.avatars = crate::avatars::AvatarStore::new();
                    self.reader_heights.clear();
                    self.storage_confirm = None;
                    self.needs_refresh = true;
                    self.toast("App data and config removed".to_string(), false);
                }
                Event::SyncStarted { .. } => {
                    crate::widget::set_sync_status(true, None);
                    self.sync_state = SyncState::Syncing;
                    self.sync_message = "Checking mail…".into();
                    self.needs_refresh = true;
                }
                Event::SyncProgress(msg) => {
                    self.sync_state = SyncState::Syncing;
                    self.sync_message = msg;
                }
                Event::SyncFinished(report) => {
                    crate::widget::set_sync_status(false, None);
                    self.last_sync = Some(report.synced_at);
                    self.sync_state = if self.paused {
                        SyncState::Paused
                    } else {
                        SyncState::Idle
                    };
                    self.sync_message.clear();
                    for notice in &report.new_mail {
                        self.toast(format!("New mail from {}", notice.from), false);
                        if self.settings.notifications {
                            notify::notify_mail(
                                &notice.account_id,
                                &notice.thread_id,
                                &notice.from,
                                &notice.subject,
                                &notice.snippet,
                                self.tray_tx.clone(),
                            );
                        }
                    }
                    self.needs_refresh = true;
                }
                Event::SyncError { message, .. } => {
                    crate::widget::set_sync_status(false, Some(&message));
                    self.sync_state = SyncState::Error;
                    self.sync_message = message.clone();
                    self.needs_refresh = true;
                }
                Event::SyncIdle => {
                    if self.sync_state != SyncState::Error {
                        crate::widget::set_sync_status(false, None);
                    }
                    if self.sync_state == SyncState::Syncing {
                        self.sync_state = if self.paused {
                            SyncState::Paused
                        } else {
                            SyncState::Idle
                        };
                    }
                    self.sync_message.clear();
                    self.needs_refresh = true;
                }
                Event::Refresh => {
                    self.needs_refresh = true;
                }
                Event::ThreadLoaded(detail) => {
                    let matches = self.selected_id.as_deref() == Some(detail.summary.id.as_str());
                    if matches || self.compose.is_none() {
                        if self.selected_id.is_none() {
                            self.selected_id = Some(detail.summary.id.clone());
                        }
                        if matches {
                            self.request_inline_images(&detail);
                            self.selected = Some(detail);
                            self.loading_thread = false;
                        }
                    }
                    self.needs_refresh = true;
                }
                Event::Thumbnail { key, preview } => {
                    self.thumbs.finish(ctx, key, preview);
                    ctx.request_repaint();
                }
                Event::InlineImage { content_id, mime, bytes } => {
                    self.images.register_cid_data(&content_id, &mime, &bytes);
                    ctx.request_repaint();
                }
                Event::ThreadRemoved { account_id, thread_id } => {
                    if self.selected_id.as_deref() == Some(thread_id.as_str()) {
                        self.selected = None;
                        self.selected_id = None;
                        self.loading_thread = false;
                    }
                    let _ = account_id;
                    self.needs_refresh = true;
                }
                Event::Sent { request, detail } => {
                    let ours = self
                        .compose
                        .as_ref()
                        .map(|c| c.request == request)
                        .unwrap_or(false);
                    if ours {
                        self.compose = None;
                        self.toast("Message sent", false);
                        if self.selected_id.is_none() {
                            self.selected_id = Some(detail.summary.id.clone());
                        }
                        self.selected = Some(detail);
                    }
                    self.needs_refresh = true;
                }
                Event::SentFailed { request } => {
                    if let Some(c) = self.compose.as_mut() {
                        if c.request == request {
                            c.sending = false;
                        }
                    }
                }
                Event::DraftSaved { request, draft_id } => {
                    let mut manual = false;
                    if let Some(c) = self.compose.as_mut() {
                        if c.request == request {
                            c.draft.editing_draft_id = Some(draft_id);
                            c.saving_draft = false;
                            if let Some(snap) = c.pending_save_snapshot.take() {
                                c.saved_snapshot = snap;
                            }
                            if c.manual_save {
                                c.manual_save = false;
                                manual = true;
                            }
                        }
                    }
                    if manual {
                        self.toast("Draft saved", false);
                    }
                    self.needs_refresh = true;
                }
                Event::Listed { key, result } => {
                    if key != self.remote.key {
                        continue;
                    }
                    self.remote.loading = false;
                    let refreshing = std::mem::take(&mut self.remote.refreshing);
                    self.remote.fetched = Some(std::time::Instant::now());
                    match result {
                        Ok((rows, next)) => {
                            if refreshing || self.remote.requested.is_none() {
                                self.remote.rows.clear();
                                self.remote.pages = 0;
                            }
                            for row in rows {
                                if self.remote.rows.iter().all(|r| r.id != row.id) {
                                    self.remote.rows.push(row);
                                }
                            }
                            self.remote.next = next;
                            self.remote.pages += 1;
                        }
                        Err(e) => self.remote.error = Some(e),
                    }
                    self.needs_refresh = true;
                }
                Event::AttachmentOpened { ok, message, .. } => {
                    self.toast(message, !ok);
                }
                Event::Toast { message, error } => {
                    self.toast(message, error);
                }
            }
            if parked.is_some() {
                if let Some(comp) = self.compose.take() {
                    self.parked.push(comp);
                }
                self.compose = active;
            }
        }

        // Wake up the UI periodically so events, notifications and tray actions
        // are handled even when there is no input.
        ctx.request_repaint_after(Duration::from_millis(150));
    }

    fn handle_widget_commands(&mut self, ctx: &Context) {
        if self.widget_tick.elapsed() < Duration::from_millis(500) {
            return;
        }
        self.widget_tick = std::time::Instant::now();
        for cmd in crate::widget::take() {
            let arg = |i: usize| cmd.get(i).cloned().unwrap_or_default();
            let (name, account_id, thread_id) = (arg(0), arg(1), arg(2));
            match name.as_str() {
                "show" => self.show_window(ctx),
                "sync" => self.send(Command::Sync { notify: true }),
                "clear-unread" => {
                    for account in self.state.db.accounts().unwrap_or_default() {
                        if !account_id.is_empty() && account.id != account_id {
                            continue;
                        }
                        for thread in self.state.db.list_threads(&account.id, Some("INBOX"), None, 2000, 0).unwrap_or_default() {
                            if thread.unread {
                                self.send(Command::MarkRead { account_id: account.id.clone(), thread_id: thread.id, unread: false });
                            }
                        }
                    }
                }
                "compose" => {
                    if let Some(id) = self.active_account().map(|a| a.id.clone()) {
                        self.show_window(ctx);
                        self.settings_open = false;
                        if self.compose.is_none() {
                            self.open_compose(Draft::default(), id);
                        }
                    }
                }
                _ if thread_id.is_empty() => {}
                "open" => {
                    self.show_window(ctx);
                    self.settings_open = false;
                    if !account_id.is_empty() {
                        self.active_account = Some(account_id.clone());
                    }
                    self.folder = Selection::Inbox;
                    self.search.clear();
                    self.search_opts.clear();
                    self.remote_query = None;
                    self.needs_refresh = true;
                    self.select_thread(
                        if account_id.is_empty() {
                            self.active_account.clone().unwrap_or_default()
                        } else {
                            account_id
                        },
                        thread_id,
                    );
                }
                "read" => self.send(Command::MarkRead { account_id, thread_id, unread: false }),
                "unread" => self.send(Command::MarkRead { account_id, thread_id, unread: true }),
                "archive" => self.send(Command::Archive { account_id, thread_id }),
                "trash" => self.send(Command::Trash { account_id, thread_id }),
                "star" => self.send(Command::ToggleStar { account_id, thread_id, starred: true }),
                "unstar" => self.send(Command::ToggleStar { account_id, thread_id, starred: false }),
                _ => {}
            }
        }
    }

    fn handle_tray_actions(&mut self, ctx: &Context) {
        let mut actions = Vec::new();
        while let Ok(a) = self.tray_actions.try_recv() {
            actions.push(a);
        }
        for action in actions {
            match action {
                TrayAction::Open => {
                    self.show_window(ctx);
                }
                TrayAction::OpenThread { account_id, thread_id } => {
                    self.show_window(ctx);
                    self.active_account = Some(account_id.clone());
                    self.folder = Selection::Inbox;
                    self.search.clear();
                    self.search_opts.clear();
                    self.remote_query = None;
                    self.needs_refresh = true;
                    self.select_thread(account_id, thread_id);
                }
                TrayAction::MarkRead { account_id, thread_id } => {
                    self.send(Command::MarkRead {
                        account_id,
                        thread_id,
                        unread: false,
                    });
                    self.needs_refresh = true;
                }
                TrayAction::CheckMail => {
                    self.send(Command::Sync { notify: true });
                }
                TrayAction::TogglePause => {
                    self.toggle_pause();
                }
                TrayAction::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }

    /// Show or hide the tray icon at runtime, without a restart.
    fn apply_tray_visibility(&mut self, visible: bool) {
        if !visible {
            if let Some(tray) = &self.tray {
                tray.set_visible(false);
            }
            // The Linux StatusNotifierItem service stops for good; drop the
            // handle so a fresh tray can be spawned when it is shown again.
            #[cfg(target_os = "linux")]
            {
                self.tray = None;
            }
            return;
        }
        match &self.tray {
            Some(tray) => tray.set_visible(true),
            None => {
                self.tray = crate::tray::spawn(self.tray_tx.clone());
                self.last_tray_state = None;
            }
        }
    }

    fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        self.send(Command::SetPaused(self.paused));
        self.sync_state = if self.paused {
            SyncState::Paused
        } else {
            SyncState::Idle
        };
        let msg = if self.paused {
            "Sync paused"
        } else {
            "Sync resumed"
        };
        self.toast(msg, false);
    }

    /// Returns the GPU texture for the embedded application icon, loading it on first use.
    fn logo_texture(&mut self, ctx: &Context) -> egui::TextureId {
        if self.logo_tex.is_none() {
            let img = image::load_from_memory(theme::LOGO_PNG)
                .expect("embedded LunaMail icon")
                .to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            let color = egui::ColorImage::from_rgba_unmultiplied(
                size,
                img.as_flat_samples().as_slice(),
            );
            self.logo_tex = Some(ctx.load_texture(
                "lunamail_logo",
                color,
                egui::TextureOptions::LINEAR,
            ));
        }
        self.logo_tex.as_ref().expect("logo texture").id()
    }

    fn palette_for(&self, ctx: &Context) -> Palette {
        let dark = match self.settings.theme {
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
            ThemeMode::System => ctx
                .system_theme()
                .map(|t| t == egui::Theme::Dark)
                .unwrap_or(true),
        };
        self.settings
            .skin
            .as_deref()
            .and_then(theme::skin_palette)
            .unwrap_or_else(|| theme::palette(dark, self.settings.accent))
    }

    // ------------------------------------------------------------------
    // Main UI
    // ------------------------------------------------------------------

    fn ui_login(&mut self, ui: &mut Ui, p: &Palette) {
        // Anchor the card to the centre of the window. A justified layout
        // stretches the frame to the full available area and leaves the card
        // content off-centre.
        let ctx = ui.ctx().clone();
        egui::Area::new(egui::Id::unique("lunamail_login_card"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .movable(false)
            .show(&ctx, |ui| {
            let frame = theme::card_frame(p, self.settings.glass).inner_margin(Margin::same(40));
            frame.show(ui, |ui| {
                ui.set_width(360.0);
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(92.0), Sense::hover());
                    let tex = self.logo_texture(ui.ctx());
                    ui.painter().image(
                        tex,
                        rect,
                        Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("LunaMail")
                            .font(FontId::proportional(32.0))
                            .strong()
                            .color(p.text),
                    );
                    ui.label(
                        RichText::new("A calm, fast Gmail client")
                            .size(14.5)
                            .color(p.text_dim),
                    );
                    ui.add_space(24.0);
                    match &self.login {
                        LoginState::Waiting(msg) => {
                            ui.add(egui::Spinner::new().size(26.0).color(p.accent));
                            ui.add_space(8.0);
                            ui.label(RichText::new(msg).color(p.text_dim).size(13.5));
                            ui.add_space(6.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Cancel").color(p.text_dim).size(13.5),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .frame(false),
                                )
                                .clicked()
                            {
                                self.send(Command::CancelSignIn);
                                self.login = LoginState::Idle;
                            }
                        }
                        LoginState::Error(err) => {
                            ui.add(
                                egui::Label::new(RichText::new(err).size(13.0).color(p.danger))
                                    .wrap(),
                            );
                            ui.add_space(12.0);
                            if google_button(ui, p).clicked() {
                                self.start_sign_in(None);
                            }
                        }
                        LoginState::Idle => {
                            if google_button(ui, p).clicked() {
                                self.start_sign_in(None);
                            }
                            ui.add_space(12.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "LunaMail opens Google in your browser and keeps your refresh token in the OS keyring. Your mail stays on this computer.",
                                    )
                                    .size(12.0)
                                    .color(p.text_faint),
                                )
                                .wrap(),
                            );
                        }
                    }
                });
            });
        });
    }

    fn start_sign_in(&mut self, hint: Option<String>) {
        self.login = LoginState::Waiting("Opening your browser…".into());
        self.send(Command::SignIn { hint });
    }

    fn ui_topbar(&mut self, ui: &mut Ui, p: &Palette) {
        let full_w = ui.available_width();
        let compact = full_w < 760.0;
        let show_status = !compact && full_w >= 980.0;
        let (dot, status_text) = match self.sync_state {
            SyncState::Syncing => (p.warning, "Syncing…".to_string()),
            SyncState::Paused => (p.text_faint, "Paused".to_string()),
            SyncState::Error => (p.danger, "Offline".to_string()),
            SyncState::Idle => {
                let text = if self.last_sync.is_some() {
                    "Up to date".to_string()
                } else {
                    "Not synced".to_string()
                };
                (p.success, text)
            }
        };
        let status_text_w = ui
            .painter()
            .layout_no_wrap(
                status_text.clone(),
                FontId::proportional(12.5),
                p.text_dim,
            )
            .size()
            .x;
        let status_w = (status_text_w + 27.0).ceil();
        let icons_w = 3.0 * 34.0 + 8.0 + 2.0 * 2.0;
        let right_w = if show_status {
            16.0 + icons_w + 14.0 + 1.0 + status_w
        } else {
            16.0 + 4.0 * 34.0 + 8.0 + 3.0 * 2.0
        };
        let brand_w = 19.0 + 34.0 + 12.0 + 28.0 + 8.0 + 94.0;
        let avail_mid = (full_w - brand_w).max(0.0);
        let search_w = (avail_mid - right_w - 24.0).clamp(120.0, 720.0);
        let gap = ((avail_mid - search_w - right_w) * 0.5).max(0.0);
        let edit_id = egui::Id::unique("lunamail_topbar_search");
        let focused = ui.memory(|m| m.has_focus(edit_id));

        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(19.0);
            let toggle_tip = if self.sidebar_collapsed { "Expand sidebar" } else { "Collapse sidebar" };
            if icon_button(ui, p, Icon::Menu).on_hover_text(toggle_tip).clicked() {
                self.toggle_sidebar();
            }
            ui.add_space(12.0);
            let (logo_rect, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
            let tex = self.logo_texture(ui.ctx());
            ui.painter().image(
                tex,
                logo_rect,
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new("LunaMail")
                    .font(FontId::proportional(19.0))
                    .strong()
                    .color(p.text),
            );

            ui.add_space(gap);

            // Gmail-style search field: magnifier on the left, options button on the right.
            let searching = !self.search.trim().is_empty() || self.search_opts.is_active();
            let inner_w = (search_w - 28.0).max(60.0);
            let show_shortcut = search_w > 330.0 && self.search.is_empty() && !focused;
            let shortcut_w = if show_shortcut { 46.0 } else { 0.0 };
            let clear_w = if self.search.is_empty() && !self.search_opts.is_active() {
                0.0
            } else {
                26.0
            };
            let stroke = if focused {
                Stroke::new(1.5, p.accent)
            } else {
                Stroke::new(1.0, with_alpha(p.border, 170))
            };
            Frame::new()
                .fill(p.surface)
                .stroke(stroke)
                .corner_radius(CornerRadius::same(20))
                .inner_margin(Margin::symmetric(14, 2))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(inner_w, 32.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
                        draw_search_icon(
                            ui.painter(),
                            icon_rect.center(),
                            if focused { p.accent } else { p.text_faint },
                        );
                        let response = ui.add(
                            TextEdit::singleline(&mut self.search)
                                .id(edit_id)
                                .hint_text(
                                    RichText::new("Search mail").color(p.text_faint),
                                )
                                .frame(Frame::new())
                                .align(Align2::LEFT_CENTER)
                                .desired_width(
                                    (inner_w - 15.0 - 8.0 - 8.0 - clear_w - shortcut_w - 28.0)
                                        .max(50.0),
                                )
                                .font(FontId::proportional(14.0)),
                        );
                        if self.focus_search {
                            response.request_focus();
                            self.focus_search = false;
                        }
                        if response.changed() {
                            self.remote_query = None;
                            self.needs_refresh = true;
                        }
                        if response.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            && !self.composed_query().is_empty()
                        {
                            self.run_search();
                        }
                        if !self.search.is_empty() || self.search_opts.is_active() {
                            let (crect, cresp) =
                                ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                            if cresp.hovered() {
                                ui.painter().circle_filled(
                                    crect.center(),
                                    11.0,
                                    hover_with(p.hover, 1.0),
                                );
                            }
                            ui.painter().text(
                                crect.center(),
                                Align2::CENTER_CENTER,
                                "✕",
                                FontId::proportional(11.5),
                                p.text_dim,
                            );
                            if cresp
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text("Clear search")
                                .clicked()
                            {
                                self.search.clear();
                                self.search_opts.clear();
                                self.remote_query = None;
                                self.needs_refresh = true;
                            }
                        } else if show_shortcut {
                            Frame::new()
                                .fill(p.surface_alt)
                                .stroke(Stroke::new(1.0, with_alpha(p.border, 120)))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(6, 1))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("Ctrl F").size(10.5).color(p.text_faint),
                                    );
                                });
                        }
                        // Gmail-style search options button on the right.
                        let (frect, fresp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                        if searching {
                            let pulse = 0.85 + 0.15 * (ui.input(|i| i.time) * 3.0).sin() as f32;
                            ui.ctx().request_repaint();
                            ui.painter().circle_filled(
                                frect.center(),
                                12.0,
                                with_alpha(p.accent, (28.0 * pulse) as u8),
                            );
                            ui.painter().circle_filled(
                                frect.center(),
                                9.5,
                                with_alpha(p.accent, (62.0 * pulse) as u8),
                            );
                        }
                        let fcol = if searching {
                            p.accent
                        } else if fresp.hovered() {
                            p.text
                        } else {
                            p.text_dim
                        };
                        icons::draw(ui.painter(), Icon::Filter, frect.center(), 18.0, fcol);
                        let fresp = fresp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text("Show search options");
                        self.search_options_popup(&fresp, p);
                        },
                    );
                });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.add_space(16.0);
                self.ui_account_menu(ui, p);
                ui.add_space(6.0);
                if icon_button(ui, p, Icon::Settings).on_hover_text("Settings").clicked() {
                    self.settings_open = !self.settings_open;
                }
                let dark_now = p.dark;
                if icon_button(ui, p, if dark_now { Icon::Sun } else { Icon::Moon })
                    .on_hover_text(if dark_now { "Light theme" } else { "Dark theme" })
                    .clicked()
                {
                    self.settings.skin = None;
                    self.settings.theme = if dark_now {
                        ThemeMode::Light
                    } else {
                        ThemeMode::Dark
                    };
                    self.settings.save();
                    self.last_theme_key = None;
                }
                if show_status {
                    ui.add_space(6.0);
                    let (r, _) = ui.allocate_exact_size(Vec2::new(1.0, 20.0), Sense::hover());
                    ui.painter().rect_filled(r, 0.0, with_alpha(p.border, 170));
                    ui.add_space(6.0);
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(status_w, 28.0), Sense::click());
                    let hov = ui.ctx().animate_bool_with_time(
                        ui.scope_id().with("topbar_status"),
                        resp.hovered(),
                        0.12,
                    );
                    if hov > 0.0 {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(14), hover_with(p.hover, hov));
                    }
                    ui.painter().circle_filled(
                        Pos2::new(rect.left() + 8.0, rect.center().y),
                        3.5,
                        dot,
                    );
                    ui.painter().text(
                        Pos2::new(rect.left() + 18.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        &status_text,
                        FontId::proportional(12.5),
                        p.text_dim,
                    );
                    let resp = resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Check mail now");
                    if resp.clicked() {
                        self.send(Command::Sync { notify: true });
                    }
                } else if icon_button(ui, p, Icon::Refresh)
                    .on_hover_text("Check mail now")
                    .clicked()
                {
                    self.send(Command::Sync { notify: true });
                }
            });
        });
        // Hairline under the top bar.
        let r = ui.max_rect();
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(r.left(), r.bottom() - 1.0),
                Pos2::new(r.right(), r.bottom()),
            ),
            0.0,
            with_alpha(p.border, 120),
        );
    }

    fn labels_menu(&mut self, ui: &mut Ui, p: &Palette, labels: Vec<Label>, collapsed: bool, count_alpha: f32) -> Option<Selection> {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
        let active = matches!(self.folder, Selection::Label(_));
        let painter = ui.painter();
        if active || resp.hovered() {
            painter.rect_filled(rect.shrink2(Vec2::new(12.0, 2.0)), CornerRadius::same(18), p.accent_soft);
        }
        let c = Pos2::new(if collapsed { rect.center().x } else { rect.left() + 34.0 }, rect.center().y);
        let points = [(-8.0, -6.0), (3.0, -6.0), (9.0, 0.0), (3.0, 6.0), (-8.0, 6.0)]
            .map(|(x, y)| c + Vec2::new(x, y));
        painter.add(egui::Shape::closed_line(points.to_vec(), Stroke::new(1.6, p.text_dim)));
        if !collapsed {
            painter.text(Pos2::new(rect.left() + 56.0, c.y), Align2::LEFT_CENTER, "Labels",
                FontId::proportional(13.5), p.text);
        }
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        if !collapsed {
            let id = egui::Id::unique("labels_open");
            let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
            if resp.clicked() {
                open = !open;
                ui.data_mut(|d| d.insert_temp(id, open));
            }
            // Chevron drawn as lines: the default fonts have no triangle glyph.
            let m = Pos2::new(rect.right() - 32.0, c.y);
            let d = if open { -3.0 } else { 3.0 };
            ui.painter().add(egui::Shape::line(
                vec![m + Vec2::new(-5.0, -d), m + Vec2::new(0.0, d), m + Vec2::new(5.0, -d)],
                Stroke::new(1.6, p.text_dim)));
            let mut picked = None;
            if open {
                ScrollArea::vertical().id_salt("labels_list").max_height(240.0).show(ui, |ui| {
                    if labels.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add_space(56.0);
                            ui.label(RichText::new("No labels yet").size(12.5).color(p.text_faint));
                        });
                    }
                    for label in &labels {
                        let selection = Selection::Label(label.id.clone());
                        let (r, row) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 30.0), Sense::click());
                        let selected = self.folder == selection;
                        if selected || row.hovered() {
                            ui.painter().rect_filled(r.shrink2(Vec2::new(12.0, 1.0)),
                                CornerRadius::same(14), if selected { p.selected } else { p.hover });
                        }
                        let color = label.color.as_deref().and_then(parse_hex).unwrap_or(p.accent);
                        ui.painter().circle_filled(Pos2::new(r.left() + 42.0, r.center().y), 5.0, color);
                        draw_text_elided(ui.painter(), Pos2::new(r.left() + 56.0, r.center().y - 8.0),
                            &label.name, FontId::proportional(13.0), p.text,
                            r.width() - 110.0, selected);
                        if label.total > 0 && count_alpha > 0.01 {
                            ui.painter().text(Pos2::new(r.right() - 24.0, r.center().y),
                                Align2::RIGHT_CENTER, label.total.to_string(),
                                FontId::proportional(12.0), p.text_dim.gamma_multiply(count_alpha));
                        }
                        if row.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            picked = Some(selection);
                        }
                    }
                });
            }
            return picked;
        }
        let resp = resp.on_hover_text("Labels");
        let mut picked = None;
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_min_width(200.0);
            ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                if labels.is_empty() {
                    ui.label("No labels yet");
                }
                for label in &labels {
                    let selection = Selection::Label(label.id.clone());
                    let color = label.color.as_deref().and_then(parse_hex).unwrap_or(p.accent);
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                        ui.painter().rect_filled(dot, CornerRadius::same(3), color);
                        let text = if label.unread > 0 {
                            format!("{}  ({})", label.name, label.unread)
                        } else {
                            label.name.clone()
                        };
                        if ui.selectable_label(self.folder == selection, text).clicked() {
                            picked = Some(selection);
                            ui.close();
                        }
                    });
                }
            });
        });
        picked
    }

    fn ui_account_menu(&mut self, ui: &mut Ui, p: &Palette) {
        let me = self.active_account().cloned();
        let (name, email, picture) = me
            .map(|a| (a.name, a.email, a.picture))
            .unwrap_or_default();
        let initials = initials_for(&name, &email);
        let color = theme::avatar_color(&email, p.dark);
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
        self.avatars.draw(ui.painter(), rect.center(), 16.0, &email, picture.as_deref(), &initials, color, picture.is_some());
        if resp.hovered() {
            ui.painter().circle_stroke(rect.center(), 17.0, Stroke::new(1.5, p.accent));
        }
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        let accounts = self.accounts.clone();
        let active = self.active_account.clone();
        let mut switch: Option<String> = None;
        let mut add = false;
        let mut manage = false;
        let avatars = &mut self.avatars;
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_width(280.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            let mut row = |ui: &mut Ui, pic: Option<(&str, &str, Option<&str>)>, title: &str, sub: &str, size: f32| {
                let h = if pic.is_some() { size + 16.0 } else { 34.0 };
                let (r, resp) = ui.allocate_exact_size(Vec2::new(280.0, h), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::same(10), p.hover);
                }
                let mut x = r.left() + 12.0;
                if let Some((name, mail, photo)) = pic {
                    avatars.draw(ui.painter(), Pos2::new(x + size * 0.5, r.center().y), size * 0.5, mail,
                        photo, &initials_for(name, mail), theme::avatar_color(mail, p.dark), photo.is_some());
                    x += size + 12.0;
                }
                let w = r.right() - x - 8.0;
                let y = if sub.is_empty() { r.center().y - 8.0 } else { r.center().y - 17.0 };
                draw_text_elided(ui.painter(), Pos2::new(x, y), title, FontId::proportional(13.5), p.text, w, false);
                if !sub.is_empty() {
                    draw_text_elided(ui.painter(), Pos2::new(x, r.center().y + 2.0), sub,
                        FontId::proportional(12.0), p.text_dim, w, false);
                }
                resp.on_hover_cursor(CursorIcon::PointingHand)
            };
            let title = if name.is_empty() { &email } else { &name };
            let sub = if name.is_empty() { "" } else { email.as_str() };
            if row(ui, Some((&name, &email, picture.as_deref())), title, sub, 44.0)
                .on_hover_text("Manage your Google Account").clicked()
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab("https://myaccount.google.com/"));
            }
            ui.separator();
            for acc in accounts.iter().filter(|a| Some(&a.id) != active.as_ref()) {
                let title = if acc.name.is_empty() { &acc.email } else { &acc.name };
                let sub = if acc.name.is_empty() { "" } else { acc.email.as_str() };
                if row(ui, Some((&acc.name, &acc.email, acc.picture.as_deref())), title, sub, 30.0).clicked() {
                    switch = Some(acc.id.clone());
                    ui.close();
                }
            }
            add = row(ui, None, "Add another account", "", 0.0).clicked();
            manage = row(ui, None, "Manage accounts and sign out", "", 0.0).clicked();
            if add || manage {
                ui.close();
            }
        });
        if manage {
            self.settings_open = true;
        }
        if let Some(id) = switch {
            self.active_account = Some(id);
            self.folder = Selection::Inbox;
            self.selected = None;
            self.selected_id = None;
            self.needs_refresh = true;
        }
        if add {
            self.start_sign_in(None);
        }
    }

    fn ui_sidebar(&mut self, ui: &mut Ui, p: &Palette, collapsed: bool) {
        if collapsed {
            self.ui_sidebar_collapsed(ui, p);
            return;
        }
        ui.add_space(8.0);

        let mut compose_clicked = false;
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(140.0, 56.0), Sense::click());
            let fill = if resp.hovered() { p.selected.gamma_multiply(0.85) } else { p.selected };
            ui.painter().rect_filled(rect, CornerRadius::same(16), fill);
            icons::draw(ui.painter(), Icon::Compose, Pos2::new(rect.left() + 28.0, rect.center().y), 20.0, p.text);
            ui.painter().text(
                Pos2::new(rect.left() + 52.0, rect.center().y),
                Align2::LEFT_CENTER,
                "Compose",
                FontId::proportional(15.0),
                p.text,
            );
            compose_clicked = resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("New message (Ctrl+N)")
                .clicked();
        });
        if compose_clicked {
            if let Some(acc) = self.active_account().map(|a| a.id.clone()) {
                self.settings_open = false;
                self.open_compose(Draft::default(), acc);
            }
        }
        ui.add_space(12.0);

        let labels = self.labels.clone();
        let mut new_folder: Option<Selection> = None;

        ScrollArea::vertical()
            .id_salt("sidebar_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let sidebar_hovered = ui.ui_contains_pointer();
                let count_alpha = ui
                    .ctx()
                    .animate_bool_with_time(egui::Id::unique("sidebar_counts"), sidebar_hovered, 0.12);
                // Navigation
                let count_for = |id: &str| -> u32 {
                    labels
                        .iter()
                        .find(|l| l.id == id)
                        .map(|l| l.total)
                        .unwrap_or(0)
                };
                let items: [(Selection, &str, Icon, u32); 6] = [
                    (Selection::Inbox, "Inbox", Icon::Inbox, count_for("INBOX")),
                    (Selection::Starred, "Starred", Icon::Star, 0),
                    (Selection::Sent, "Sent", Icon::Send, 0),
                    (Selection::Drafts, "Drafts", Icon::Draft, count_for("DRAFT")),
                    (Selection::AllMail, "All Mail", Icon::Mail, 0),
                    (Selection::Spam, "Spam", Icon::Spam, count_for("SPAM")),
                ];
                for (sel, name, icon, count) in items {
                    let selected = self.folder == sel;
                    let mut clicked = false;
                    ui.horizontal(|ui| {
                        if self.nav_row(ui, p, icon, name, count, selected, count_alpha).clicked() {
                            clicked = true;
                        }
                    });
                    if clicked && (!selected || self.settings_open || self.compose.is_some()) {
                        new_folder = Some(sel);
                    }
                }

                // More / Less toggle.
                let more_clicked = {
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new((ui.available_width() - 12.0).max(40.0), 32.0),
                        Sense::click(),
                    );
                    let painter = ui.painter();
                    if resp.hovered() {
                        painter.rect_filled(rect, CornerRadius { nw: 0, sw: 0, ne: 16, se: 16 }, p.hover);
                    }
                    let label = if self.settings.sidebar_more { "Less" } else { "More" };
                    icons::draw(painter, Icon::MoreVert, Pos2::new(rect.left() + 36.0, rect.center().y), 18.0, p.text_dim);
                    painter.text(
                        Pos2::new(rect.left() + 64.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        FontId::proportional(14.0),
                        p.text_dim,
                    );
                    // Chevron.
                    let cx = rect.right() - 20.0;
                    let cy = rect.center().y;
                    if self.settings.sidebar_more {
                        // up
                        painter.add(egui::Shape::line(
                            vec![Pos2::new(cx - 5.0, cy + 3.0), Pos2::new(cx, cy - 3.0), Pos2::new(cx + 5.0, cy + 3.0)],
                            Stroke::new(1.6, p.text_dim),
                        ));
                    } else {
                        // down
                        painter.add(egui::Shape::line(
                            vec![Pos2::new(cx - 5.0, cy - 3.0), Pos2::new(cx, cy + 3.0), Pos2::new(cx + 5.0, cy - 3.0)],
                            Stroke::new(1.6, p.text_dim),
                        ));
                    }
                    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
                };
                if more_clicked {
                    self.settings.sidebar_more = !self.settings.sidebar_more;
                    self.settings.save();
                }

                if self.settings.sidebar_more {
                    let has_custom_labels = labels
                        .iter()
                        .any(|l| l.kind == LabelKind::User && is_visible_label(&l.id, &l.name));
                    let mut more_items: Vec<(Selection, &str, Icon, u32)> = vec![
                        (Selection::Important, "Important", Icon::Star, 0),
                        (Selection::Scheduled, "Scheduled", Icon::MailOpen, 0),
                        (Selection::Trash, "Bin", Icon::Trash, 0),
                    ];
                    if has_custom_labels {
                        more_items.push((Selection::Inbox, "Create new label", Icon::Label, 0));
                    }
                    for (sel, name, icon, count) in more_items {
                        let selected = self.folder == sel;
                        let mut clicked = false;
                        ui.horizontal(|ui| {
                            if self.nav_row(ui, p, icon, name, count, selected, count_alpha).clicked() {
                                clicked = true;
                            }
                        });
                        if clicked {
                            match name {
                                "Manage subscriptions" | "Manage labels" | "Create new label" => {
                                    self.settings_open = true;
                                }
                                _ => {
                                    if !selected || self.settings_open || self.compose.is_some() {
                                        new_folder = Some(sel);
                                    }
                                }
                            }
                        }
                    }
                }

                let user_labels: Vec<&Label> = labels
                    .iter()
                    .filter(|l| l.kind == LabelKind::User && is_visible_label(&l.id, &l.name))
                    .collect();
                if !user_labels.is_empty() {
                    ui.add_space(8.0);
                    let list = user_labels.into_iter().map(|l| l.clone()).collect();
                    if let Some(sel) = self.labels_menu(ui, p, list, false, count_alpha) {
                        new_folder = Some(sel);
                    }

                }
                ui.add_space(16.0);
            });

        if let Some(sel) = new_folder {
            self.folder = sel;
            self.selected = None;
            self.selected_id = None;
            self.settings_open = false;
            self.close_compose_for_navigation();
            self.search.clear();
            self.search_opts.clear();
            self.remote_query = None;
            self.section_filter = SectionFilter::All;
            self.checked.clear();
            self.needs_refresh = true;
        }
    }

    fn ui_sidebar_collapsed(&mut self, ui: &mut Ui, p: &Palette) {
        ui.add_space(12.0);

        let mut compose_clicked = false;
        ui.vertical_centered(|ui| {
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::click());
            let hov = ui
                .ctx()
                .animate_bool_with_time(ui.scope_id().with("rail_compose"), resp.hovered(), 0.12);
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(16), p.selected);
            icons::draw(painter, Icon::Compose, rect.center(), 20.0, p.text);
            let _ = hov;
            if resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("New message (Ctrl+N)")
                .clicked()
            {
                compose_clicked = true;
            }
        });
        if compose_clicked {
            if let Some(acc) = self.active_account().map(|a| a.id.clone()) {
                self.settings_open = false;
                self.open_compose(Draft::default(), acc);
            }
        }
        ui.add_space(12.0);

        let labels = self.labels.clone();
        let mut new_folder: Option<Selection> = None;

        ScrollArea::vertical()
            .id_salt("rail_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let count_for = |id: &str| -> u32 {
                    labels
                        .iter()
                        .find(|l| l.id == id)
                        .map(|l| l.total)
                        .unwrap_or(0)
                };
                let items: [(Selection, &str, Icon, u32); 7] = [
                    (Selection::Inbox, "Inbox", Icon::Inbox, count_for("INBOX")),
                    (Selection::Starred, "Starred", Icon::Star, 0),
                    (Selection::Sent, "Sent", Icon::Send, 0),
                    (Selection::Drafts, "Drafts", Icon::Draft, count_for("DRAFT")),
                    (Selection::AllMail, "All Mail", Icon::Mail, 0),
                    (Selection::Spam, "Spam", Icon::Spam, count_for("SPAM")),
                    (Selection::Trash, "Trash", Icon::Trash, 0),
                ];
                for (sel, name, icon, count) in items {
                    let selected = self.folder == sel;
                    let tip = if count > 0 {
                        format!("{name} ({count})")
                    } else {
                        name.to_string()
                    };
                    if self
                        .nav_icon_row(ui, p, icon, count, selected, &tip)
                        .clicked()
                        && (!selected || self.settings_open || self.compose.is_some())
                    {
                        new_folder = Some(sel);
                    }
                }
                let user_labels: Vec<&Label> = labels
                    .iter()
                    .filter(|l| l.kind == LabelKind::User && is_visible_label(&l.id, &l.name))
                    .collect();
                if !user_labels.is_empty() {
                    ui.add_space(8.0);
                    let list = user_labels.into_iter().map(|l| l.clone()).collect();
                    if let Some(sel) = self.labels_menu(ui, p, list, true, 0.0) {
                        new_folder = Some(sel);
                    }
                }
            });

        if let Some(sel) = new_folder {
            self.folder = sel;
            self.selected = None;
            self.selected_id = None;
            self.settings_open = false;
            self.close_compose_for_navigation();
            self.search.clear();
            self.search_opts.clear();
            self.remote_query = None;
            self.section_filter = SectionFilter::All;
            self.checked.clear();

            self.needs_refresh = true;
        }
    }

    fn nav_row(
        &self,
        ui: &mut Ui,
        p: &Palette,
        icon: Icon,
        label: &str,
        count: u32,
        selected: bool,
        count_alpha: f32,
    ) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new((ui.available_width() - 12.0).max(40.0), 32.0),
            Sense::click(),
        );
        let painter = ui.painter();
        let round = CornerRadius { nw: 0, sw: 0, ne: 16, se: 16 };
        if selected {
            painter.rect_filled(rect, round, p.selected);
        } else if resp.hovered() {
            painter.rect_filled(rect, round, p.hover);
        }
        let bold = selected || count > 0;
        let fg = if selected { p.text } else { p.text_dim };
        let icon = if selected && icon == Icon::Star { Icon::StarFilled } else { icon };
        icons::draw(painter, icon, Pos2::new(rect.left() + 36.0, rect.center().y), 18.0, fg);
        draw_text_elided(
            painter,
            Pos2::new(rect.left() + 64.0, rect.center().y - 8.0),
            label,
            FontId::proportional(14.0),
            fg,
            rect.width() - 64.0 - 44.0,
            bold,
        );
        if count > 0 && count_alpha > 0.01 {
            painter.text(
                Pos2::new(rect.right() - 14.0, rect.center().y),
                Align2::RIGHT_CENTER,
                count.to_string(),
                FontId::proportional(12.5),
                fg.gamma_multiply(count_alpha),
            );
        }
        resp.on_hover_cursor(CursorIcon::PointingHand)
    }



    fn nav_icon_row(
        &self,
        ui: &mut Ui,
        p: &Palette,
        icon: Icon,
        count: u32,
        selected: bool,
        tooltip: &str,
    ) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), 46.0),
            Sense::click(),
        );
        let hov = ui
            .ctx()
            .animate_bool_with_time(ui.scope_id().with(("nav_icon", tooltip, rect.min.y as i32)), resp.hovered(), 0.12);
        let painter = ui.painter();
        let pill = Rect::from_center_size(rect.center(), Vec2::new(52.0, 38.0));
        if selected {
            painter.rect_filled(pill, CornerRadius::same(19), p.accent_soft);
        } else if hov > 0.0 {
            painter.rect_filled(pill, CornerRadius::same(19), hover_with(p.hover, hov));
        }
        let fg = if selected { p.accent } else { p.text_dim };
        icons::draw(painter, icon, rect.center(), 20.0, fg);
        if count > 0 {
            let badge = Pos2::new(rect.center().x + 15.0, rect.center().y - 13.0);
            painter.circle_filled(badge, 7.0, p.accent);
            painter.text(
                badge,
                Align2::CENTER_CENTER,
                if count > 99 { "99" .to_string() } else { count.to_string() },
                FontId::proportional(8.0),
                p.on_accent,
            );
        }
        resp.on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tooltip)
    }



    /// Right-side list toolbar controls: reading-pane toggle, section filter and
    /// optional conversation count. Drawn inside a right-to-left layout.
    fn toolbar_right_controls(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        searching: bool,
        show_count: bool,
        icon_only: bool,
    ) {
        if !searching {
            let filter_label = format!("Filter: {}", self.section_filter.label());
            let resp = if icon_only {
                let active = self.settings.reading_pane;
                let (rect, rp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
                if active {
                    ui.painter().circle_filled(rect.center(), 17.0, p.accent_soft);
                } else if rp.hovered() {
                    ui.painter().circle_filled(rect.center(), 17.0, p.hover);
                }
                icons::draw(
                    ui.painter(),
                    Icon::Pane,
                    rect.center(),
                    18.0,
                    if active { p.accent } else { p.text_dim },
                );
                if rp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("Reading pane")
                    .clicked()
                {
                    self.settings.reading_pane = !self.settings.reading_pane;
                    self.settings.save();
                }
                icon_button(ui, p, Icon::Filter)
                    .on_hover_text(filter_label)
            } else {
                if ui
                    .selectable_label(self.settings.reading_pane, "Reading pane")
                    .clicked()
                {
                    self.settings.reading_pane = !self.settings.reading_pane;
                    self.settings.save();
                }
                ui.add_space(4.0);
                ui.add(
                    egui::Button::new(RichText::new(filter_label).size(12.0).color(p.text))
                        .fill(p.surface_alt)
                        .corner_radius(CornerRadius::same(14))
                        .min_size(Vec2::new(0.0, 26.0)),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Choose the filter for this section")
            };
            egui::Popup::menu(&resp).show(|ui| {
                ui.set_min_width(170.0);
                for filter in SectionFilter::ALL {
                    if ui
                        .selectable_label(self.section_filter == filter, filter.label())
                        .clicked()
                    {
                        self.section_filter = filter;
                        self.needs_refresh = true;
                        ui.close();
                    }
                }
            });
        }
        if show_count {
            let n = self.threads.len();
            let count_text = format!("{n} conversation{}", if n == 1 { "" } else { "s" });
            if icon_only {
                icon_button(ui, p, Icon::Mail).on_hover_text(count_text);
            } else {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(count_text)
                        .size(12.0)
                        .color(p.text_faint),
                );
            }
        }
    }

    fn ui_list(&mut self, ui: &mut Ui, p: &Palette) {
        ui.spacing_mut().item_spacing.y = 4.0;
        let title = match &self.folder {
            Selection::Inbox => "Inbox".to_string(),
            Selection::Starred => "Starred".to_string(),
            Selection::Sent => "Sent".to_string(),
            Selection::Drafts => "Drafts".to_string(),
            Selection::Important => "Important".to_string(),
            Selection::Scheduled => "Scheduled".to_string(),
            Selection::Spam => "Spam".to_string(),
            Selection::Trash => "Trash".to_string(),
            Selection::AllMail => "All Mail".to_string(),
            Selection::Label(id) => self
                .labels
                .iter()
                .find(|l| &l.id == id)
                .map(|l| l.name.clone())
                .unwrap_or_else(|| "Label".into()),
        };
        let active_query = self.composed_query();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            let heading = if active_query.is_empty() {
                title
            } else {
                format!("Results for “{}”", active_query)
            };
            ui.add(egui::Label::new(RichText::new(heading).size(15.0).strong().color(p.text)).truncate());
        });
        let searching = !active_query.is_empty();
        let all_checked = !self.threads.is_empty()
            && self.threads.iter().all(|t| self.checked.contains(&t.id));
        let some_checked = !self.checked.is_empty();
        let mut toolbar_action: Option<BulkAction> = None;
        // Use a two-row toolbar when the list pane is narrow so controls never overlap.
        let compact_toolbar = ui.available_width() < 540.0;
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            // Gmail-style select-all checkbox with a dropdown menu.
            let cb = draw_checkbox(ui, p, all_checked, !all_checked && some_checked);
            if cb.on_hover_text("Select all").clicked() {
                if all_checked {
                    self.checked.clear();
                } else {
                    for t in &self.threads {
                        self.checked.insert(t.id.clone());
                    }
                }
            }
            let (arect, aresp) = ui.allocate_exact_size(Vec2::new(16.0, 20.0), Sense::click());
            let ac = arect.center();
            ui.painter().add(egui::Shape::line(
                vec![
                    ac + Vec2::new(-3.5, -1.5),
                    ac + Vec2::new(0.0, 2.0),
                    ac + Vec2::new(3.5, -1.5),
                ],
                Stroke::new(1.5, p.text_dim),
            ));
            let aresp = aresp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Select conversations");
            let threads_ref = &self.threads;
            let checked_ref = &mut self.checked;
            egui::Popup::menu(&aresp).show(|ui| {
                ui.set_min_width(130.0);
                for label in ["All", "None", "Read", "Unread", "Starred", "Unstarred"] {
                    if ui.button(label).clicked() {
                        match label {
                            "All" => {
                                for t in threads_ref {
                                    checked_ref.insert(t.id.clone());
                                }
                            }
                            "None" => checked_ref.clear(),
                            "Read" => {
                                *checked_ref = threads_ref
                                    .iter()
                                    .filter(|t| !t.unread)
                                    .map(|t| t.id.clone())
                                    .collect();
                            }
                            "Unread" => {
                                *checked_ref = threads_ref
                                    .iter()
                                    .filter(|t| t.unread)
                                    .map(|t| t.id.clone())
                                    .collect();
                            }
                            "Starred" => {
                                *checked_ref = threads_ref
                                    .iter()
                                    .filter(|t| t.starred)
                                    .map(|t| t.id.clone())
                                    .collect();
                            }
                            "Unstarred" => {
                                *checked_ref = threads_ref
                                    .iter()
                                    .filter(|t| !t.starred)
                                    .map(|t| t.id.clone())
                                    .collect();
                            }
                            _ => {}
                        }
                        ui.close();
                    }
                }
            });
            if icon_button(ui, p, Icon::Refresh)
                .on_hover_text("Check mail now")
                .clicked()
            {
                self.send(Command::Sync { notify: true });
            }
            // Gmail-style more menu.
            let (mrect, mresp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
            if mresp.hovered() {
                ui.painter().circle_filled(mrect.center(), 15.0, hover_with(p.hover, 1.0));
            }
            icons::draw(ui.painter(), Icon::MoreVert, mrect.center(), 18.0, p.text_dim);
            let mresp = mresp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("More");
            egui::Popup::menu(&mresp).show(|ui| {
                ui.set_min_width(240.0);
                if ui.button("Mark all as read").clicked() {
                    toolbar_action = Some(BulkAction::MarkAllRead);
                    ui.close();
                }
                ui.separator();
                if some_checked {
                    if ui.button("Mark as read").clicked() {
                        toolbar_action = Some(BulkAction::MarkRead);
                        ui.close();
                    }
                    if ui.button("Mark as unread").clicked() {
                        toolbar_action = Some(BulkAction::MarkUnread);
                        ui.close();
                    }
                    if ui.button("Archive").clicked() {
                        toolbar_action = Some(BulkAction::Archive);
                        ui.close();
                    }
                    if ui.button("Move to trash").clicked() {
                        toolbar_action = Some(BulkAction::Trash);
                        ui.close();
                    }
                } else {
                    ui.label(
                        RichText::new("Select messages to see more actions")
                            .italics()
                            .size(12.5)
                            .color(p.text_faint),
                    );
                }
            });
            // Keep every toolbar control on one line. In a narrow pane the
            // right-side controls become icons instead of text labels.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(if compact_toolbar { 2.0 } else { 4.0 });
                self.toolbar_right_controls(ui, p, searching, true, compact_toolbar);
            });
        });
        if let Some(bulk) = toolbar_action {
            self.apply_bulk_action(bulk);
        }
        let show_from = !searching && matches!(self.section_filter, SectionFilter::From);
        let show_to = !searching && matches!(self.section_filter, SectionFilter::To);
        if show_from || show_to {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                let mut changed = false;
                if show_from {
                    ui.label(RichText::new("From").size(12.0).color(p.text_dim));
                    changed |= ui
                        .add(
                            TextEdit::singleline(&mut self.from_filter)
                                .id(egui::Id::unique("filter_from_person"))
                                .hint_text(RichText::new("Name or email").color(p.text_faint))
                                .desired_width(150.0)
                                .font(FontId::proportional(12.5)),
                        )
                        .changed();
                    ui.add_space(6.0);
                }
                if show_to {
                    ui.label(RichText::new("To").size(12.0).color(p.text_dim));
                    changed |= ui
                        .add(
                            TextEdit::singleline(&mut self.to_filter)
                                .id(egui::Id::unique("filter_to_person"))
                                .hint_text(RichText::new("Name or email").color(p.text_faint))
                                .desired_width(150.0)
                                .font(FontId::proportional(12.5)),
                        )
                        .changed();
                }
                if changed {
                    self.needs_refresh = true;
                }
            });
        }
        ui.add_space(2.0);
        divider(ui, p, 0.0);

        // Take the list out so each frame does not clone every thread while scrolling.
        let threads = std::mem::take(&mut self.threads);
        let mut action: Option<RowAction> = None;
        if threads.is_empty() {
            self.threads = threads;
            ui.add_space(66.0);
            ui.vertical_centered(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(88.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 44.0, p.surface_alt);
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "✉",
                    FontId::proportional(32.0),
                    p.text_faint,
                );
                ui.add_space(14.0);
                ui.label(
                    RichText::new(if self.accounts.is_empty() {
                        "Sign in to start reading your mail"
                    } else if !active_query.is_empty() {
                        "No conversations match your search"
                    } else if self.section_filter == SectionFilter::Unread {
                        "No unread conversations here"
                    } else {
                        "Nothing here yet"
                    })
                    .size(16.0)
                    .strong()
                    .color(p.text),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new("New mail appears here automatically.")
                        .size(13.0)
                        .color(p.text_dim),
                );
            });
            return;
        }

        let row_h = if ui.available_width() < 640.0 { 64.0 } else { 48.0 };
        let hover_rect = ui.available_rect_before_wrap();
        let hovered = ui.rect_contains_pointer(hover_rect);
        self.inbox_scroll
            .pump(ui, hovered, self.settings.trackpad_scroll_speed);
        let mut inbox_area = ScrollArea::vertical()
            .id_salt("thread_list")
            .auto_shrink([false, false])
            .scroll_source(egui::scroll_area::ScrollSource {
                mouse_wheel: false,
                ..Default::default()
            });
        if let Some(offset) = self.inbox_scroll.applied_offset() {
            inbox_area = inbox_area.vertical_scroll_offset(offset);
        }
        let mut at_end = false;
        let inbox_out = inbox_area.show_rows(ui, row_h, threads.len() + 1, |ui, range| {
                // The extra last row is the Gmail paging status.
                if range.end > threads.len() {
                    at_end = true;
                }
                let range = range.start.min(threads.len())..range.end.min(threads.len());
                ui.spacing_mut().item_spacing.y = 0.0;
                for t in &threads[range] {
                    let selected = self.selected_id.as_deref() == Some(t.id.as_str());
                    let checked = self.checked.contains(&t.id);
                    let mut row_clicked = false;
                    let mut star_clicked = false;
                    let mut check_clicked = false;
                    let mut context_action: Option<RowAction> = None;
                    ui.horizontal(|ui| {
                        let (rect, resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width().max(80.0), row_h),
                            Sense::click(),
                        );
                        let over = ui.rect_contains_pointer(rect);
                        let painter = ui.painter().clone();
                        let fill = if selected {
                            p.selected
                        } else if checked {
                            p.accent_soft
                        } else if over {
                            p.surface_alt
                        } else if t.unread {
                            p.surface
                        } else {
                            p.surface_low
                        };
                        painter.rect_filled(rect, 0.0, fill);
                        painter.line_segment(
                            [rect.left_bottom(), rect.right_bottom()],
                            Stroke::new(1.0, with_alpha(p.border, 110)),
                        );
                        let mid = rect.center().y;
                        let text_y = mid - 8.0;

                        // Gmail-style row checkbox before the star.
                        let cb_center = Pos2::new(rect.left() + 20.0, mid);
                        let cb_rect = Rect::from_center_size(cb_center, Vec2::splat(24.0));
                        let cb_resp = ui.interact(cb_rect, ui.scope_id().with(("row_check", &t.id)), Sense::click());
                        {
                            let box_rect = Rect::from_center_size(cb_center, Vec2::splat(15.0));
                            if checked {
                                painter.rect_filled(box_rect, CornerRadius::same(4), p.accent);
                                let c = box_rect.center();
                                painter.add(egui::Shape::line(
                                    vec![
                                        c + Vec2::new(-3.6, 0.2),
                                        c + Vec2::new(-1.0, 2.8),
                                        c + Vec2::new(3.8, -2.8),
                                    ],
                                    Stroke::new(1.8, p.on_accent),
                                ));
                            } else {
                                painter.rect_stroke(
                                    box_rect,
                                    CornerRadius::same(4),
                                    Stroke::new(1.4, if cb_resp.hovered() { p.text } else { p.text_faint }),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        }
                        check_clicked = cb_resp.clicked();
                        let star_rect = Rect::from_center_size(Pos2::new(rect.left() + 48.0, mid), Vec2::splat(28.0));
                        let star_resp = ui.interact(star_rect, ui.scope_id().with(("star", &t.id)), Sense::click());
                        let (star, col) = if t.starred {
                            (Icon::StarFilled, p.warning)
                        } else {
                            (Icon::Star, if star_resp.hovered() { p.text } else { p.text_faint })
                        };
                        icons::draw(&painter, star, star_rect.center(), 17.0, col);
                        star_clicked = star_resp.clicked();

                        let compact = rect.width() < 640.0;
                        let top_mid = if compact { mid - 12.0 } else { mid };
                        let sender = t.sender_display();
                        let picture = self.accounts.iter()
                            .find(|a| a.email.eq_ignore_ascii_case(&t.from_email))
                            .and_then(|a| a.picture.as_deref());
                        self.avatars.draw(&painter, Pos2::new(rect.left() + 82.0, mid), 16.0, &t.from_email,
                            picture, &initials_for(&t.from_name, &t.from_email),
                            theme::avatar_color(&t.from_email, p.dark), self.settings.sender_pictures);
                        let sender_left = rect.left() + 108.0;
                        let sender_w = if compact {
                            (rect.width() - 250.0).max(60.0)
                        } else {
                            (rect.width() * 0.2).clamp(110.0, 200.0)
                        };
                        draw_text_elided(&painter, Pos2::new(sender_left, top_mid - 8.0), &sender,
                            FontId::proportional(14.0), p.text, sender_w, t.unread);

                        // Right end: date, or quick actions while hovering.
                        let right = rect.right() - 16.0;
                        let limit = if over {
                            let buttons = [
                                (Icon::Trash, "Move to trash", RowAction::Trash(t.id.clone())),
                                (Icon::Archive, "Archive", RowAction::Archive(t.id.clone())),
                                (
                                    if t.unread { Icon::MailOpen } else { Icon::Mail },
                                    if t.unread { "Mark as read" } else { "Mark as unread" },
                                    RowAction::ToggleRead { thread_id: t.id.clone(), unread: !t.unread },
                                ),
                            ];
                            let mut x = right - 10.0;
                            for (n, (icon, tip, act)) in buttons.into_iter().enumerate() {
                                let r = Rect::from_center_size(Pos2::new(x, top_mid), Vec2::splat(30.0));
                                let b = ui.interact(r, ui.scope_id().with(("quick", n, &t.id)), Sense::click());
                                if b.hovered() {
                                    painter.circle_filled(r.center(), 15.0, p.hover);
                                }
                                icons::draw(&painter, icon, r.center(), 17.0, p.text_dim);
                                if b.on_hover_text(tip).clicked() {
                                    context_action = Some(act);
                                }
                                x -= 32.0;
                            }
                            x
                        } else {
                            let date = painter.layout_no_wrap(
                                theme::relative_time(t.date),
                                FontId::proportional(12.0),
                                if t.unread { p.text } else { p.text_faint },
                            );
                            let x = right - date.size().x;
                            painter.galley(Pos2::new(x, top_mid - date.size().y / 2.0), date, p.text);
                            if t.has_attachment {
                                icons::draw(&painter, Icon::Attach, Pos2::new(x - 20.0, top_mid), 15.0, p.text_dim);
                                x - 36.0
                            } else {
                                x - 12.0
                            }
                        };

                        let (left, width, line_y) = if compact {
                            (sender_left, (rect.right() - 16.0 - sender_left).max(20.0), mid + 4.0)
                        } else {
                            let left = sender_left + sender_w + 20.0;
                            (left, (limit - left).max(20.0), text_y)
                        };
                        let subject = t.subject.trim();
                        let subject = if subject.is_empty() { "(no subject)" } else { subject };
                        let font = FontId::proportional(14.0);
                        let shown = ellipsize(&painter, subject, font.clone(), width);
                        let used = painter.layout_no_wrap(shown, font.clone(), p.text).size().x;
                        draw_text_elided(&painter, Pos2::new(left, line_y), subject, font.clone(), p.text, width, t.unread);
                        let snippet = t.snippet.replace('\n', " ");
                        if self.settings.show_snippets && !snippet.trim().is_empty() && width - used > 40.0 {
                            draw_text_elided(&painter, Pos2::new(left + used + 2.0, line_y),
                                &format!(" – {}", snippet.trim()), font, p.text_faint, width - used - 2.0, false);
                        }

                        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                        let _ = resp.context_menu(|ui| {
                            if ui.button("Archive").clicked() {
                                context_action = Some(RowAction::Archive(t.id.clone()));
                                ui.close();
                            }
                            if ui.button("Move to trash").clicked() {
                                context_action = Some(RowAction::Trash(t.id.clone()));
                                ui.close();
                            }
                            if ui
                                .button(if t.unread { "Mark as read" } else { "Mark as unread" })
                                .clicked()
                            {
                                context_action = Some(RowAction::ToggleRead {
                                    thread_id: t.id.clone(),
                                    unread: !t.unread,
                                });
                                ui.close();
                            }
                        });
                        if resp.clicked() && !star_resp.clicked() && !check_clicked {
                            let now = Instant::now();
                            self.last_click = Some((t.id.clone(), now));
                            row_clicked = true;
                        }
                    });
                    if check_clicked {
                        if !self.checked.remove(&t.id) {
                            self.checked.insert(t.id.clone());
                        }
                    } else if star_clicked {
                        action = Some(RowAction::ToggleStar {
                            thread_id: t.id.clone(),
                            starred: !t.starred,
                        });
                    } else if let Some(act) = context_action {
                        action = Some(act);
                    } else if row_clicked {
                        action = Some(RowAction::Open(t.id.clone()));
                    }
                }
            });
        if self.remote.loading {
            ui.label(RichText::new("Loading from Gmail…").size(12.0).color(p.text_faint));
        } else if let Some(err) = self.remote.error.clone() {
            ui.label(RichText::new(format!("Gmail: {err}")).size(12.0).color(p.text_dim));
            if ui.button("Retry").clicked() {
                let page = self.remote.requested.clone();
                self.fetch_page(page);
            }
        } else if at_end {
            if let Some(next) = self.remote.next.clone() {
                self.fetch_page(Some(next));
            }
        }
        self.inbox_scroll.finish(
            inbox_out.state.clamped_offset().y,
            inbox_out.content_size.y,
            inbox_out.inner_rect.height(),
        );
        self.threads = threads;
        if let Some(act) = action {
            let find = |id: &str, threads: &[ThreadSummary]| -> Option<(String, String)> {
                threads
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| (t.account_id.clone(), t.id.clone()))
            };
            match act {
                RowAction::Open(thread_id) => {
                    if let Some((account_id, thread_id)) = find(&thread_id, &self.threads) {
                        self.select_thread(account_id, thread_id);
                    }
                }
                RowAction::ToggleStar { thread_id, starred } => {
                    if let Some((account_id, _)) = find(&thread_id, &self.threads) {
                        self.send(Command::ToggleStar { account_id, thread_id, starred });
                    }
                }
                RowAction::ToggleRead { thread_id, unread } => {
                    if let Some((account_id, _)) = find(&thread_id, &self.threads) {
                        self.send(Command::MarkRead { account_id, thread_id, unread });
                    }
                }
                RowAction::Archive(thread_id) => {
                    if let Some((account_id, _)) = find(&thread_id, &self.threads) {
                        if Some(&thread_id) == self.selected_id.as_ref() {
                            self.selected = None;
                            self.selected_id = None;
                        }
                        self.send(Command::Archive { account_id, thread_id });
                    }
                }
                RowAction::Trash(thread_id) => {
                    if let Some((account_id, _)) = find(&thread_id, &self.threads) {
                        if Some(&thread_id) == self.selected_id.as_ref() {
                            self.selected = None;
                            self.selected_id = None;
                        }
                        self.send(Command::Trash { account_id, thread_id });
                    }
                }
            }
            self.needs_refresh = true;
        }
    }

    /// − 100% + Reset for message bodies only; the rest of the app keeps its size.
    fn mail_zoom_controls(&mut self, ui: &mut Ui, p: &Palette) {
        let zoom = self.settings.mail_zoom;
        let mut next = zoom;
        let button = |text: &str, width: f32| {
            egui::Button::new(RichText::new(text).size(13.0).color(p.text_dim))
                .fill(p.surface_alt)
                .corner_radius(CornerRadius::same(14))
                .min_size(Vec2::new(width, 28.0))
        };
        if ui.add(button("−", 28.0)).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Zoom out mail (Ctrl+Shift+−)").clicked() {
            next = step_zoom(zoom, false);
        }
        let percent = format!("{:.0}%", zoom * 100.0);
        if ui.add(button(&percent, 52.0)).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Reset mail zoom").clicked() {
            next = 1.0;
        }
        if ui.add(button("+", 28.0)).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Zoom in mail (Ctrl+Shift++)").clicked() {
            next = step_zoom(zoom, true);
        }
        if ui.add_enabled(zoom != 1.0, button("Reset", 56.0)).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Reset mail size to 100%").clicked() {
            next = 1.0;
        }
        if next != zoom {
            self.settings.mail_zoom = next;
            self.settings.save();
        }
    }

    fn ui_reader(&mut self, ui: &mut Ui, p: &Palette, show_back: bool) {
        ui.add_space(10.0);
        // Take the thread out so each frame does not clone all message bodies.
        let Some(detail) = self.selected.take() else {
            ui.with_layout(Layout::centered_and_justified(egui::Direction::TopDown), |ui| {
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(104.0), Sense::hover());
                    ui.painter().circle_filled(rect.center(), 52.0, p.surface_alt);
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        "✉",
                        FontId::proportional(40.0),
                        p.text_faint,
                    );
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new("Select a conversation")
                            .size(18.0)
                            .strong()
                            .color(p.text),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("Choose a message on the left to read it here.")
                            .size(13.5)
                            .color(p.text_dim),
                    );
                });
            });
            return;
        };
        let account = self
            .accounts
            .iter()
            .find(|a| a.id == detail.summary.account_id)
            .cloned();
        let Some(account) = account else {
            self.selected = Some(detail);
            return;
        };

        // Build actions to run after drawing (cannot borrow self mutably inside closures).
        let mut action: Option<Box<dyn FnOnce(&mut Self)>> = None;

        let trashed = detail.summary.label_ids.iter().any(|l| l == "TRASH");
        let is_spam = detail.summary.label_ids.iter().any(|l| l == "SPAM");
        let starred = detail.summary.starred;
        let unread = detail.summary.unread;
        let acc = account.id.clone();
        let tid = detail.summary.id.clone();
        let from_addr = lunamail_core::Address::new(account.name.clone(), account.email.clone());
        let user_labels: Vec<Label> = self
            .labels
            .clone()
            .into_iter()
            .filter(|l| l.kind == LabelKind::User && is_visible_label(&l.id, &l.name))
            .collect();
        let last_msg = detail.messages.last().cloned();

        // Gmail-style reader toolbar: back, archive, spam, delete, mark unread,
        // labels, and the three-dot overflow menu.
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            if show_back && icon_button(ui, p, Icon::Back).on_hover_text("Back to list").clicked() {
                action = Some(Box::new(|app: &mut Self| {
                    app.selected = None;
                    app.selected_id = None;
                    app.reader_original = None;
                }));
            }
            if icon_button(ui, p, Icon::Archive).on_hover_text("Archive").clicked() {
                let (a, t) = (acc.clone(), tid.clone());
                action = Some(Box::new(move |app: &mut Self| {
                    app.send(Command::Archive { account_id: a, thread_id: t });
                }));
            }
            let spam_label = if is_spam { "Not spam" } else { "Report spam" };
            if icon_button(ui, p, Icon::Spam).on_hover_text(spam_label).clicked() {
                let (a, t) = (acc.clone(), tid.clone());
                action = Some(Box::new(move |app: &mut Self| {
                    app.send(Command::Spam { account_id: a, thread_id: t, spam: !is_spam });
                }));
            }
            let del_label = if trashed { "Delete forever" } else { "Delete" };
            if icon_button(ui, p, Icon::Trash).on_hover_text(del_label).clicked() {
                let (a, t) = (acc.clone(), tid.clone());
                action = Some(Box::new(move |app: &mut Self| {
                    if trashed {
                        app.send(Command::DeleteForever { account_id: a, thread_id: t });
                    } else {
                        app.send(Command::Trash { account_id: a, thread_id: t });
                    }
                }));
            }
            ui.add_space(2.0);
            let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, 20.0), Sense::hover());
            ui.painter().rect_filled(sep, 0.0, with_alpha(p.border, 170));
            ui.add_space(2.0);
            if icon_button(ui, p, if unread { Icon::MailOpen } else { Icon::Mail })
                .on_hover_text(if unread { "Mark as read" } else { "Mark as unread" })
                .clicked()
            {
                let (a, t) = (acc.clone(), tid.clone());
                action = Some(Box::new(move |app: &mut Self| {
                    app.send(Command::MarkRead { account_id: a, thread_id: t, unread: !unread });
                }));
            }
            if !user_labels.is_empty() {
                let (lrect, lresp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
                if lresp.hovered() {
                    ui.painter().circle_filled(lrect.center(), 17.0, hover_with(p.hover, 1.0));
                }
                icons::draw(ui.painter(), Icon::Label, lrect.center(), 18.0, p.text_dim);
                let lresp = lresp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("Change labels");
                egui::Popup::menu(&lresp).show(|ui| {
                    ui.set_min_width(190.0);
                    for l in &user_labels {
                        let has = detail.summary.label_ids.iter().any(|x| x == &l.id);
                        let text = if has {
                            format!("✓ {}", l.name)
                        } else {
                            format!("   {}", l.name)
                        };
                        if ui.button(text).clicked() {
                            let (a, t, label_id) = (acc.clone(), tid.clone(), l.id.clone());
                            action = Some(Box::new(move |app: &mut Self| {
                                app.send(Command::ChangeLabel {
                                    account_id: a,
                                    thread_id: t,
                                    label_id,
                                    add: !has,
                                });
                            }));
                            ui.close();
                        }
                    }
                });
            }
            // Gmail-style overflow (three-dot) menu.
            let (mrect, mresp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
            if mresp.hovered() {
                ui.painter().circle_filled(mrect.center(), 17.0, hover_with(p.hover, 1.0));
            }
            icons::draw(ui.painter(), Icon::MoreVert, mrect.center(), 18.0, p.text_dim);
            let mresp = mresp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("More");
            egui::Popup::menu(&mresp).show(|ui| {
                ui.set_min_width(250.0);
                ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
                    if ui.button("Reply").clicked() {
                        let mut d = sync::build_reply_draft(&detail, &from_addr, false);
                        let a = acc.clone();
                        d.account_id = a.clone();
                        action = Some(Box::new(move |app: &mut Self| app.open_compose(d, a)));
                        ui.close();
                    }
                    if ui.button("Forward").clicked() {
                        let mut d = sync::build_reply_draft(&detail, &from_addr, true);
                        let a = acc.clone();
                        d.account_id = a.clone();
                        action = Some(Box::new(move |app: &mut Self| app.open_compose(d, a)));
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button(if trashed { "Delete forever" } else { "Delete" })
                        .clicked()
                    {
                        let (a, t) = (acc.clone(), tid.clone());
                        action = Some(Box::new(move |app: &mut Self| {
                            if trashed {
                                app.send(Command::DeleteForever { account_id: a, thread_id: t });
                            } else {
                                app.send(Command::Trash { account_id: a, thread_id: t });
                            }
                        }));
                        ui.close();
                    }
                    if ui
                        .button(if unread { "Mark as read" } else { "Mark as unread" })
                        .clicked()
                    {
                        let (a, t) = (acc.clone(), tid.clone());
                        action = Some(Box::new(move |app: &mut Self| {
                            app.send(Command::MarkRead { account_id: a, thread_id: t, unread: !unread });
                        }));
                        ui.close();
                    }
                    ui.separator();
                    let sender_label = if detail.summary.from_name.trim().is_empty() {
                        detail.summary.from_email.clone()
                    } else {
                        detail.summary.from_name.clone()
                    };
                    if ui.button(format!("Block '{sender_label}'")).clicked() {
                        let (a, t, email) = (
                            acc.clone(),
                            tid.clone(),
                            detail.summary.from_email.clone(),
                        );
                        action = Some(Box::new(move |app: &mut Self| {
                            if !email.trim().is_empty()
                                && !app
                                    .settings
                                    .blocked_senders
                                    .iter()
                                    .any(|b| b.eq_ignore_ascii_case(email.trim()))
                            {
                                app.settings.blocked_senders.push(email.trim().to_string());
                                app.settings.save();
                            }
                            app.send(Command::Trash { account_id: a, thread_id: t });
                            app.toast(format!("Blocked {email}"), false);
                        }));
                        ui.close();
                    }
                    if !is_spam && ui.button("Report spam").clicked() {
                        let (a, t) = (acc.clone(), tid.clone());
                        action = Some(Box::new(move |app: &mut Self| {
                            app.send(Command::Spam { account_id: a, thread_id: t, spam: true });
                        }));
                        ui.close();
                    }
                    if ui.button("Report phishing").clicked() {
                        let (a, t) = (acc.clone(), tid.clone());
                        action = Some(Box::new(move |app: &mut Self| {
                            app.send(Command::Spam { account_id: a, thread_id: t, spam: true });
                            app.toast("Reported phishing", false);
                        }));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Filter messages like this").clicked() {
                        let email = detail.summary.from_email.clone();
                        action = Some(Box::new(move |app: &mut Self| {
                            app.search.clear();
                            app.search_opts.clear();
                            app.search_opts.from = email.clone();
                            app.folder = Selection::AllMail;
                            app.run_search();
                        }));
                        ui.close();
                    }
                    if ui.button("Translate").clicked() {
                        let text: String = last_msg
                            .as_ref()
                            .map(|m| m.body_text.chars().take(900).collect())
                            .unwrap_or_default();
                        let url = format!(
                            "https://translate.google.com/?sl=auto&tl=en&op=translate&text={}",
                            percent_encode(&text)
                        );
                        action = Some(Box::new(move |app: &mut Self| {
                            if let Err(e) = open::that(&url) {
                                app.toast(format!("Could not open browser: {e}"), true);
                            }
                        }));
                        ui.close();
                    }
                    if ui.button("Print").clicked() {
                        let html = last_msg.as_ref().map(printable_html).unwrap_or_default();
                        action = Some(Box::new(move |app: &mut Self| {
                            let path = std::env::temp_dir().join(format!(
                                "lunamail-print-{}.html",
                                std::process::id()
                            ));
                            match std::fs::write(&path, &html).and_then(|_| open::that(&path)) {
                                Ok(()) => app.toast("Opened a printable page in your browser", false),
                                Err(e) => app.toast(format!("Could not print: {e}"), true),
                            }
                        }));
                        ui.close();
                    }
                    if ui.button("Download message").clicked() {
                        if let Some(msg) = last_msg.clone() {
                            let raw = raw_message_text(&msg);
                            let default_name = format!("{}.eml", sanitize_filename(&msg.subject));
                            if let Some(path) = rfd::FileDialog::new()
                                .set_file_name(default_name)
                                .save_file()
                            {
                                let (text, error) = match std::fs::write(&path, raw) {
                                    Ok(()) => (format!("Saved to {}", path.display()), false),
                                    Err(e) => (format!("Could not save: {e}"), true),
                                };
                                action = Some(Box::new(move |app: &mut Self| {
                                    app.toast(text.clone(), error);
                                }));
                            }
                        }
                        ui.close();
                    }
                    if ui.button("Show original").clicked() {
                        if let Some(msg) = last_msg.clone() {
                            action = Some(Box::new(move |app: &mut Self| {
                                app.reader_original = Some(raw_message_text(&msg));
                            }));
                        }
                        ui.close();
                    }
                });
            });
            ui.add_space(6.0);
            self.mail_zoom_controls(ui, p);
        });
        ui.add_space(2.0);

        let cached_heights = self.reader_heights.remove(&detail.summary.id);
        let reader_hover_rect = ui.available_rect_before_wrap();
        let reader_hovered = ui.rect_contains_pointer(reader_hover_rect);
        self.reader_scroll
            .pump(ui, reader_hovered, self.settings.trackpad_scroll_speed);
        let mut reader_area = ScrollArea::vertical()
            .id_salt("reader_scroll")
            .auto_shrink([false, false])
            .scroll_source(egui::scroll_area::ScrollSource {
                mouse_wheel: false,
                ..Default::default()
            });
        if let Some(offset) = self.reader_scroll.applied_offset() {
            reader_area = reader_area.vertical_scroll_offset(offset);
        }
        let reader_heights_out = reader_area.show_viewport(ui, |ui, viewport| {
                let origin_y = ui.max_rect().top();
                let avail = ui.available_width();
                let outer_pad = if avail < 900.0 { 10.0 } else { 24.0 };
                let content_w = (avail - outer_pad * 2.0).clamp(280.0, 980.0);
                let left = ((avail - content_w) * 0.5).max(0.0);
                ui.horizontal(|ui| {
                    ui.add_space(left);
                    ui.vertical(|ui| {
                        ui.set_width(content_w);
                        ui.add_space(10.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(detail.summary.subject.clone())
                                    .font(FontId::proportional(24.0))
                                    .strong()
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                        ui.add_space(14.0);
                        let messages = &detail.messages;
                        let view_top = origin_y + viewport.min.y - 240.0;
                        let view_bottom = origin_y + viewport.max.y + 240.0;
                        let keys: Vec<(usize, usize, u32)> = messages
                            .iter()
                            .map(|m| {
                                let h = self
                                    .images
                                    .rendered_height(&m.id)
                                    .map(f32::to_bits)
                                    .unwrap_or(0);
                                (m.body_text.len(), m.body_html.as_deref().map_or(0, str::len), h ^ self.settings.mail_zoom.to_bits().rotate_left(7))
                            })
                            .collect();
                        let cached = cached_heights
                            .as_ref()
                            .filter(|c| (c.width - content_w).abs() < 0.5 && c.keys == keys);
                        let mut measured: Vec<f32> = Vec::with_capacity(messages.len());
                        for (idx, msg) in messages.iter().enumerate() {
                            let before = ui.cursor().top();
                            let card_height = cached.and_then(|c| c.heights.get(idx).copied());
                            if let Some(h) = card_height
                                .filter(|h| before + h < view_top || before > view_bottom)
                            {
                                // Off-screen: advance past the card without drawing it.
                                ui.add_space(h.max(0.0));
                                measured.push(ui.cursor().top() - before);
                                if idx + 1 < messages.len() {
                                    ui.add_space(14.0);
                                }
                                continue;
                            }
                            ui.push_id(msg.id.as_str(), |ui| {
                            let card_fill = p.surface;
                            Frame::new()
                                .fill(card_fill)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(CornerRadius::same(16))
                                .inner_margin(Margin::same(0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    // Header
                                    Frame::new()
                                        .inner_margin(Margin { left: 20, right: 20, top: 16, bottom: 12 })
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                let avatar_col =
                                                    theme::avatar_color(&msg.from.email, p.dark);
                                                let (rect, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                                                let picture = self.accounts.iter()
                                                    .find(|a| a.email.eq_ignore_ascii_case(&msg.from.email))
                                                    .and_then(|a| a.picture.as_deref());
                                                self.avatars.draw(ui.painter(), rect.center(), 18.0, &msg.from.email,
                                                    picture, &initials_for(&msg.from.name, &msg.from.email),
                                                    avatar_col, self.settings.sender_pictures);
                                                ui.add_space(6.0);
                                                ui.vertical(|ui| {
                                                    ui.set_max_width((ui.available_width() - 160.0).max(110.0));
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 6.0;
                                                        let name = if msg.from.name.trim().is_empty() { msg.from.email.clone() } else { msg.from.name.clone() };
                                                        ui.label(RichText::new(name).strong().size(14.0).color(p.text));
                                                        if !msg.from.name.trim().is_empty() && !msg.from.email.trim().is_empty() {
                                                            ui.label(RichText::new(format!("<{}>", msg.from.email)).size(12.0).color(p.text_faint));
                                                        }
                                                        if !msg.list_unsubscribe.trim().is_empty() {
                                                            ui.add_space(6.0);
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new("Unsubscribe")
                                                                            .size(12.0)
                                                                            .color(p.accent),
                                                                    )
                                                                    .frame(false),
                                                                )
                                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                                .on_hover_text(msg.list_unsubscribe.trim())
                                                                .clicked()
                                                            {
                                                                if let Some(url) = unsubscribe_url(&msg.list_unsubscribe) {
                                                                    if let Err(e) = open::that(&url) {
                                                                        action = Some(Box::new(move |app: &mut Self| {
                                                                            app.toast(format!("Could not open link: {e}"), true);
                                                                        }));
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    });
                                                    let to_resp = ui.add(
                                                        egui::Button::new(
                                                            RichText::new("to me  ▾")
                                                                .size(12.0)
                                                                .color(p.text_faint),
                                                        )
                                                        .frame(false),
                                                    );
                                                    egui::Popup::menu(&to_resp).show(|ui| {
                                                        ui.set_min_width(280.0);
                                                        ui.label(
                                                            RichText::new(format!(
                                                                "from: {} <{}>",
                                                                if msg.from.name.trim().is_empty() {
                                                                    msg.from.email.as_str()
                                                                } else {
                                                                    msg.from.name.as_str()
                                                                },
                                                                msg.from.email
                                                            ))
                                                            .size(12.0),
                                                        );
                                                        let to_list = if msg.to.is_empty() {
                                                            "me".to_string()
                                                        } else {
                                                            msg.to.iter().map(|a| a.label()).collect::<Vec<_>>().join(", ")
                                                        };
                                                        ui.label(RichText::new(format!("to: {to_list}")).size(12.0));
                                                        if !msg.cc.is_empty() {
                                                            ui.label(
                                                                RichText::new(format!(
                                                                    "cc: {}",
                                                                    msg.cc.iter().map(|a| a.label()).collect::<Vec<_>>().join(", ")
                                                                ))
                                                                .size(12.0),
                                                            );
                                                        }
                                                        if !msg.bcc.is_empty() {
                                                            ui.label(
                                                                RichText::new(format!(
                                                                    "bcc: {}",
                                                                    msg.bcc.iter().map(|a| a.label()).collect::<Vec<_>>().join(", ")
                                                                ))
                                                                .size(12.0),
                                                            );
                                                        }
                                                    });
                                                });
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    ui.add_space(4.0);
                                                    // Per-message more menu.
                                                    let (mr, mresp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                                                    if mresp.hovered() {
                                                        ui.painter().circle_filled(mr.center(), 14.0, hover_with(p.hover, 1.0));
                                                    }
                                                    icons::draw(ui.painter(), Icon::MoreVert, mr.center(), 16.0, p.text_dim);
                                                    let mresp = mresp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("More");
                                                    egui::Popup::menu(&mresp).show(|ui| {
                                                        ui.set_min_width(230.0);
                                                        if ui.button("Reply").clicked() {
                                                            let mut d = sync::build_reply_draft(&detail, &from_addr, false);
                                                            let a = acc.clone();
                                                            d.account_id = a.clone();
                                                            action = Some(Box::new(move |app: &mut Self| app.open_compose(d, a)));
                                                            ui.close();
                                                        }
                                                        if ui.button("Forward").clicked() {
                                                            let mut d = sync::build_reply_draft(&detail, &from_addr, true);
                                                            let a = acc.clone();
                                                            d.account_id = a.clone();
                                                            action = Some(Box::new(move |app: &mut Self| app.open_compose(d, a)));
                                                            ui.close();
                                                        }
                                                        ui.separator();
                                                        if ui.button(if trashed { "Delete forever" } else { "Delete" }).clicked() {
                                                            let (a, t) = (acc.clone(), tid.clone());
                                                            action = Some(Box::new(move |app: &mut Self| {
                                                                if trashed {
                                                                    app.send(Command::DeleteForever { account_id: a, thread_id: t });
                                                                } else {
                                                                    app.send(Command::Trash { account_id: a, thread_id: t });
                                                                }
                                                            }));
                                                            ui.close();
                                                        }
                                                        if ui.button(if unread { "Mark as read" } else { "Mark as unread" }).clicked() {
                                                            let (a, t) = (acc.clone(), tid.clone());
                                                            action = Some(Box::new(move |app: &mut Self| {
                                                                app.send(Command::MarkRead { account_id: a, thread_id: t, unread: !unread });
                                                            }));
                                                            ui.close();
                                                        }
                                                        ui.separator();
                                                        if ui.button("Show original").clicked() {
                                                            let msg_clone = msg.clone();
                                                            action = Some(Box::new(move |app: &mut Self| {
                                                                app.reader_original = Some(raw_message_text(&msg_clone));
                                                            }));
                                                            ui.close();
                                                        }
                                                    });
                                                    // Reply arrow
                                                    let (rr, rresp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                                                    if rresp.hovered() {
                                                        ui.painter().circle_filled(rr.center(), 14.0, hover_with(p.hover, 1.0));
                                                    }
                                                    icons::draw(ui.painter(), Icon::Reply, rr.center(), 16.0, p.text_dim);
                                                    if rresp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Reply").clicked() {
                                                        let mut d = sync::build_reply_draft(&detail, &from_addr, false);
                                                        let a = acc.clone();
                                                        d.account_id = a.clone();
                                                        action = Some(Box::new(move |app: &mut Self| app.open_compose(d, a)));
                                                    }
                                                    // Emoji reaction (opens a reply draft with the emoji).
                                                    let (er, eresp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                                                    if eresp.hovered() {
                                                        ui.painter().circle_filled(er.center(), 14.0, hover_with(p.hover, 1.0));
                                                    }
                                                    icons::draw(ui.painter(), Icon::Smile, er.center(), 16.0, p.text_dim);
                                                    let eresp = eresp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Add reaction");
                                                    egui::Popup::menu(&eresp).show(|ui| {
                                                        ui.horizontal(|ui| {
                                                            for emoji in ["👍", "❤️", "😂", "🎉", "🙏", "😮"] {
                                                                if ui.add(egui::Button::new(RichText::new(emoji).size(17.0))).clicked() {
                                                                    let mut d = sync::build_reply_draft(&detail, &from_addr, false);
                                                                    d.body = emoji.to_string();
                                                                    let a = acc.clone();
                                                                    d.account_id = a.clone();
                                                                    action = Some(Box::new(move |app: &mut Self| app.open_compose(d, a)));
                                                                    ui.close();
                                                                }
                                                            }
                                                        });
                                                    });
                                                    // Star
                                                    if icon_button(ui, p, if starred { Icon::StarFilled } else { Icon::Star }).on_hover_text("Star").clicked() {
                                                        let (a, t) = (acc.clone(), tid.clone());
                                                        action = Some(Box::new(move |app: &mut Self| {
                                                            app.send(Command::ToggleStar { account_id: a, thread_id: t, starred: !starred });
                                                        }));
                                                    }
                                                    ui.add_space(4.0);
                                                    ui.label(
                                                        RichText::new(message_time_label(msg.date))
                                                            .size(12.0)
                                                            .color(p.text_faint),
                                                    );
                                                });
                                            });
                                        });

                                    let (line, _) = ui.allocate_exact_size(
                                        Vec2::new(ui.available_width(), 1.0),
                                        Sense::hover(),
                                    );
                                    ui.painter().rect_filled(line, 0.0, p.border);

                                    // Message body: Gmail-like readable width/spacing.
                                    Frame::new()
                                        .inner_margin(Margin { left: 24, right: 24, top: 18, bottom: 22 })
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            let body_avail = ui.available_width();
                                            let body_w = body_avail.clamp(260.0, 860.0);
                                            let body_left = ((body_avail - body_w) * 0.5).max(0.0);
                                            ui.horizontal(|ui| {
                                                ui.add_space(body_left);
                                                ui.vertical(|ui| {
                                                    ui.set_width(body_w);
                                                    html_view::render_message(ui, p, msg, &mut self.images, self.settings.mail_zoom);
                                                });
                                            });
                                        });

                                    if msg.attachments.iter().any(|a| !(a.inline && !a.content_id.is_empty())) {
                                        let (line, _) = ui.allocate_exact_size(
                                            Vec2::new(ui.available_width(), 1.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().rect_filled(line, 0.0, p.border);
                                        Frame::new()
                                            .inner_margin(Margin { left: 20, right: 20, top: 12, bottom: 16 })
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                let visible_attachments: Vec<_> = msg.attachments.iter()
                                                    .filter(|a| !(a.inline && !a.content_id.is_empty()))
                                                    .collect();
                                                ui.label(
                                                    RichText::new(format!("{} attachment{}", visible_attachments.len(), if visible_attachments.len() == 1 { "" } else { "s" }))
                                                        .size(12.5)
                                                        .strong()
                                                        .color(p.text_dim),
                                                );
                                                ui.add_space(8.0);
                                                ui.spacing_mut().item_spacing.y = 10.0;
                                                for row in visible_attachments.chunks(attachment_cards::per_row(ui.available_width())) {
                                                ui.horizontal_top(|ui| {
                                                    ui.spacing_mut().item_spacing.x = attachment_cards::GAP;
                                                    for &att in row {
                                                        let Some(event) = attachment_cards::card(ui, p, &account.id, att, &mut self.thumbs) else {
                                                            continue;
                                                        };
                                                        let account_id = account.id.clone();
                                                        let message_id = att.message_id.clone();
                                                        let attachment_id = att.attachment_id.clone();
                                                        let filename = att.filename.clone();
                                                        match event {
                                                            attachment_cards::CardEvent::Load { key, kind } => {
                                                                let _ = self.cmd.send(Command::Thumbnail {
                                                                    key, account_id, message_id, attachment_id, filename, kind,
                                                                });
                                                            }
                                                            attachment_cards::CardEvent::Open => {
                                                                action = Some(Box::new(move |app: &mut Self| {
                                                                    app.next_request += 1;
                                                                    let request = app.next_request;
                                                                    app.send(Command::OpenAttachment {
                                                                        request, account_id, message_id, attachment_id, filename,
                                                                    });
                                                                }));
                                                            }
                                                            attachment_cards::CardEvent::Save => {
                                                                if let Some(path) = rfd::FileDialog::new().set_file_name(&filename).save_file() {
                                                                    let path = path.to_string_lossy().to_string();
                                                                    action = Some(Box::new(move |app: &mut Self| {
                                                                        app.next_request += 1;
                                                                        let request = app.next_request;
                                                                        app.send(Command::SaveAttachment {
                                                                            request, account_id, message_id, attachment_id, filename, path,
                                                                        });
                                                                    }));
                                                                }
                                                            }
                                                        }
                                                    }
                                                });
                                                }
                                            });
                                    }
                                });
                            });
                            measured.push(ui.cursor().top() - before);
                            if idx + 1 < messages.len() {
                                ui.add_space(14.0);
                            }
                        }
                        let measured = (measured.len() == messages.len()).then_some(ReaderHeights {
                            width: content_w,
                            keys,
                            heights: measured,
                        });
                        if let Some(orig) = self.reader_original.clone() {
                            ui.add_space(12.0);
                            Frame::new()
                                .fill(p.surface)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(Margin::same(14))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("Original message")
                                                .strong()
                                                .size(13.0)
                                                .color(p.text),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if ui.button("Close").clicked() {
                                                action = Some(Box::new(|app: &mut Self| {
                                                    app.reader_original = None;
                                                }));
                                            }
                                        });
                                    });
                                    ui.add_space(6.0);
                                    ScrollArea::vertical()
                                        .id_salt("original_scroll")
                                        .max_height(320.0)
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(orig)
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(p.text_dim),
                                                )
                                                .wrap(),
                                            );
                                        });
                                });
                        }
                        ui.add_space(24.0);
                        measured
                    })
                })
                .inner
            });
        self.reader_scroll.finish(
            reader_heights_out.state.clamped_offset().y,
            reader_heights_out.content_size.y,
            reader_heights_out.inner_rect.height(),
        );
        if let Some(cache) = reader_heights_out.inner.inner {
            if self.reader_heights.len() > 24 {
                self.reader_heights.clear();
            }
            self.reader_heights.insert(detail.summary.id.clone(), cache);
        }

        // Gmail-style bottom action bar: Reply, Forward, emoji reaction.
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            if pill_icon_button(ui, p, Icon::Reply, "Reply").clicked() {
                let mut d = sync::build_reply_draft(&detail, &from_addr, false);
                let a = account.id.clone();
                d.account_id = a.clone();
                action = Some(Box::new(move |app: &mut Self| app.open_compose(d, a)));
            }
            ui.add_space(4.0);
            if pill_icon_button(ui, p, Icon::Forward, "Forward").clicked() {
                let mut d = sync::build_reply_draft(&detail, &from_addr, true);
                let a = account.id.clone();
                d.account_id = a.clone();
                action = Some(Box::new(move |app: &mut Self| app.open_compose(d, a)));
            }
            ui.add_space(4.0);
            let (erect, eresp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
            if eresp.hovered() {
                ui.painter().circle_filled(erect.center(), 17.0, hover_with(p.hover, 1.0));
            }
            ui.painter().circle_stroke(
                erect.center(),
                16.0,
                Stroke::new(1.0, with_alpha(p.border, 200)),
            );
            icons::draw(ui.painter(), Icon::Smile, erect.center(), 17.0, p.text_dim);
            let eresp = eresp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Add reaction");
            egui::Popup::menu(&eresp).show(|ui| {
                ui.horizontal(|ui| {
                    for emoji in ["👍", "❤️", "😂", "🎉", "🙏", "😮"] {
                        if ui.add(egui::Button::new(RichText::new(emoji).size(17.0))).clicked() {
                            let mut d = sync::build_reply_draft(&detail, &from_addr, false);
                            d.body = emoji.to_string();
                            let a = account.id.clone();
                            d.account_id = a.clone();
                            action = Some(Box::new(move |app: &mut Self| app.open_compose(d, a)));
                            ui.close();
                        }
                    }
                });
            });
        });
        ui.add_space(6.0);

        self.selected = Some(detail);
        if let Some(f) = action {
            f(self);
        }
    }

    fn ui_compose_page(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(mut comp) = self.compose.take() else { return };
        let ctx = ui.ctx().clone();
        // Add files and images from the app-level clipboard worker.
        let pasted_files = std::mem::take(&mut self.pending_paste_files);
        if !pasted_files.is_empty() {
            let single_image =
                pasted_files.len() == 1 && is_image(&pasted_files[0].to_string_lossy());
            let before = comp.draft.attachments.len();
            let had_warning = comp.attachment_warning.is_some();
            compose_add_attachments(&mut comp, pasted_files);
            let added = comp.draft.attachments.len() - before;
            let rejected = had_warning || comp.attachment_warning.is_some();
            let message = if added == 0 && rejected {
                "File not added: over Gmail's 25 MB limit".to_string()
            } else if added == 0 {
                "No new files pasted".to_string()
            } else if single_image && added == 1 {
                "Image pasted".to_string()
            } else if added == 1 {
                "1 file pasted".to_string()
            } else {
                format!("{added} files pasted")
            };
            comp.set_paste_status(message);
        }
        if let Some(msg) = self.paste_status_msg.take() {
            comp.set_paste_status(msg);
        }
        let clipboard_busy = self.clip_paste_rx.is_some();
        let mut open = true;
        let mut send_requested = false;
        let mut schedule_requested = false;
        let mut save_requested = false;
        let mut discard_requested = false;

        let avail_w = ui.available_width();
        let avail_h = ui.available_height();
        let compact = avail_w < 680.0;
        let outer_pad = 0.0_f32;
        let card_w = (avail_w - outer_pad * 2.0).clamp(300.0, 900.0);
        let card_h = (avail_h - outer_pad * 2.0).max(360.0);
        let pad_x = if avail_w < 520.0 { 16.0 } else { 24.0 };
        let header_h = 48.0;
        let footer_h = 56.0;
        let toolbar_h = 48.0;
        let schedule_h = if comp.schedule_mode { 40.0 } else { 0.0 };
        let label_w = 64.0;
        let attach_reserved = if comp.draft.attachments.is_empty() {
            0.0
        } else if comp.draft.attachments.iter().any(|a| is_image(a)) {
            136.0
        } else {
            62.0
        };
        let top_gap = if avail_h > card_h + outer_pad * 2.0 {
            outer_pad + (avail_h - card_h - outer_pad * 2.0) * 0.5
        } else {
            outer_pad
        };
        let status_line = if comp.sending {
            if comp.draft.attachments.is_empty() {
                "Sending…"
            } else {
                "Uploading attachments…"
            }
        } else if comp.saving_draft {
            "Saving…"
        } else if comp.snapshot() != comp.saved_snapshot {
            "Unsaved changes"
        } else {
            "Saved"
        };

        ui.add_space(top_gap);
        ui.horizontal(|ui| {
            ui.add_space(((avail_w - card_w) * 0.5).max(0.0));
            Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, with_alpha(p.border, 220)))
                .corner_radius(CornerRadius::same(14))
                .shadow(p.shadow)
                .inner_margin(Margin::ZERO)
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(card_w);
                        ui.set_height(card_h);
                        let content_top = ui.cursor().top();

                        // Header: tonal strip with the app mark, title and window controls.
                        let header_rect = egui::Rect::from_min_size(
                            ui.cursor().min,
                            Vec2::new(card_w, header_h),
                        );
                        ui.painter().rect_filled(
                            header_rect,
                            CornerRadius { nw: 14, ne: 14, sw: 0, se: 0 },
                            p.surface_alt,
                        );
                        ui.painter().rect_filled(
                            egui::Rect::from_min_max(
                                Pos2::new(header_rect.left(), header_rect.bottom() - 1.0),
                                header_rect.max,
                            ),
                            0.0,
                            with_alpha(p.border, 150),
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(card_w, header_h),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_min_size(Vec2::new(card_w, header_h));
                                ui.add_space(pad_x - 4.0);
                                let (mark, _) = ui.allocate_exact_size(
                                    Vec2::splat(26.0),
                                    Sense::hover(),
                                );
                                ui.painter().rect_filled(
                                    mark,
                                    CornerRadius::same(7),
                                    p.accent,
                                );
                                icons::draw(
                                    ui.painter(),
                                    Icon::Mail,
                                    mark.center(),
                                    15.0,
                                    p.on_accent,
                                );
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new("New message")
                                        .size(15.5)
                                        .strong()
                                        .color(p.text),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add_space(pad_x - 8.0);
                                    if icon_button(ui, p, Icon::Close)
                                        .on_hover_text("Save and close (Esc)")
                                        .clicked()
                                    {
                                        if !comp.sending {
                                            open = false;
                                        }
                                    }
                                    if icon_button(ui, p, Icon::PopOut)
                                        .on_hover_text(if self.compose_full {
                                            "Restore size"
                                        } else {
                                            "Pop out"
                                        })
                                        .clicked()
                                    {
                                        self.compose_full = !self.compose_full;
                                    }
                                    if icon_button(ui, p, Icon::Minimize)
                                        .on_hover_text("Minimise")
                                        .clicked()
                                    {
                                        self.compose_min = true;
                                    }
                                });
                            },
                        );
                        ui.add_space(10.0);

                        // Recipient section: To, optional Cc/Bcc.
                        let remote_pictures = self.settings.sender_pictures;
                        recipient_row(ui, p, &mut comp, &mut self.avatars, &self.accounts, remote_pictures, RecipientField::To, pad_x, compact);
                        if comp.show_cc {
                            recipient_row(ui, p, &mut comp, &mut self.avatars, &self.accounts, remote_pictures, RecipientField::Cc, pad_x, compact);
                        }
                        if comp.show_bcc {
                            recipient_row(ui, p, &mut comp, &mut self.avatars, &self.accounts, remote_pictures, RecipientField::Bcc, pad_x, compact);
                        }
                        ui.add_space(4.0);
                        hairline(ui, p, pad_x);

                        // Subject: label centered on the same line as the input.
                        ui.allocate_ui_with_layout(
                            Vec2::new(card_w, 40.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_min_width(card_w);
                                ui.add_space(pad_x);
                                ui.spacing_mut().item_spacing.x = 0.0;
                                field_label(ui, "Subject", p.text_dim, label_w, 40.0);
                                let subject_w =
                                    (card_w - pad_x * 2.0 - label_w).max(100.0);
                                ui.add(
                                    TextEdit::singleline(&mut comp.draft.subject)
                                        .id(egui::Id::unique("compose_subject"))
                                        .hint_text(
                                            RichText::new("Subject").color(p.text_faint),
                                        )
                                        .frame(Frame::new())
                                        .desired_width(subject_w)
                                        .min_size(Vec2::new(subject_w, 38.0))
                                        .align(egui::Align2::LEFT_CENTER)
                                        // Lines up with the text inside the To box.
                                        .margin(Margin::symmetric(12, 0))
                                        .font(FontId::proportional(14.5)),
                                );
                            },
                        );
                        hairline(ui, p, pad_x);

                        // Message editor: grows with the content inside a scroll area.
                        let used_h = ui.cursor().top() - content_top;
                        let body_h = (card_h
                            - used_h
                            - footer_h
                            - toolbar_h
                            - schedule_h
                            - attach_reserved
                            - 16.0)
                            .max(110.0);
                        ScrollArea::vertical()
                            .id_salt("compose_body_scroll")
                            .auto_shrink([false, false])
                            .max_height(body_h)
                            .min_scrolled_height(body_h)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.add_space(pad_x);
                                    let edit_w = (card_w - pad_x * 2.0).max(100.0);
                                    let spans_snapshot = comp.spans.clone();
                                    let text_color = p.text;
                                    let accent = p.accent;
                                    let mut layouter = |ui: &Ui,
                                                       buf: &dyn egui::TextBuffer,
                                                       wrap_width: f32| {
                                        let job = compose::layout_body(
                                            buf.as_str(),
                                            &spans_snapshot,
                                            FontId::proportional(14.5),
                                            text_color,
                                            accent,
                                            wrap_width,
                                        );
                                        ui.fonts_mut(|f| f.layout_job(job))
                                    };
                                    let output = TextEdit::multiline(&mut comp.draft.body)
                                        .id(egui::Id::unique("compose_body_edit"))
                                        .hint_text(
                                            RichText::new("Write your message…")
                                                .color(p.text_faint),
                                        )
                                        .frame(Frame::new())
                                        .desired_width(edit_w)
                                        .desired_rows(10)
                                        .margin(Margin::symmetric(0, 8))
                                        .font(FontId::proportional(14.5))
                                        .layouter(&mut layouter)
                                        .show(ui);
                                    let pasted_chars = ui.ctx().input(|i| {
                                        i.events
                                            .iter()
                                            .filter_map(|e| match e {
                                                egui::Event::Paste(t) => Some(t.chars().count()),
                                                _ => None,
                                            })
                                            .sum::<usize>()
                                    });
                                    if pasted_chars > 0 {
                                        comp.set_paste_status(format!(
                                            "Text pasted ({pasted_chars} characters)"
                                        ));
                                    }
                                    if output.response.changed() {
                                        let old = comp.last_body.clone();
                                        compose::adjust_spans(
                                            &mut comp.spans,
                                            &old,
                                            &comp.draft.body,
                                        );
                                        comp.last_body = comp.draft.body.clone();
                                    }
                                    if output.response.has_focus() {
                                        if let Some(range) = output.cursor_range {
                                            let p: usize = range.primary.index.into();
                                            let s: usize = range.secondary.index.into();
                                            comp.body_selection = (p.min(s), p.max(s));
                                            comp.body_cursor = p;
                                        }
                                    }
                                });
                                ui.add_space(8.0);
                            });

                        // Attachment previews and upload progress.
                        if !comp.draft.attachments.is_empty() {
                            compose_attachments_ui(ui, p, &mut comp, pad_x);
                            if comp.sending {
                                ui.horizontal(|ui| {
                                    ui.add_space(pad_x);
                                    ui.add(
                                        egui::ProgressBar::new(0.5)
                                            .animate(true)
                                            .desired_width((card_w - pad_x * 2.0).max(100.0))
                                            .text(
                                                RichText::new("Uploading attachments…")
                                                    .size(11.5),
                                            ),
                                    );
                                });
                            }
                        }
                        if let Some(note) = &comp.attachment_note {
                            ui.horizontal(|ui| {
                                ui.add_space(pad_x);
                                ui.label(
                                    RichText::new(note).size(11.5).color(p.danger),
                                );
                            });
                        }
                        // Paste status: busy spinner, then the last result for a few seconds.
                        if clipboard_busy {
                            ui.horizontal(|ui| {
                                ui.add_space(pad_x);
                                ui.add(egui::Spinner::new().size(11.0).color(p.accent));
                                ui.label(
                                    RichText::new("Reading clipboard…")
                                        .size(11.5)
                                        .color(p.text_dim),
                                );
                            });
                            ui.ctx().request_repaint_after(Duration::from_millis(100));
                        } else if let Some(status) = comp.paste_status.clone() {
                            if comp.paste_status_at.elapsed() > Duration::from_secs(6) {
                                comp.paste_status = None;
                            } else {
                                ui.horizontal(|ui| {
                                    ui.add_space(pad_x);
                                    ui.label(
                                        RichText::new(status)
                                            .size(11.5)
                                            .color(p.text_dim),
                                    );
                                });
                                ui.ctx().request_repaint_after(Duration::from_millis(500));
                            }
                        }

                        // Link editor shown below the toolbar when adding a link.
                        let mut link_apply = false;
                        let mut link_remove = false;
                        let mut link_cancel = false;
                        if let Some((start, end, url)) = comp.link_prompt.clone() {
                            ui.horizontal(|ui| {
                                ui.add_space(pad_x);
                                Frame::new()
                                    .fill(p.surface_alt)
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new("URL")
                                                    .size(12.0)
                                                    .color(p.text_dim),
                                            );
                                            let mut edited = url.clone();
                                            let resp = ui.add(
                                                TextEdit::singleline(&mut edited)
                                                    .id(egui::Id::unique("compose_link_url"))
                                                    .hint_text(
                                                        RichText::new("https://example.com")
                                                            .color(p.text_faint),
                                                    )
                                                    .desired_width((card_w - 300.0).clamp(110.0, 340.0))
                                                    .font(FontId::proportional(13.0)),
                                            );
                                            if resp.changed() {
                                                comp.link_prompt =
                                                    Some((start, end, edited.clone()));
                                            }
                                            if ui.add(text_button("Apply", p, true)).clicked() {
                                                if let Some((_, _, current)) = &comp.link_prompt {
                                                    comp.link_prompt =
                                                        Some((start, end, current.clone()));
                                                }
                                                link_apply = true;
                                            }
                                            if ui.add(text_button("Remove", p, false)).clicked() {
                                                link_remove = true;
                                            }
                                            if ui.add(text_button("Cancel", p, false)).clicked() {
                                                link_cancel = true;
                                            }
                                        });
                                    });
                            });
                            ui.add_space(4.0);
                        }
                        let text_len = comp.draft.body.chars().count();
                        if link_apply {
                            if let Some((start, end, url)) = comp.link_prompt.clone() {
                                compose::set_link(
                                    &mut comp.spans,
                                    start,
                                    end,
                                    url,
                                    text_len,
                                );
                            }
                            comp.link_prompt = None;
                        } else if link_remove {
                            if let Some((start, end, _)) = comp.link_prompt.clone() {
                                compose::remove_links(&mut comp.spans, start, end);
                            }
                            comp.link_prompt = None;
                        } else if link_cancel {
                            comp.link_prompt = None;
                        }

                        // Formatting toolbar.
                        let sel = comp.body_selection;
                        let cursor = comp.body_cursor;
                        let active_pos = if sel.0 != sel.1 {
                            sel.0.min(sel.1)
                        } else {
                            cursor.min(text_len.saturating_sub(1))
                        };
                        let bold_on = compose::is_bold_at(&comp.spans, active_pos);
                        let italic_on = compose::is_italic_at(&comp.spans, active_pos);
                        let underline_on = compose::is_underline_at(&comp.spans, active_pos);
                        let mut fmt_action: Option<FmtAction> = None;
                        let mut insert_emoji: Option<&'static str> = None;
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add_space(pad_x);
                            let bar_w = (card_w - pad_x * 2.0).max(140.0);
                            Frame::new()
                                .fill(p.surface_alt)
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(6, 4))
                                .show(ui, |ui| {
                                    ui.set_width(bar_w - 12.0);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 2.0;
                                        let sep = |ui: &mut Ui| {
                                            ui.add_space(3.0);
                                            let (r, _) = ui.allocate_exact_size(
                                                Vec2::new(1.0, 18.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                r,
                                                0.0,
                                                with_alpha(p.border, 190),
                                            );
                                            ui.add_space(3.0);
                                        };
                                        if fmt_button(ui, p, "B", true, false, false, bold_on, "Bold")
                                            .clicked()
                                        {
                                            fmt_action = Some(FmtAction::Bold);
                                        }
                                        if fmt_button(ui, p, "I", false, true, false, italic_on, "Italic")
                                            .clicked()
                                        {
                                            fmt_action = Some(FmtAction::Italic);
                                        }
                                        if fmt_button(
                                            ui,
                                            p,
                                            "U",
                                            false,
                                            false,
                                            true,
                                            underline_on,
                                            "Underline",
                                        )
                                        .clicked()
                                        {
                                            fmt_action = Some(FmtAction::Underline);
                                        }
                                        sep(ui);
                                        if icon_tool_button(
                                            ui,
                                            p,
                                            Icon::Link,
                                            false,
                                            true,
                                            "Insert link (select text)",
                                        )
                                        .clicked()
                                        {
                                            fmt_action = Some(FmtAction::Link);
                                        }
                                        sep(ui);
                                        if icon_tool_button(
                                            ui,
                                            p,
                                            Icon::ListBullet,
                                            false,
                                            true,
                                            "Bulleted list",
                                        )
                                        .clicked()
                                        {
                                            fmt_action = Some(FmtAction::Bullet);
                                        }
                                        if icon_tool_button(
                                            ui,
                                            p,
                                            Icon::ListNumbered,
                                            false,
                                            true,
                                            "Numbered list",
                                        )
                                        .clicked()
                                        {
                                            fmt_action = Some(FmtAction::Numbered);
                                        }
                                        if icon_tool_button(ui, p, Icon::Quote, false, true, "Quote")
                                            .clicked()
                                        {
                                            fmt_action = Some(FmtAction::Quote);
                                        }
                                        sep(ui);
                                        if icon_tool_button(
                                            ui,
                                            p,
                                            Icon::Indent,
                                            false,
                                            true,
                                            "Increase indent",
                                        )
                                        .clicked()
                                        {
                                            fmt_action = Some(FmtAction::Indent);
                                        }
                                        if icon_tool_button(
                                            ui,
                                            p,
                                            Icon::Outdent,
                                            false,
                                            true,
                                            "Decrease indent",
                                        )
                                        .clicked()
                                        {
                                            fmt_action = Some(FmtAction::Outdent);
                                        }
                                        sep(ui);
                                        let smile = icon_tool_button(
                                            ui,
                                            p,
                                            Icon::Smile,
                                            false,
                                            true,
                                            "Emoji",
                                        );
                                        egui::Popup::menu(&smile).show(|ui| {
                                            ui.set_width(296.0);
                                            ui.spacing_mut().item_spacing.y = 6.0;
                                            for (title, emojis) in EMOJI_GROUPS {
                                                ui.label(
                                                    RichText::new(*title)
                                                        .size(11.5)
                                                        .color(p.text_faint),
                                                );
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 2.0;
                                                    for emoji in *emojis {
                                                        let b = egui::Button::new(
                                                            RichText::new(*emoji).size(18.0).family(egui::FontFamily::Name("emoji".into())),
                                                        )
                                                        .frame(false)
                                                        .min_size(Vec2::splat(30.0));
                                                        if ui
                                                            .add(b)
                                                            .on_hover_cursor(CursorIcon::PointingHand)
                                                            .clicked()
                                                        {
                                                            insert_emoji = Some(emoji);
                                                            ui.close();
                                                        }
                                                    }
                                                });
                                            }
                                        });
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.add_space(4.0);
                                            let words = compose::word_count(&comp.draft.body);
                                            ui.label(
                                                RichText::new(format!(
                                                    "{words} word{}",
                                                    if words == 1 { "" } else { "s" }
                                                ))
                                                .size(11.5)
                                                .color(p.text_faint),
                                            );
                                            if !compact {
                                                ui.add_space(8.0);
                                                ui.label(
                                                    RichText::new("Ctrl+Enter to send")
                                                        .size(11.5)
                                                        .color(p.text_faint),
                                                );
                                            }
                                        });
                                    });
                                });
                        });
                        if let Some(emoji) = insert_emoji {
                            compose_insert_text(&mut comp, emoji);
                        }
                        if let Some(action) = fmt_action {
                            apply_format_action(&mut comp, action, cursor);
                        }

                        if comp.schedule_mode {
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                ui.add_space(pad_x);
                                ui.label(
                                    RichText::new("Send in")
                                        .size(12.5)
                                        .color(p.text_dim),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut comp.schedule_minutes)
                                        .desired_width(46.0)
                                        .margin(Margin::symmetric(6, 5))
                                        .font(FontId::proportional(13.0)),
                                );
                                ui.label(
                                    RichText::new("minutes")
                                        .size(12.5)
                                        .color(p.text_dim),
                                );
                                if footer_button(
                                    ui,
                                    p,
                                    "Confirm",
                                    Some(Icon::Check),
                                    FooterBtnKind::Primary,
                                    true,
                                    "Schedule this email",
                                )
                                .clicked()
                                {
                                    schedule_requested = true;
                                }
                                if footer_button(
                                    ui,
                                    p,
                                    "Cancel",
                                    None,
                                    FooterBtnKind::Ghost,
                                    true,
                                    "Close schedule options",
                                )
                                .clicked()
                                {
                                    comp.schedule_mode = false;
                                }
                            });
                        }

                        hairline(ui, p, pad_x);

                        // Bottom action bar.
                        ui.allocate_ui_with_layout(
                            Vec2::new(card_w, footer_h),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_min_size(Vec2::new(card_w, footer_h));
                                ui.add_space(pad_x);
                                let send_label = if comp.sending { "Sending…" } else { "Send" };
                                if footer_button(
                                    ui,
                                    p,
                                    send_label,
                                    Some(Icon::Send),
                                    FooterBtnKind::SplitSend,
                                    !comp.sending,
                                    "Send (Ctrl+Enter)",
                                )
                                .clicked()
                                {
                                    send_requested = true;
                                }
                                // Split-button chevron with send options.
                                ui.add_space(1.0 - ui.spacing().item_spacing.x);
                                let (chev_rect, chev) = ui.allocate_exact_size(
                                    Vec2::new(28.0, 34.0),
                                    if comp.sending { Sense::hover() } else { Sense::click() },
                                );
                                let chev_fill = if comp.sending {
                                    with_alpha(p.accent, 110)
                                } else if chev.hovered() {
                                    hover_with(p.accent, 0.88)
                                } else {
                                    p.accent
                                };
                                ui.painter().rect_filled(
                                    chev_rect,
                                    CornerRadius { nw: 0, sw: 0, ne: 17, se: 17 },
                                    chev_fill,
                                );
                                icons::draw(
                                    ui.painter(),
                                    Icon::ChevronDown,
                                    chev_rect.center(),
                                    14.0,
                                    p.on_accent,
                                );
                                if !comp.sending {
                                    let chev = chev
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text("More send options");
                                    egui::Popup::menu(&chev).show(|ui| {
                                        if ui.button("Send now").clicked() {
                                            send_requested = true;
                                            ui.close();
                                        }
                                        if ui.button("Schedule send…").clicked() {
                                            comp.schedule_mode = true;
                                            ui.close();
                                        }
                                    });
                                }
                                if comp.send_at.is_some() {
                                    ui.add_space(6.0);
                                    if footer_button(
                                        ui,
                                        p,
                                        "Undo",
                                        None,
                                        FooterBtnKind::Ghost,
                                        true,
                                        "Cancel sending",
                                    )
                                    .clicked()
                                    {
                                        comp.send_at = None;
                                        comp.sending = false;
                                    }
                                }
                                ui.add_space(8.0);
                                if footer_button(
                                    ui,
                                    p,
                                    "Schedule",
                                    Some(Icon::Clock),
                                    FooterBtnKind::Secondary,
                                    !comp.sending,
                                    "Schedule send",
                                )
                                .clicked()
                                {
                                    comp.schedule_mode = !comp.schedule_mode;
                                }
                                footer_divider(ui, p);
                                if footer_button(
                                    ui,
                                    p,
                                    "Save draft",
                                    Some(Icon::Save),
                                    FooterBtnKind::Ghost,
                                    !comp.sending,
                                    "Save draft (Ctrl+S)",
                                )
                                .clicked()
                                {
                                    save_requested = true;
                                }
                                if !compact {
                                    ui.add_space(6.0);
                                    if status_line == "Saved" {
                                        let (check_rect, _) = ui.allocate_exact_size(
                                            Vec2::new(16.0, 16.0),
                                            Sense::hover(),
                                        );
                                        icons::draw(
                                            ui.painter(),
                                            Icon::Check,
                                            check_rect.center(),
                                            14.0,
                                            p.text_faint,
                                        );
                                    }
                                    ui.label(
                                        RichText::new(status_line)
                                            .size(11.5)
                                            .color(p.text_faint),
                                    );
                                }
                                footer_divider(ui, p);
                                if footer_button(
                                    ui,
                                    p,
                                    "Discard",
                                    Some(Icon::Trash),
                                    FooterBtnKind::Ghost,
                                    !comp.sending,
                                    "Discard draft",
                                )
                                .clicked()
                                {
                                    if comp.has_content() {
                                        comp.confirm_discard = true;
                                    } else {
                                        discard_requested = true;
                                    }
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add_space(pad_x - 4.0);
                                    if icon_tool_button(
                                        ui,
                                        p,
                                        Icon::Attach,
                                        false,
                                        true,
                                        "Attach files",
                                    )
                                    .clicked()
                                    {
                                        if !comp.sending {
                                            comp.show_attach = true;
                                        }
                                    }
                                });
                            },
                        );
                    });
                });
        });

        // Keyboard shortcuts: Esc saves and closes, Ctrl+Enter sends, Ctrl+S saves a draft.
        if !comp.confirm_discard && comp.attachment_warning.is_none() {
            if !egui::Popup::is_any_open(&ctx)
                && ctx.input(|i| i.key_pressed(egui::Key::Escape))
            {
                if comp.link_prompt.is_some() {
                    comp.link_prompt = None;
                    ctx.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                    });
                } else if !comp.sending {
                    open = false;
                }
            }
            if comp.link_prompt.is_none()
                && !comp.sending
                && ctx.input(|i| {
                    i.modifiers.command && i.key_pressed(egui::Key::Enter)
                })
            {
                send_requested = true;
            }
            if !comp.sending
                && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S))
            {
                save_requested = true;
                ctx.input_mut(|i| {
                    i.consume_key(egui::Modifiers::COMMAND, egui::Key::S);
                });
            }
        }

        // Attachments: picker and drag-and-drop.
        if comp.show_attach {
            comp.show_attach = false;
            if let Some(files) = rfd::FileDialog::new().pick_files() {
                compose_add_attachments(&mut comp, files);
            }
        }
        #[cfg(target_os = "linux")]
        compose_add_attachments(&mut comp, crate::wl_dnd::take_dropped());
        let dropped: Vec<String> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_string_lossy().to_string())
                .collect()
        });
        if !dropped.is_empty() {
            compose_add_attachments(&mut comp, dropped.into_iter().map(std::path::PathBuf::from).collect());
        }

        if clipboard_busy && (send_requested || schedule_requested) {
            send_requested = false;
            schedule_requested = false;
            comp.attachment_note = Some("Still pasting, try again in a moment".into());
        }

        // Autosave every 8 seconds when the draft changed.
        let snapshot = comp.snapshot();
        if snapshot != comp.saved_snapshot
            && comp.last_autosave.elapsed() >= Duration::from_secs(8)
            && !comp.sending
            && !send_requested
        {
            comp.last_autosave = Instant::now();
            comp.saving_draft = true;
            comp.pending_save_snapshot = Some(snapshot.clone());
            self.send(Command::SaveDraft {
                request: comp.request,
                account_id: comp.account_id.clone(),
                draft: outgoing_from_ui(&comp.draft, &comp.spans),
            });
        }

        if save_requested && !comp.sending {
            comp.last_autosave = Instant::now();
            comp.saving_draft = true;
            comp.manual_save = true;
            comp.pending_save_snapshot = Some(comp.snapshot());
            self.send(Command::SaveDraft {
                request: comp.request,
                account_id: comp.account_id.clone(),
                draft: outgoing_from_ui(&comp.draft, &comp.spans),
            });
            self.toast("Saving draft…", false);
        }

        if send_requested && !comp.sending {
            let mut problem: Option<String> = None;
            for field in [RecipientField::To, RecipientField::Cc, RecipientField::Bcc] {
                let raw = comp.input(field).trim().to_string();
                if !raw.is_empty() {
                    if compose::valid_email(&raw) {
                        comp.add_recipient(field, &raw);
                        comp.set_input(field, String::new());
                    } else {
                        problem = Some(format!(
                            "Check the {} address: {}",
                            field.label(),
                            raw
                        ));
                        comp.recipient_error = Some((field, problem.clone().unwrap()));
                    }
                }
            }
            if comp.draft.to.trim().is_empty() && problem.is_none() {
                problem = Some("Add at least one recipient".into());
                comp.recipient_error = Some((RecipientField::To, problem.clone().unwrap()));
            }
            if problem.is_none() {
                for field in [RecipientField::To, RecipientField::Cc, RecipientField::Bcc] {
                    for item in split_recipients(comp.recipients(field)) {
                        if !compose::valid_email(item) {
                            problem = Some(format!(
                                "Check the {} address: {}",
                                field.label(),
                                item
                            ));
                            comp.recipient_error =
                                Some((field, problem.clone().unwrap()));
                            break;
                        }
                    }
                    if problem.is_some() {
                        break;
                    }
                }
            }
            if problem.is_none() {
                let mut total: u64 = 0;
                for path in &comp.draft.attachments {
                    if let Err(msg) = compose_validate_attachment(path) {
                        problem = Some(msg);
                        comp.attachment_note = problem.clone();
                        break;
                    }
                    if let Ok(meta) = std::fs::metadata(path) {
                        total += meta.len();
                    }
                }
                if problem.is_none() && total > GMAIL_MAX_MESSAGE_BYTES {
                    problem = Some(format!(
                        "Attachments are {} in total. Gmail allows 25 MB per message.",
                        format_file_size(total)
                    ));
                    comp.attachment_note = problem.clone();
                }
            }
            if let Some(msg) = problem {
                self.toast(msg, true);
            } else {
                comp.sending = true;
                comp.saving_draft = false;
                comp.attachment_note = None;
                comp.send_at = Some(std::time::Instant::now() + Duration::from_secs(5));
            }
        }

        if schedule_requested && !comp.sending {
            let minutes: u64 = comp.schedule_minutes.trim().parse().unwrap_or(60).max(1);
            let req = self.next_request;
            self.next_request += 1;
            let draft = outgoing_from_ui(&comp.draft, &comp.spans);
            self.scheduled.push(ScheduledSend {
                due: std::time::Instant::now() + std::time::Duration::from_secs(minutes * 60),
                account_id: comp.account_id.clone(),
                draft,
                request: req,
            });
            self.toast(format!("Scheduled in {minutes} minutes"), false);
            open = false;
        }

        // Attachment size warning modal.
        if let Some(warning) = comp.attachment_warning.clone() {
            let modal = egui::Modal::new(egui::Id::unique("compose_attachment_warning")).show(
                &ctx,
                |ui| {
                    ui.set_width(400.0);
                    ui.label(
                        RichText::new("Attachment exceeds Gmail's size limit")
                            .size(17.0)
                            .strong()
                            .color(p.text),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Gmail allows up to 25 MB of attachments in total per message. These files were not added:")
                            .size(13.0)
                            .color(p.text_dim),
                    );
                    ui.add_space(8.0);
                    ui.label(RichText::new(warning).size(13.0).color(p.text));
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let ok = egui::Button::new(
                                RichText::new("OK").strong().color(p.on_accent),
                            )
                            .fill(p.accent)
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(88.0, 34.0));
                            ui.add(ok)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                        })
                        .inner
                    })
                    .inner
                },
            );
            if modal.inner || modal.should_close() {
                comp.attachment_warning = None;
            }
        }

        // Discard confirmation modal.
        if comp.confirm_discard {
            let modal = egui::Modal::new(egui::Id::unique("compose_discard_modal")).show(
                &ctx,
                |ui| {
                    ui.set_width(360.0);
                    ui.label(
                        RichText::new("Discard draft?")
                            .size(17.0)
                            .strong()
                            .color(p.text),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Your message and attachments will be deleted. This cannot be undone.",
                        )
                        .size(13.0)
                        .color(p.text_dim),
                    );
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let discard = egui::Button::new(
                                RichText::new("Discard").strong().color(p.on_accent),
                            )
                            .fill(p.danger)
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(88.0, 34.0));
                            let d = ui
                                .add(discard)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked();
                            let cancel = egui::Button::new(
                                RichText::new("Cancel").color(p.text),
                            )
                            .fill(p.surface_alt)
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(84.0, 34.0));
                            let c = ui
                                .add(cancel)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked();
                            (d, c)
                        })
                        .inner
                    })
                    .inner
                },
            );
            let (discard_clicked, cancel_clicked) = modal.inner;
            if discard_clicked {
                comp.confirm_discard = false;
                discard_requested = true;
            } else if cancel_clicked || modal.should_close() {
                comp.confirm_discard = false;
            }
        }

        if discard_requested && !comp.sending {
            if let Some(id) = comp.draft.editing_draft_id.clone() {
                self.send(Command::DeleteDraft {
                    account_id: comp.account_id.clone(),
                    draft_id: id,
                });
            }
            self.toast("Draft discarded", false);
            self.compose = None;
        } else if comp.sending {
            self.compose = Some(comp);
        } else if !open {
            if comp.has_content() {
                let snap = comp.snapshot();
                if snap != comp.saved_snapshot {
                    comp.saving_draft = true;
                    comp.pending_save_snapshot = Some(snap);
                    self.send(Command::SaveDraft {
                        request: comp.request,
                        account_id: comp.account_id.clone(),
                        draft: outgoing_from_ui(&comp.draft, &comp.spans),
                    });
                }
                self.toast("Draft saved", false);
                self.compose = None;
            } else {
                if let Some(id) = comp.draft.editing_draft_id.clone() {
                    self.send(Command::DeleteDraft {
                        account_id: comp.account_id.clone(),
                        draft_id: id,
                    });
                }
                self.compose = None;
            }
        } else {
            self.compose = Some(comp);
        }
    }

    fn ui_settings_page(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.settings_open {
            return;
        }
        let mut back = false;
        ScrollArea::vertical()
            .id_salt("settings_page")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Use the full window width with small side margins, so the
                // cards do not leave large empty areas on wide windows.
                let avail_w = ui.available_width();
                let page_w = (avail_w - 48.0).min(1120.0).max(280.0);
                let side = ((avail_w - page_w) * 0.5).max(16.0);
                ui.horizontal(|ui| {
                    ui.add_space(side);
                    ui.vertical(|ui| {
                        ui.set_width(page_w);
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            if icon_button(ui, p, Icon::Back).on_hover_text("Back").clicked() {
                                back = true;
                            }
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("Settings")
                                        .font(FontId::proportional(24.0))
                                        .strong()
                                        .color(p.text),
                                );
                                ui.label(
                                    RichText::new(
                                        "Personalise LunaMail and choose how it syncs your mail.",
                                    )
                                    .size(12.5)
                                    .color(p.text_dim),
                                );
                            });
                        });
                        ui.add_space(16.0);

                        // Appearance
                        settings_card(ui, p, "Appearance", |ui| {
                            ui.label(
                                RichText::new("Theme").size(12.5).color(p.text_dim),
                            );
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                for (mode, label) in [
                                    (ThemeMode::System, "System"),
                                    (ThemeMode::Light, "Light"),
                                    (ThemeMode::Dark, "Dark"),
                                ] {
                                    let active = self.settings.theme == mode;
                                    let b = egui::Button::new(
                                        RichText::new(label).size(13.0).color(if active {
                                            p.on_accent
                                        } else {
                                            p.text_dim
                                        }),
                                    )
                                    .fill(if active { p.accent } else { p.surface_alt })
                                    .corner_radius(CornerRadius::same(18))
                                    .min_size(Vec2::new(96.0, 34.0));
                                    if ui
                                        .add(b)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        self.settings.theme = mode;
                                        self.settings.skin = None;
                                        self.settings.save();
                                        self.last_theme_key = None;
                                    }
                                }
                            });
                            ui.add_space(12.0);
                            ui.label(RichText::new("Themes").size(12.5).color(p.text_dim));
                            ui.horizontal_wrapped(|ui| {
                                for skin in theme::SKINS {
                                    let on = self.settings.skin.as_deref() == Some(skin.0);
                                    if ui.selectable_label(on, skin.0).clicked() {
                                        self.settings.skin = Some(skin.0.to_string());
                                        self.settings.save();
                                        self.last_theme_key = None;
                                    }
                                }
                            });
                            if ui.checkbox(&mut self.settings.sender_pictures, "Sender logos (sends sender domains to Google)").changed() {
                                self.settings.save();
                            }
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new("Accent colour")
                                    .size(12.5)
                                    .color(p.text_dim),
                            );
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                for color in [
                                    [103u8, 80, 164],
                                    [124, 140, 255],
                                    [167, 139, 250],
                                    [56, 130, 210],
                                    [28, 128, 96],
                                    [186, 90, 42],
                                    [190, 70, 120],
                                ] {
                                    let c = Color32::from_rgb(color[0], color[1], color[2]);
                                    let (rect, resp) =
                                        ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                                    let selected = self.settings.accent == color;
                                    ui.painter().circle_filled(rect.center(), 11.0, c);
                                    if selected {
                                        ui.painter().circle_stroke(
                                            rect.center(),
                                            14.0,
                                            Stroke::new(2.0, p.accent),
                                        );
                                    }
                                    if resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        self.settings.accent = color;
                                        self.settings.skin = None;
                                        self.settings.save();
                                        self.last_theme_key = None;
                                    }
                                }
                            });
                        });
                        ui.add_space(14.0);

                        // Reading
                        settings_card(ui, p, "Reading", |ui| {
                            if ui
                                .checkbox(
                                    &mut self.settings.show_snippets,
                                    "Show message previews in the list",
                                )
                                .changed()
                            {
                                self.settings.save();
                                self.needs_refresh = true;
                            }
                            if ui
                                .checkbox(&mut self.settings.glass, "Translucent panels")
                                .changed()
                            {
                                self.settings.save();
                            }
                            if ui
                                .checkbox(&mut self.settings.reading_pane, "Show the reading pane on wide windows")
                                .changed()
                            {
                                self.settings.save();
                            }
                        });
                        ui.add_space(14.0);

                        // Scrolling
                        settings_card(ui, p, "Scrolling", |ui| {
                            let slider_w = (ui.available_width() - 96.0).max(160.0);
                            ui.label(RichText::new("Mouse wheel speed").size(12.5).color(p.text_dim));
                            ui.horizontal(|ui| {
                                if ui
                                    .add_sized(
                                        [slider_w, 24.0],
                                        egui::Slider::new(
                                            &mut self.settings.wheel_scroll_speed,
                                            WHEEL_SCROLL_RANGE,
                                        )
                                        .logarithmic(true)
                                        .suffix(" px"),
                                    )
                                    .changed()
                                {
                                    self.settings.wheel_scroll_speed = self
                                        .settings
                                        .wheel_scroll_speed
                                        .clamp(*WHEEL_SCROLL_RANGE.start(), *WHEEL_SCROLL_RANGE.end());
                                    self.settings.save();
                                }
                                if ui
                                    .add(
                                        egui::Button::new("Reset").frame(false),
                                    )
                                    .clicked()
                                {
                                    self.settings.wheel_scroll_speed = DEFAULT_WHEEL_SCROLL_SPEED;
                                    self.settings.save();
                                }
                            });
                            ui.add_space(8.0);
                            ui.label(RichText::new("Trackpad speed").size(12.5).color(p.text_dim));
                            ui.horizontal(|ui| {
                                if ui
                                    .add_sized(
                                        [slider_w, 24.0],
                                        egui::Slider::new(
                                            &mut self.settings.trackpad_scroll_speed,
                                            TRACKPAD_SCROLL_RANGE,
                                        )
                                        .logarithmic(true)
                                        .suffix("x"),
                                    )
                                    .changed()
                                {
                                    self.settings.trackpad_scroll_speed = self
                                        .settings
                                        .trackpad_scroll_speed
                                        .clamp(*TRACKPAD_SCROLL_RANGE.start(), *TRACKPAD_SCROLL_RANGE.end());
                                    self.settings.save();
                                }
                                if ui
                                    .add(
                                        egui::Button::new("Reset").frame(false),
                                    )
                                    .clicked()
                                {
                                    self.settings.trackpad_scroll_speed =
                                        DEFAULT_TRACKPAD_SCROLL_SPEED;
                                    self.settings.save();
                                }
                            });
                        });
                        ui.add_space(14.0);

                        // Advanced behaviour
                        settings_card(ui, p, "Advanced", |ui| {
                            if ui.checkbox(&mut self.settings.start_minimized, "Start minimized to the system tray").changed() {
                                self.settings.save();
                            }
                            let mut collapsed = self.sidebar_collapsed;
                            if ui.checkbox(&mut collapsed, "Start with the sidebar collapsed").changed() {
                                self.sidebar_collapsed = collapsed;
                                self.settings.sidebar_collapsed = collapsed;
                                self.settings.save();
                            }
                            ui.label(RichText::new("Use the sync interval under Mail & notifications to balance freshness and network usage.").size(11.5).color(p.text_faint));
                        });
                        ui.add_space(14.0);

                        #[cfg(target_os = "linux")]
                        {
                            let mut pick = None;
                            settings_card(ui, p, "Desktop widgets", |ui| {
                                ui.label(RichText::new("Unread count shown in widgets").size(12.5).color(p.text_dim));
                                let mut choice = self.settings.widget_unread_account.clone()
                                    .filter(|id| self.accounts.iter().any(|a| &a.id == id));
                                let before = choice.clone();
                                ui.radio_value(&mut choice, None, "All accounts");
                                for account in &self.accounts {
                                    ui.radio_value(&mut choice, Some(account.id.clone()), account.email.as_str());
                                }
                                if choice != before {
                                    self.settings.widget_unread_account = choice;
                                    self.settings.save();
                                }
                                ui.add_space(10.0);
                                ui.label(RichText::new("After updating LunaMail, install your widget again to get the new version.").size(11.5).color(p.text_faint));
                                for (id, name, next) in [
                                    ("dms", "DMS bar and desktop widgets", "In DMS Settings, scan for plugins, enable both, then add them"),
                                    ("gnome", "GNOME top bar extension", "Log out and in, then enable LunaMail in Extensions"),
                                    ("plasma", "Plasma widget", "Add LunaMail from Add Widgets"),
                                ] {
                                    if ui.button(format!("Install {name}")).clicked() {
                                        pick = Some((id, next));
                                    }
                                }
                            });
                            if let Some((id, next)) = pick {
                                match crate::widget::install(id) {
                                    Ok(()) => self.toast(format!("Installed. {next}."), false),
                                    Err(e) => self.toast(format!("Install failed: {e}"), true),
                                }
                            }
                            ui.add_space(14.0);
                        }

                        // Mail & notifications
                        settings_card(ui, p, "Mail & notifications", |ui| {
                            if ui.button("Send test notification").clicked() {
                                match notify::test() {
                                    Ok(()) => self.toast("Test notification sent".to_string(), false),
                                    Err(e) => self.toast(format!("Notification failed: {e}"), true),
                                }
                            }
                            if ui
                                .checkbox(
                                    &mut self.settings.notifications,
                                    "Desktop notifications for new mail",
                                )
                                .changed()
                            {
                                self.settings.save();
                            }
                            if ui
                                .checkbox(
                                    &mut self.settings.close_to_tray,
                                    "Minimize to the system tray when closing",
                                )
                                .changed()
                            {
                                self.settings.save();
                            }
                            if ui
                                .checkbox(
                                    &mut self.settings.hide_tray,
                                    "Hide the system tray icon",
                                )
                                .changed()
                            {
                                self.settings.save();
                                self.apply_tray_visibility(!self.settings.hide_tray);
                            }
                            let autostart_changed = ui
                                .checkbox(
                                    &mut self.settings.autostart,
                                    "Start LunaMail when I sign in",
                                )
                                .changed();
                            if autostart_changed {
                                let res = crate::autostart::set_enabled(self.settings.autostart);
                                if !res.ok {
                                    self.settings.autostart = !self.settings.autostart;
                                    self.toast(res.message, true);
                                } else {
                                    self.toast(res.message, false);
                                }
                                self.settings.save();
                            }
                            ui.add_space(4.0);
                            let mut interval = self.settings.sync_interval_secs as f32;
                            let slider_w = (ui.available_width() - 160.0).max(160.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Check mail every")
                                        .color(p.text_dim)
                                        .size(13.0),
                                );
                                if ui
                                    .add_sized(
                                        [slider_w, 24.0],
                                        egui::Slider::new(&mut interval, 15.0..=600.0)
                                            .suffix(" s")
                                            .integer(),
                                    )
                                    .changed()
                                {
                                    self.settings.sync_interval_secs = interval as u64;
                                    self.settings.save();
                                    self.send(Command::SetInterval(interval as u64));
                                }
                            });
                        });
                        ui.add_space(14.0);

                        // Storage
                        settings_card(ui, p, "Storage", |ui| {
                            let cache_bytes = crate::settings::cache_bytes();
                            let local_bytes = crate::settings::local_bytes();
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("Cache").size(12.5).color(p.text_dim));
                                ui.label(
                                    RichText::new(crate::settings::human_bytes(cache_bytes))
                                        .size(13.0)
                                        .color(p.text),
                                );
                                ui.add_space(18.0);
                                ui.label(RichText::new("Local storage").size(12.5).color(p.text_dim));
                                ui.label(
                                    RichText::new(crate::settings::human_bytes(local_bytes))
                                        .size(13.0)
                                        .color(p.text),
                                );
                            });
                            ui.label(
                                RichText::new("Cache holds cached mail. Local storage holds all app files.")
                                    .size(11.5)
                                    .color(p.text_faint),
                            );
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Keep mail in cache")
                                        .size(12.5)
                                        .color(p.text_dim),
                                );
                                let current = CACHE_DAY_OPTIONS
                                    .iter()
                                    .find(|(days, _)| *days == self.settings.cache_days)
                                    .map(|(_, label)| *label)
                                    .unwrap_or("Last 30 days");
                                egui::ComboBox::from_id_salt("cache_days")
                                    .selected_text(current)
                                    .show_ui(ui, |ui| {
                                        for (days, label) in CACHE_DAY_OPTIONS {
                                            if ui
                                                .selectable_value(
                                                    &mut self.settings.cache_days,
                                                    days,
                                                    label,
                                                )
                                                .changed()
                                            {
                                                self.settings.save();
                                                self.send(Command::SetCacheDays(days));
                                                self.needs_refresh = true;
                                            }
                                        }
                                    });
                            });
                            ui.add_space(10.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("Clear cache").clicked() {
                                    self.send(Command::ClearCache);
                                    self.threads.clear();
                                    self.labels.clear();
                                    self.selected = None;
                                    self.selected_id = None;
                                    self.images = html_view::ImageStore::new();
                                    self.thumbs = Default::default();
                                    self.avatars = crate::avatars::AvatarStore::new();
                                    self.reader_heights.clear();
                                    self.needs_refresh = true;
                                    self.storage_confirm = None;
                                }
                                if ui.button("Sign out").clicked() {
                                    self.storage_confirm = Some(StorageConfirm::SignOut);
                                }
                                if ui.button("Remove app data and config").clicked() {
                                    self.storage_confirm = Some(StorageConfirm::RemoveAppData);
                                }
                            });
                            if let Some(action) = self.storage_confirm {
                                ui.add_space(8.0);
                                let (question, confirm_label) = match action {
                                    StorageConfirm::SignOut => (
                                        "Sign out of all accounts? Google access will be revoked.",
                                        "Sign out",
                                    ),
                                    StorageConfirm::RemoveAppData => (
                                        "Remove all app data and config? This deletes cached mail, accounts and settings.",
                                        "Remove",
                                    ),
                                };
                                ui.label(RichText::new(question).size(12.5).color(p.text_dim));
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(confirm_label).color(p.danger),
                                            )
                                            .fill(p.surface_alt),
                                        )
                                        .clicked()
                                    {
                                        match action {
                                            StorageConfirm::SignOut => {
                                                for acc in &self.accounts {
                                                    self.send(Command::RemoveAccount {
                                                        account_id: acc.id.clone(),
                                                    });
                                                }
                                                self.selected = None;
                                                self.selected_id = None;
                                                self.needs_refresh = true;
                                                self.toast("Signing out of all accounts…".to_string(), false);
                                            }
                                            StorageConfirm::RemoveAppData => {
                                                if self.settings.autostart {
                                                    let _ = crate::autostart::set_enabled(false);
                                                }
                                                self.send(Command::RemoveAppData);
                                                self.storage_confirm = None;
                                                self.toast("Removing app data…".to_string(), false);
                                            }
                                        }
                                        self.storage_confirm = None;
                                    }
                                    if ui.button("Cancel").clicked() {
                                        self.storage_confirm = None;
                                    }
                                });
                            }
                        });
                        ui.add_space(14.0);

                        // Accounts
                        settings_card(ui, p, "Accounts", |ui| {
                            let accounts = self.accounts.clone();
                            let mut remove: Option<Account> = None;
                            for acc in &accounts {
                                ui.horizontal(|ui| {
                                    let (r, _) =
                                        ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                                    let col = theme::avatar_color(&acc.email, p.dark);
                                    ui.painter().circle_filled(r.center(), 12.0, col);
                                    ui.painter().text(
                                        r.center(),
                                        Align2::CENTER_CENTER,
                                        acc.email
                                            .chars()
                                            .next()
                                            .unwrap_or('?')
                                            .to_uppercase()
                                            .to_string(),
                                        FontId::proportional(11.0),
                                        Color32::WHITE,
                                    );
                                    ui.label(
                                        RichText::new(&acc.email)
                                            .size(13.0)
                                            .color(p.text),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("Sign out")
                                                        .size(12.5)
                                                        .color(p.danger),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .frame(false),
                                            )
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            remove = Some(acc.clone());
                                        }
                                    });
                                });
                                ui.add_space(2.0);
                            }
                            if let Some(acc) = remove {
                                self.send(Command::RemoveAccount {
                                    account_id: acc.id.clone(),
                                });
                                self.toast(
                                    format!(
                                        "Removing {} — its Google access is revoked",
                                        acc.email
                                    ),
                                    false,
                                );
                            }
                            ui.add_space(6.0);
                            let add = egui::Button::new(
                                RichText::new("+  Add Google account")
                                    .size(13.0)
                                    .color(p.accent),
                            )
                            .fill(p.accent_soft)
                            .corner_radius(CornerRadius::same(18))
                            .min_size(Vec2::new(0.0, 34.0));
                            if ui
                                .add(add)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.settings_open = false;
                                self.start_sign_in(None);
                            }
                        });
                        ui.add_space(18.0);
                        ui.label(
                            RichText::new(format!(
                                "LunaMail {} · Gmail API only · GPL-3.0",
                                env!("CARGO_PKG_VERSION")
                            ))
                            .size(11.5)
                            .color(p.text_faint),
                        );
                        ui.add_space(24.0);
                    });
                });
            });
        if back {
            self.settings_open = false;
        }
    }

    fn ui_toasts(&mut self, ctx: &Context, p: &Palette) {
        let now = Instant::now();
        self.toasts
            .retain(|t| now.duration_since(t.born) < Duration::from_secs(5));
        let count = self.toasts.len();
        for (i, toast) in self.toasts.iter().enumerate() {
            let age = now.duration_since(toast.born).as_secs_f32();
            let alpha = if age < 0.2 {
                age / 0.2
            } else if age > 4.4 {
                ((5.0 - age) / 0.6).max(0.0)
            } else {
                1.0
            };
            let y = -(76.0 + (count - 1 - i) as f32 * 56.0);
            egui::Area::new(egui::Id::unique(("toast", i)))
                .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, y))
                .order(egui::Order::Foreground)
                .interactable(false)
                .show(ctx, |ui| {
                    let dot = if toast.error { p.danger } else { p.success };
                    Frame::new()
                        .fill(with_alpha(p.surface_alt, (alpha * 250.0) as u8))
                        .stroke(Stroke::new(1.0, with_alpha(p.border, (alpha * 255.0) as u8)))
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(Margin::symmetric(16, 12))
                        .shadow(p.shadow)
                        .show(ui, |ui| {
                            ui.set_max_width(430.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("●")
                                        .size(9.0)
                                        .color(with_alpha(dot, (alpha * 255.0) as u8)),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&toast.text)
                                            .size(13.0)
                                            .color(with_alpha(p.text, (alpha * 255.0) as u8)),
                                    )
                                    .wrap(),
                                );
                            });
                        });
                });
        }
    }
}

// ----------------------------------------------------------------------
// Small widget helpers
// ----------------------------------------------------------------------

const EMOJI_GROUPS: &[(&str, &[&str])] = &[
    (
        "Smileys",
        &[
            "😀", "😃", "😄", "😁", "😆", "😅", "😂", "🙂", "🙃", "😉", "😊", "😍",
            "😘", "😜", "🤔", "🤩", "😎", "😢", "😭", "😡", "😴", "🤯", "🥳", "😇",
        ],
    ),
    (
        "Gestures",
        &[
            "👍", "👎", "👏", "🙌", "🙏", "🤝", "👌", "✌️", "🤞", "💪", "👋", "🫶",
        ],
    ),
    (
        "Symbols",
        &[
            "❤️", "🎉", "✅", "⭐", "🔥", "💡", "📌", "📎", "📅", "⏰", "🔔", "💬",
            "⚠️", "❌", "➡️", "🎯",
        ],
    ),
];

fn text_button(label: &str, p: &Palette, primary: bool) -> egui::Button<'static> {
    let color = if primary { p.accent } else { p.text_dim };
    egui::Button::new(RichText::new(label.to_string()).size(12.5).color(color))
        .fill(Color32::TRANSPARENT)
        .frame(false)
        .min_size(Vec2::new(0.0, 26.0))
}

/// Paints the shared hover/active background for composer controls.
fn tool_bg(
    ui: &mut Ui,
    p: &Palette,
    rect: egui::Rect,
    resp: &egui::Response,
    active: bool,
    enabled: bool,
) -> Color32 {
    let fill = if active {
        p.accent_soft
    } else if enabled && resp.hovered() {
        p.hover
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
    }
    if active {
        p.accent
    } else if !enabled {
        p.text_faint
    } else {
        p.text_dim
    }
}

fn fmt_button(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    strong: bool,
    italic: bool,
    underline: bool,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    let color = tool_bg(ui, p, rect, &resp, active, true);
    let mut rt = RichText::new(label).size(14.5).color(color);
    if strong {
        rt = rt.strong();
    }
    if italic {
        rt = rt.italics();
    }
    if underline {
        rt = rt.underline();
    }
    let galley = egui::WidgetText::from(rt).into_galley(
        ui,
        None,
        0.0,
        FontId::proportional(14.5),
    );
    ui.painter().galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        color,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn icon_tool_button(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    active: bool,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), sense);
    let color = tool_bg(ui, p, rect, &resp, active, enabled);
    icons::draw(ui.painter(), icon, rect.center(), 17.0, color);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tooltip)
    } else {
        resp.on_hover_text(tooltip)
    }
}

fn footer_divider(ui: &mut Ui, p: &Palette) {
    ui.add_space(6.0);
    let (line, _) = ui.allocate_exact_size(Vec2::new(1.0, 20.0), Sense::hover());
    ui.painter().rect_filled(line, 0.0, p.border);
    ui.add_space(6.0);
}

#[derive(Clone, Copy, PartialEq)]
enum FooterBtnKind {
    Primary,
    /// Left half of the Send split button.
    SplitSend,
    Secondary,
    Ghost,
}

fn footer_button(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    icon: Option<Icon>,
    kind: FooterBtnKind,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    let font = FontId::proportional(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.text);
    let text_w = galley.size().x;
    let icon_w = if icon.is_some() { 20.0 } else { 0.0 };
    let pad = match kind {
        FooterBtnKind::Ghost => 10.0,
        _ => 14.0,
    };
    let w = (text_w + icon_w + pad * 2.0).max(34.0);
    let h = 34.0;
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), sense);
    let hovered = enabled && resp.hovered();
    let (fill, text_color) = match kind {
        FooterBtnKind::Primary | FooterBtnKind::SplitSend => (
            if !enabled {
                with_alpha(p.accent, 110)
            } else if hovered {
                hover_with(p.accent, 0.88)
            } else {
                p.accent
            },
            p.on_accent,
        ),
        FooterBtnKind::Secondary => (
            if hovered { p.hover } else { p.surface },
            if enabled { p.text } else { p.text_faint },
        ),
        FooterBtnKind::Ghost => (
            if hovered { p.hover } else { Color32::TRANSPARENT },
            if enabled { p.text_dim } else { p.text_faint },
        ),
    };
    let radius = match kind {
        FooterBtnKind::Ghost => CornerRadius::same(8),
        FooterBtnKind::SplitSend => CornerRadius { nw: 17, sw: 17, ne: 0, se: 0 },
        _ => CornerRadius::same(17),
    };
    let painter = ui.painter();
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, radius, fill);
    }
    if kind == FooterBtnKind::Secondary {
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, p.border),
            egui::StrokeKind::Inside,
        );
    }
    let content_w = text_w + icon_w;
    let x0 = rect.center().x - content_w * 0.5;
    if let Some(icon) = icon {
        icons::draw(
            painter,
            icon,
            Pos2::new(x0 + 7.0, rect.center().y),
            16.0,
            text_color,
        );
    }
    let color = match kind {
        FooterBtnKind::Primary | FooterBtnKind::SplitSend => text_color,
        _ => text_color,
    };
    painter.text(
        Pos2::new(x0 + icon_w + text_w * 0.5 - 1.0, rect.center().y),
        Align2::CENTER_CENTER,
        label,
        font,
        color,
    );
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tooltip)
    } else {
        resp.on_hover_text(tooltip)
    }
}

fn compose_suggestions(comp: &ComposeState, field: RecipientField) -> Vec<(String, String)> {
    let query = comp.input(field).trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let existing: Vec<String> = split_recipients(comp.recipients(field))
        .into_iter()
        .map(|s| compose::email_address(s).to_ascii_lowercase())
        .collect();
    comp.contacts
        .iter()
        .filter(|(name, email)| {
            let e = email.to_ascii_lowercase();
            !existing.contains(&e)
                && (e.contains(&query) || name.to_ascii_lowercase().contains(&query))
        })
        .take(6)
        .cloned()
        .collect()
}

fn commit_typed_recipient(comp: &mut ComposeState, field: RecipientField) {
    let raw = comp.input(field).trim().to_string();
    if raw.is_empty() {
        return;
    }
    if compose::valid_email(&raw) {
        comp.add_recipient(field, &raw);
        comp.clear_input(field);
        comp.recipient_error = None;
        comp.suggest_field = None;
        comp.suggestion_index = 0;
    } else {
        comp.recipient_error = Some((
            field,
            format!("“{raw}” is not a valid email address"),
        ));
    }
}

/// Splits pasted recipient text into single addresses and adds each valid one
/// as a chip. Invalid leftovers stay in the input so the user can fix them.
fn paste_recipients(comp: &mut ComposeState, field: RecipientField, text: &str) {
    let mut parts: Vec<String> = Vec::new();
    for chunk in text.split(|c: char| c == ',' || c == ';' || c == '\n' || c == '\r') {
        let chunk = chunk.trim();
        if chunk.is_empty() {
            continue;
        }
        // A pasted list may use spaces instead of commas.
        let words: Vec<&str> = chunk.split_whitespace().collect();
        if !chunk.contains('<') && words.len() > 1 && words.iter().all(|w| compose::valid_email(w)) {
            parts.extend(words.iter().map(|w| w.to_string()));
        } else {
            parts.push(chunk.to_string());
        }
    }
    let mut invalid: Option<String> = None;
    let before = split_recipients(comp.recipients(field)).len();
    for part in parts {
        if compose::valid_email(&part) {
            comp.add_recipient(field, &part);
        } else {
            invalid = Some(part);
        }
    }
    let added = split_recipients(comp.recipients(field)).len().saturating_sub(before);
    if let Some(bad) = invalid {
        let existing = comp.input(field).trim().to_string();
        let combined = if existing.is_empty() {
            bad
        } else {
            format!("{existing}, {bad}")
        };
        comp.set_input(field, combined.clone());
        comp.recipient_error = Some((field, format!("“{combined}” is not a valid email address")));
        comp.set_paste_status(format!("Pasted {added} address{}; check the invalid one", if added == 1 { "" } else { "es" }));
    } else {
        comp.recipient_error = None;
        comp.set_paste_status(if added == 1 {
            "1 address pasted".to_string()
        } else {
            format!("{added} addresses pasted")
        });
    }
    comp.suggest_field = Some(field);
    comp.suggestion_index = 0;
}

/// Commits complete addresses separated by commas or semicolons while typing.
fn split_completed_recipients(comp: &mut ComposeState, field: RecipientField) {
    let raw = comp.input(field).to_string();
    let Some(last_sep) = raw.rfind([',', ';']) else {
        return;
    };
    let (complete, rest) = raw.split_at(last_sep + 1);
    let rest = rest.trim_start().to_string();
    let mut invalid: Option<String> = None;
    for token in complete.split([',', ';']) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        if compose::valid_email(token) {
            comp.add_recipient(field, token);
        } else {
            invalid = Some(token.to_string());
        }
    }
    if let Some(bad) = invalid {
        comp.recipient_error = Some((field, format!("“{bad}” is not a valid email address")));
        let combined = if rest.is_empty() {
            bad
        } else {
            format!("{bad}, {rest}")
        };
        comp.set_input(field, combined);
    } else {
        comp.set_input(field, rest);
        comp.recipient_error = None;
    }
}

fn recipient_row(
    ui: &mut Ui,
    p: &Palette,
    comp: &mut ComposeState,
    avatars: &mut crate::avatars::AvatarStore,
    accounts: &[Account],
    remote_pictures: bool,
    field: RecipientField,
    pad_x: f32,
    _compact: bool,
) {
    let pad = pad_x;
    let input_id = egui::Id::unique(field.id());
    let chips: Vec<String> = split_recipients(comp.recipients(field))
        .into_iter()
        .map(|s| s.to_string())
        .collect();
    // Label column | bordered input (chips below) | trailing action.
    const LABEL_W: f32 = 64.0;
    const TRAIL_W: f32 = 44.0;
    const BOX_H: f32 = 34.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(pad);
        let row_focused = ui.memory(|m| m.has_focus(input_id));
        field_label(ui, field.label(), if row_focused { p.accent } else { p.text_dim }, LABEL_W, BOX_H);
        let col_w = (ui.available_width() - pad - TRAIL_W).max(120.0);
        ui.allocate_ui_with_layout(
            Vec2::new(col_w, 0.0),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_width(col_w);
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                let mut remove_chip: Option<usize> = None;
                let mut pick: Option<(String, String)> = None;
                let mut submit_typed = false;
                let has_focus = ui.memory(|m| m.has_focus(input_id));
                // Pasted address lists become chips at once. Backspace on an
                // empty field removes the last chip.
                if has_focus {
                    let pasted: Vec<String> = ui.input_mut(|i| {
                        let mut out = Vec::new();
                        i.events.retain(|e| {
                            if let egui::Event::Paste(text) = e {
                                out.push(text.clone());
                                false
                            } else {
                                true
                            }
                        });
                        out
                    });
                    for text in pasted {
                        paste_recipients(comp, field, &text);
                    }
                    if comp.input(field).is_empty()
                        && !chips.is_empty()
                        && ui.input_mut(|i| {
                            i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)
                        })
                    {
                        remove_chip = Some(chips.len() - 1);
                    }
                }
                let suggestions_before = if comp.suggest_field == Some(field) {
                    compose_suggestions(comp, field)
                } else {
                    Vec::new()
                };
                if comp.suggest_field == Some(field) && !suggestions_before.is_empty() {
                    let count = suggestions_before.len();
                    comp.suggestion_index = comp.suggestion_index.min(count - 1);
                    if ui.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
                    }) {
                        comp.suggestion_index = (comp.suggestion_index + 1) % count;
                    }
                    if ui.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
                    }) {
                        comp.suggestion_index = if comp.suggestion_index == 0 {
                            count - 1
                        } else {
                            comp.suggestion_index - 1
                        };
                    }
                    let enter = ui.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                    });
                    let tab = ui.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
                    });
                    if enter || tab {
                        pick = Some(suggestions_before[comp.suggestion_index].clone());
                    }
                    if ui.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    }) {
                        comp.suggest_field = None;
                    }
                }

                if has_focus && suggestions_before.is_empty() {
                    if ui.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                    }) {
                        submit_typed = true;
                    }
                }

                let links_inline = field == RecipientField::To && chips.is_empty();
                let (box_rect, _) =
                    ui.allocate_exact_size(Vec2::new(col_w, BOX_H), Sense::hover());
                ui.painter().rect_stroke(
                    box_rect,
                    CornerRadius::same(10),
                    Stroke::new(1.0, if row_focused { p.accent } else { p.border }),
                    egui::StrokeKind::Inside,
                );
                let mut input_rect = box_rect.shrink2(Vec2::new(10.0, 2.0));
                if links_inline {
                    let links_rect = egui::Rect::from_min_max(
                        Pos2::new(box_rect.right() - 96.0, box_rect.top()),
                        box_rect.max,
                    );
                    input_rect.max.x = links_rect.left();
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(links_rect)
                            .layout(Layout::right_to_left(Align::Center)),
                        |ui| {
                            ui.add_space(6.0);
                            cc_bcc_links(ui, p, comp);
                        },
                    );
                }
                let hint = if field == RecipientField::To { "Recipients" } else { "" };
                let resp = ui.put(
                    input_rect,
                    TextEdit::singleline(comp.input_mut(field))
                        .id(input_id)
                        .hint_text(RichText::new(hint).color(p.text_faint))
                        .frame(Frame::new())
                        .desired_width(input_rect.width())
                        .align(egui::Align2::LEFT_CENTER)
                        .font(FontId::proportional(14.5))
                        .margin(Margin::symmetric(2, 0)),
                );
                    if resp.has_focus() {
                        comp.suggest_field = Some(field);
                        if let Some((f, _)) = &comp.recipient_error {
                            if *f == field {
                                comp.recipient_error = None;
                            }
                        }
                    }
                    if resp.changed() {
                        comp.suggestion_index = 0;
                        split_completed_recipients(comp, field);
                    }
                    let enter_commit = resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let tab_commit = resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Tab));
                    if enter_commit || tab_commit {
                        submit_typed = true;
                    }
                    if let Some((name, email)) = pick.take() {
                        let entry = if name.trim().is_empty() {
                            email.clone()
                        } else {
                            format!("{} <{}>", name.trim(), email)
                        };
                        comp.add_recipient(field, &entry);
                        comp.clear_input(field);
                        comp.recipient_error = None;
                        comp.suggest_field = None;
                        comp.suggestion_index = 0;
                        submit_typed = false;
                    }
                    if submit_typed {
                        commit_typed_recipient(comp, field);
                    }

                    // Autocomplete suggestions, anchored to the input.
                    let suggestions = if comp.suggest_field == Some(field) {
                        compose_suggestions(comp, field)
                    } else {
                        Vec::new()
                    };
                    let show_popup = comp.suggest_field == Some(field)
                        && !suggestions.is_empty()
                        && (has_focus || resp.has_focus() || ui.input(|i| i.pointer.any_down()));
                    if comp.suggest_field == Some(field) && !suggestions.is_empty() {
                        let sel_idx = comp.suggestion_index.min(suggestions.len() - 1);
                        let mut picked: Option<(String, String)> = None;
                        let popup = egui::Popup::from_response(&resp)
                            .open(true)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| {
                                ui.set_min_width(300.0);
                                ui.spacing_mut().item_spacing.y = 2.0;
                                for (i, (name, email)) in suggestions.iter().enumerate() {
                                    let (row_rect, row_resp) = ui.allocate_exact_size(
                                        Vec2::new(284.0, 36.0),
                                        Sense::click(),
                                    );
                                    if i == sel_idx || row_resp.hovered() {
                                        ui.painter().rect_filled(
                                            row_rect,
                                            CornerRadius::same(6),
                                            if i == sel_idx { p.hover } else { hover_with(p.hover, 0.6) },
                                        );
                                    }
                                    // Avatar for each suggestion, like Gmail.
                                    let color = theme::avatar_color(email, p.dark);
                                    let initials = initials_for(name, email);
                                    let photo = accounts
                                        .iter()
                                        .find(|a| a.email.eq_ignore_ascii_case(email))
                                        .and_then(|a| a.picture.as_deref());
                                    avatars.draw(
                                        ui.painter(),
                                        Pos2::new(row_rect.left() + 18.0, row_rect.center().y),
                                        11.0,
                                        email,
                                        photo,
                                        &initials,
                                        color,
                                        photo.is_some() || remote_pictures,
                                    );
                                    let label = if name.trim().is_empty() {
                                        email.clone()
                                    } else {
                                        format!("{name}  <{email}>")
                                    };
                                    let max_chars = ((row_rect.width() - 44.0) / 7.0) as usize;
                                    let label = if label.chars().count() > max_chars {
                                        format!("{}…", label.chars().take(max_chars.saturating_sub(1)).collect::<String>())
                                    } else {
                                        label
                                    };
                                    ui.painter().text(
                                        Pos2::new(row_rect.left() + 36.0, row_rect.center().y),
                                        Align2::LEFT_CENTER,
                                        label,
                                        FontId::proportional(13.0),
                                        p.text,
                                    );
                                    if row_resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        picked = Some((name.clone(), email.clone()));
                                        ui.close();
                                    }
                                }
                            });
                        if let Some((name, email)) = picked {
                            let entry = if name.trim().is_empty() {
                                email.clone()
                            } else {
                                format!("{} <{}>", name.trim(), email)
                            };
                            comp.add_recipient(field, &entry);
                            comp.clear_input(field);
                            comp.recipient_error = None;
                            comp.suggest_field = None;
                            comp.suggestion_index = 0;
                        } else if resp.clicked_elsewhere() {
                            let ptr = ui
                                .input(|i| i.pointer.interact_pos())
                                .unwrap_or(Pos2::ZERO);
                            let inside = popup
                                .map(|p| p.response.rect.contains(ptr))
                                .unwrap_or(false);
                            if !inside && !resp.hovered() {
                                comp.suggest_field = None;
                            }
                        }
                        let _ = show_popup;
                    }

                if !chips.is_empty() {
                    let links_w = if field == RecipientField::To { 96.0 } else { 0.0 };
                    ui.horizontal_top(|ui| {
                        let chips_w = (col_w - links_w - 6.0).max(100.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(chips_w, 0.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(chips_w);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    for (i, item) in chips.iter().enumerate() {
                        let addr = compose::email_address(item);
                        let name = item
                            .split('<')
                            .next()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(addr);
                        let display = if name.chars().count() > 26 {
                            format!("{}…", name.chars().take(25).collect::<String>())
                        } else {
                            name.to_string()
                        };
                        Frame::new()
                            .fill(p.surface)
                            .stroke(Stroke::new(1.0, with_alpha(p.border, 190)))
                            .corner_radius(CornerRadius::same(16))
                            .inner_margin(Margin {
                                left: 6,
                                right: 8,
                                top: 3,
                                bottom: 3,
                            })
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                ui.horizontal(|ui| {
                                    let (av_rect, _) = ui.allocate_exact_size(
                                        Vec2::splat(20.0),
                                        Sense::hover(),
                                    );
                                    let color = theme::avatar_color(addr, p.dark);
                                    let initials = initials_for(name, addr);
                                    let photo = accounts
                                        .iter()
                                        .find(|a| a.email.eq_ignore_ascii_case(addr))
                                        .and_then(|a| a.picture.as_deref());
                                    avatars.draw(
                                        ui.painter(),
                                        av_rect.center(),
                                        10.0,
                                        addr,
                                        photo,
                                        &initials,
                                        color,
                                        photo.is_some() || remote_pictures,
                                    );
                                    ui.label(
                                        RichText::new(display)
                                            .size(12.5)
                                            .color(p.text),
                                    )
                                    .on_hover_text(item);
                                    let (r, resp) =
                                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                                    if resp.hovered() {
                                        ui.painter().circle_filled(r.center(), 8.0, p.hover);
                                    }
                                    ui.painter().text(
                                        r.center(),
                                        Align2::CENTER_CENTER,
                                        "×",
                                        FontId::proportional(13.0),
                                        if resp.hovered() { p.text } else { p.text_dim },
                                    );
                                    if resp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text("Remove")
                                        .clicked()
                                    {
                                        remove_chip = Some(i);
                                    }
                                });
                            });
                    }
                                });
                            },
                        );
                        if field == RecipientField::To {
                            ui.allocate_ui_with_layout(
                                Vec2::new(links_w, 28.0),
                                Layout::right_to_left(Align::Center),
                                |ui| cc_bcc_links(ui, p, comp),
                            );
                        }
                    });
                }

                if let Some(i) = remove_chip {
                    comp.remove_recipient(field, i);
                }
                if let Some((f, err)) = &comp.recipient_error {
                    if *f == field {
                        ui.label(RichText::new(err).size(11.5).color(p.danger));
                    }
                }
            },
        );
        ui.allocate_ui_with_layout(
            Vec2::new(TRAIL_W, BOX_H),
            Layout::right_to_left(Align::Center),
            |ui| match field {
                RecipientField::To => contacts_menu(ui, p, comp),
                RecipientField::Cc => {
                    if icon_tool_button(ui, p, Icon::Close, false, true, "Hide Cc").clicked() {
                        comp.show_cc = false;
                    }
                }
                RecipientField::Bcc => {
                    if icon_tool_button(ui, p, Icon::Close, false, true, "Hide Bcc").clicked() {
                        comp.show_bcc = false;
                    }
                }
            },
        );
    });
}

fn field_label(ui: &mut Ui, text: &str, color: Color32, width: f32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    ui.painter().text(
        Pos2::new(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(13.0),
        color,
    );
}

/// Cc and Bcc toggles. A hidden field that still has addresses shows its
/// count, because those people will still receive the message.
fn cc_bcc_links(ui: &mut Ui, p: &Palette, comp: &mut ComposeState) {
    ui.spacing_mut().item_spacing.x = 4.0;
    let cc = split_recipients(&comp.draft.cc).len();
    let bcc = split_recipients(&comp.draft.bcc).len();
    // Right-to-left layout: Bcc is added first.
    for (name, count, shown) in [("Bcc", bcc, &mut comp.show_bcc), ("Cc", cc, &mut comp.show_cc)] {
        let label = if !*shown && count > 0 {
            format!("{name} ({count})")
        } else {
            name.to_string()
        };
        let mut text = RichText::new(label).size(13.0).color(p.accent);
        if *shown {
            text = text.strong();
        }
        let tip = format!("{} {name}", if *shown { "Hide" } else { "Show" });
        if ui
            .add(egui::Button::new(text).frame(false))
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tip)
            .clicked()
        {
            *shown = !*shown;
        }
    }
}

/// Dropdown of people from recent mail; picking one adds it to "To".
fn contacts_menu(ui: &mut Ui, p: &Palette, comp: &mut ComposeState) {
    let resp = icon_tool_button(ui, p, Icon::People, false, true, "Add from contacts");
    let mut picked: Option<String> = None;
    egui::Popup::menu(&resp).show(|ui| {
        ui.set_min_width(260.0);
        if comp.contacts.is_empty() {
            ui.label(RichText::new("No recent contacts yet").size(12.5).color(p.text_dim));
            return;
        }
        ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for (name, email) in &comp.contacts {
                let entry = if name.trim().is_empty() {
                    email.clone()
                } else {
                    format!("{} <{}>", name.trim(), email)
                };
                if ui.add(egui::Button::new(&entry).frame(false)).clicked() {
                    picked = Some(entry);
                    ui.close();
                }
            }
        });
    });
    if let Some(entry) = picked {
        comp.add_recipient(RecipientField::To, &entry);
    }
}

/// Gmail's total message size limit for attachments (25 MB).
const GMAIL_MAX_MESSAGE_BYTES: u64 = 25 * 1024 * 1024;

fn compose_validate_attachment(path: &str) -> Result<(), String> {
    let name = std::path::Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string());
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {
            if meta.len() > GMAIL_MAX_MESSAGE_BYTES {
                Err(format!("{name} is larger than 25 MB (Gmail limit)"))
            } else {
                Ok(())
            }
        }
        Ok(_) => Err(format!("{name} is not a file")),
        Err(_) => Err(format!("Cannot read attachment: {name}")),
    }
}

fn compose_add_attachments(comp: &mut ComposeState, files: Vec<std::path::PathBuf>) {
    let mut total: u64 = comp
        .draft
        .attachments
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok().map(|m| m.len()))
        .sum();
    let mut rejected: Vec<String> = Vec::new();
    for f in files {
        let path = f.to_string_lossy().to_string();
        if comp.draft.attachments.contains(&path) {
            continue;
        }
        let name = f
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.clone());
        match std::fs::metadata(&f) {
            Ok(meta) if meta.is_file() => {
                if meta.len() > GMAIL_MAX_MESSAGE_BYTES {
                    rejected.push(format!(
                        "{name} is {} (larger than the 25 MB Gmail limit)",
                        format_file_size(meta.len())
                    ));
                } else if total + meta.len() > GMAIL_MAX_MESSAGE_BYTES {
                    rejected.push(format!(
                        "{name} is {} and would make the attachments {}. Gmail allows 25 MB in total.",
                        format_file_size(meta.len()),
                        format_file_size(total + meta.len())
                    ));
                } else {
                    total += meta.len();
                    comp.draft.attachments.push(path);
                }
            }
            Ok(_) => rejected.push(format!("{name} is not a file")),
            Err(_) => rejected.push(format!("Cannot read attachment: {name}")),
        }
    }
    if !rejected.is_empty() {
        comp.attachment_note = Some(rejected.join("; "));
        comp.attachment_warning = Some(rejected.join("\n\n"));
    }
}

fn format_file_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn compose_attachments_ui(
    ui: &mut Ui,
    p: &Palette,
    comp: &mut ComposeState,
    pad_x: f32,
) {
    let mut remove: Option<usize> = None;
    let preview_id = egui::Id::unique("attachment_preview");
    let mut insert: Option<String> = None;
    ScrollArea::horizontal()
        .id_salt("compose_attachment_scroll")
        .auto_shrink([false, true])
        .max_height(134.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(pad_x);
                ui.spacing_mut().item_spacing.x = 8.0;
                for (i, path) in comp.draft.attachments.iter().enumerate() {
                    let pb = std::path::Path::new(path);
                    let name = pb
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.clone());
                    let ext = pb
                        .extension()
                        .map(|s| s.to_string_lossy().to_uppercase())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "FILE".into());
                    if let Some(tex) = is_image(path).then(|| image_texture(ui.ctx(), path)).flatten() {
                        // Gmail-style card: cropped thumbnail, name, remove button.
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(132.0, 96.0), Sense::click());
                            let [w, h] = tex.resolution().map(|v| v as f32);
                            let k = (rect.width() / w).max(rect.height() / h);
                            let crop = Vec2::new(rect.width() / (w * k), rect.height() / (h * k));
                            let uv = egui::Rect::from_center_size(Pos2::new(0.5, 0.5), crop);
                            egui::Image::new(&tex).uv(uv).corner_radius(CornerRadius::same(8)).paint_at(ui, rect);
                            ui.painter().rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
                            let x = egui::Rect::from_center_size(rect.right_top() + Vec2::new(-13.0, 13.0), Vec2::splat(20.0));
                            let close = ui.interact(x, resp.id.with("remove"), Sense::click());
                            ui.painter().circle_filled(x.center(), 10.0, Color32::from_black_alpha(170));
                            ui.painter().text(x.center(), Align2::CENTER_CENTER, "×", FontId::proportional(14.0), Color32::WHITE);
                            if close.clicked() {
                                remove = Some(i);
                            } else if resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Preview").clicked() {
                                ui.data_mut(|d| d.insert_temp(preview_id, path.clone()));
                            }
                            ui.set_max_width(132.0);
                            if ui.small_button("Insert in text").on_hover_text(&name).clicked() {
                                insert = Some(format!("\n[image: {name}]\n"));
                            }
                        });
                        continue;
                    }
                    let size = std::fs::metadata(pb).map(|m| m.len()).unwrap_or(0);
                    let short = if name.chars().count() > 26 {
                        format!("{}…", name.chars().take(25).collect::<String>())
                    } else {
                        name
                    };
                    Frame::new()
                        .fill(p.surface_alt)
                        .stroke(Stroke::new(1.0, with_alpha(p.border, 160)))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let (badge, _) =
                                    ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                                ui.painter().rect_filled(
                                    badge,
                                    CornerRadius::same(7),
                                    p.accent_soft,
                                );
                                ui.painter().text(
                                    badge.center(),
                                    Align2::CENTER_CENTER,
                                    if ext.chars().count() > 4 {
                                        ext.chars().take(4).collect::<String>()
                                    } else {
                                        ext
                                    },
                                    FontId::proportional(9.5),
                                    p.accent,
                                );
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    ui.label(
                                        RichText::new(short)
                                            .size(12.5)
                                            .color(p.text),
                                    );
                                    ui.label(
                                        RichText::new(format_file_size(size))
                                            .size(11.0)
                                            .color(p.text_faint),
                                    );
                                });
                                let (r, resp) = ui
                                    .allocate_exact_size(Vec2::splat(22.0), Sense::click());
                                if resp.hovered() {
                                    ui.painter().circle_filled(r.center(), 10.0, p.hover);
                                }
                                ui.painter().text(
                                    r.center(),
                                    Align2::CENTER_CENTER,
                                    "×",
                                    FontId::proportional(13.0),
                                    if resp.hovered() { p.text } else { p.text_dim },
                                );
                                if resp
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text("Remove attachment")
                                    .clicked()
                                {
                                    remove = Some(i);
                                }
                            });
                        });
                }
            });
        });
    if let Some(marker) = insert {
        compose_insert_text(comp, &marker);
    }
    if let Some(i) = remove {
        let path = comp.draft.attachments.remove(i);
        ui.data_mut(|d| d.remove::<Option<egui::TextureHandle>>(egui::Id::unique(("attachment_thumb", path))));
    }
    if let Some(path) = ui.data(|d| d.get_temp::<String>(preview_id)) {
        let ctx = ui.ctx().clone();
        let max = ctx.content_rect().size() * 0.85;
        let modal = egui::Modal::new(preview_id.with("modal")).show(&ctx, |ui| {
            if let Some(tex) = image_texture(ui.ctx(), &path) {
                ui.add(egui::Image::new(&tex).max_size(max - Vec2::new(0.0, 40.0)));
            }
            ui.button("Close").clicked()
        });
        // Consumes Esc so that it closes the preview and not the compose window.
        if modal.inner || modal.backdrop_response.clicked()
            || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            ctx.data_mut(|d| d.remove::<String>(preview_id));
        }
    }
}

enum ClipboardRead {
    Files(Vec<std::path::PathBuf>),
    Text(String),
    Empty,
}

enum ClipJob {
    Read(std::sync::mpsc::Sender<ClipboardRead>, Context),
    Write(String),
}

/// Reads the clipboard in priority order: copied files, then an image (saved as
/// a quickly compressed PNG), then text. Files come first so a file manager that
/// also offers the file path as text attaches the files instead of pasting a path.
fn read_clipboard(clipboard: &mut arboard::Clipboard) -> ClipboardRead {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    if let Ok(files) = clipboard.get().file_list() {
        if !files.is_empty() {
            return ClipboardRead::Files(files);
        }
    }
    if let Ok(img) = clipboard.get_image() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let path = std::env::temp_dir().join(format!("lunamail_paste_{stamp}.png"));
        let saved = std::fs::File::create(&path).ok().and_then(|file| {
            PngEncoder::new_with_quality(std::io::BufWriter::new(file), CompressionType::Fast, FilterType::NoFilter)
                .write_image(&img.bytes, img.width as u32, img.height as u32, image::ExtendedColorType::Rgba8)
                .ok()
        });
        if saved.is_some() {
            return ClipboardRead::Files(vec![path]);
        }
    }
    if let Ok(text) = clipboard.get().text() {
        if !text.is_empty() {
            return ClipboardRead::Text(text);
        }
    }
    ClipboardRead::Empty
}

/// One background worker owns the OS clipboard connection for the whole app.
fn clip_jobs() -> std::sync::mpsc::Sender<ClipJob> {
    use std::sync::{mpsc, OnceLock};
    static JOBS: OnceLock<mpsc::Sender<ClipJob>> = OnceLock::new();
    JOBS.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<ClipJob>();
        std::thread::spawn(move || {
            let mut clipboard: Option<arboard::Clipboard> = None;
            while let Ok(job) = rx.recv() {
                if clipboard.is_none() {
                    clipboard = arboard::Clipboard::new().ok();
                }
                let Some(cb) = clipboard.as_mut() else {
                    if let ClipJob::Read(reply, ctx) = job {
                        let _ = reply.send(ClipboardRead::Empty);
                        ctx.request_repaint();
                    }
                    continue;
                };
                match job {
                    ClipJob::Read(reply, ctx) => {
                        let content = read_clipboard(cb);
                        let _ = reply.send(content);
                        ctx.request_repaint();
                    }
                    ClipJob::Write(text) => {
                        if cb.set_text(text.as_str()).is_err() {
                            clipboard = arboard::Clipboard::new().ok();
                            if let Some(cb) = clipboard.as_mut() {
                                let _ = cb.set_text(text);
                            }
                        }
                    }
                }
            }
        });
        tx
    })
    .clone()
}

fn request_clipboard_read(ctx: &Context) -> std::sync::mpsc::Receiver<ClipboardRead> {
    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
    let _ = clip_jobs().send(ClipJob::Read(reply_tx, ctx.clone()));
    reply_rx
}

fn clipboard_write(text: String) {
    let _ = clip_jobs().send(ClipJob::Write(text));
}

/// Returns the files when the pasted text is a list of file paths or file:// URIs
/// (some file managers offer only the paths as text).
fn paths_from_pasted_text(text: &str) -> Option<Vec<std::path::PathBuf>> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_matches('"');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let path = if line.starts_with("file://") {
            url::Url::parse(line).ok()?.to_file_path().ok()?
        } else {
            std::path::PathBuf::from(line)
        };
        if !path.is_file() {
            return None;
        }
        out.push(path);
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn is_image(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp"].iter().any(|e| lower.ends_with(e))
}

/// Decode once per window, downscaled, on a background thread.
fn image_texture(ctx: &Context, path: &str) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique(("attachment_thumb", path.to_string()));
    if let Some(cached) = ctx.data(|d| d.get_temp::<Option<egui::TextureHandle>>(id)) {
        return cached;
    }
    // None marks "decoding"; the file chip shows until the thumbnail is ready.
    ctx.data_mut(|d| d.insert_temp(id, None::<egui::TextureHandle>));
    let (ctx, path) = (ctx.clone(), path.to_string());
    std::thread::spawn(move || {
        let Ok(img) = image::open(&path) else { return };
        let img = if img.width().max(img.height()) > 1600 { img.thumbnail(1600, 1600) } else { img }.to_rgba8();
        let size = [img.width() as usize, img.height() as usize];
        let tex = ctx.load_texture(path, egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(id, Some(tex)));
        ctx.request_repaint();
    });
    None
}

fn compose_insert_text(comp: &mut ComposeState, text: &str) {
    let old = comp.draft.body.clone();
    let char_len = comp.draft.body.chars().count();
    let pos = comp.body_cursor.min(char_len);
    let byte = comp
        .draft
        .body
        .char_indices()
        .nth(pos)
        .map(|(i, _)| i)
        .unwrap_or(comp.draft.body.len());
    comp.draft.body.insert_str(byte, text);
    compose::adjust_spans(&mut comp.spans, &old, &comp.draft.body);
    comp.last_body = comp.draft.body.clone();
    comp.body_cursor = pos + text.chars().count();
    comp.body_selection = (comp.body_cursor, comp.body_cursor);
}

/// Selection if non-empty, otherwise the word around the caret.
fn active_inline_range(text: &str, sel: (usize, usize), cursor: usize) -> (usize, usize) {
    let a = sel.0.min(sel.1);
    let b = sel.0.max(sel.1);
    if a != b {
        return (a, b);
    }
    let chars: Vec<char> = text.chars().collect();
    let c = cursor.min(chars.len());
    let mut start = c;
    while start > 0 && !chars[start - 1].is_whitespace() {
        start -= 1;
    }
    let mut end = c;
    while end < chars.len() && !chars[end].is_whitespace() {
        end += 1;
    }
    (start, end)
}

fn apply_format_action(comp: &mut ComposeState, action: FmtAction, cursor: usize) {
    let text_len = comp.draft.body.chars().count();
    let (start, end) = active_inline_range(&comp.draft.body, comp.body_selection, cursor);
    let (start, end) = (start.min(text_len), end.min(text_len));
    match action {
        FmtAction::Bold => {
            if start < end {
                compose::toggle_inline(
                    &mut comp.spans,
                    start,
                    end,
                    compose::InlineStyle::Bold,
                    text_len,
                );
            }
        }
        FmtAction::Italic => {
            if start < end {
                compose::toggle_inline(
                    &mut comp.spans,
                    start,
                    end,
                    compose::InlineStyle::Italic,
                    text_len,
                );
            }
        }
        FmtAction::Underline => {
            if start < end {
                compose::toggle_inline(
                    &mut comp.spans,
                    start,
                    end,
                    compose::InlineStyle::Underline,
                    text_len,
                );
            }
        }
        FmtAction::Link => {
            if start < end {
                comp.link_prompt = Some((start, end, String::new()));
            }
        }
        FmtAction::Bullet => {
            apply_line_and_sync(comp, start, end, compose::LineAction::ToggleBullet);
        }
        FmtAction::Numbered => {
            apply_line_and_sync(comp, start, end, compose::LineAction::ToggleNumbered);
        }
        FmtAction::Quote => {
            apply_line_and_sync(comp, start, end, compose::LineAction::ToggleQuote);
        }
        FmtAction::Indent => {
            apply_line_and_sync(comp, start, end, compose::LineAction::Indent);
        }
        FmtAction::Outdent => {
            apply_line_and_sync(comp, start, end, compose::LineAction::Outdent);
        }
    }
}

fn apply_line_and_sync(
    comp: &mut ComposeState,
    start: usize,
    end: usize,
    action: compose::LineAction,
) {
    compose::apply_line_action(&mut comp.draft.body, &mut comp.spans, start, end, action);
    comp.last_body = comp.draft.body.clone();
}

/// Draft sent to Gmail: strips incomplete addresses and attaches generated HTML.
fn outgoing_from_ui(draft: &Draft, spans: &[compose::InlineSpan]) -> Draft {
    let mut out = sendable(draft);
    let html = compose::render_html(&out.body, spans);
    out.body_html = if html.trim().is_empty() {
        None
    } else {
        Some(html)
    };
    out
}

fn split_recipients(list: &str) -> Vec<&str> {
    let mut quoted = false;
    list.split(|c: char| {
        quoted ^= c == '"';
        !quoted && (c == ',' || c == ';')
    })
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .collect()
}

/// Gmail rejects a half-typed address, so leave those out of what is uploaded.
fn sendable(draft: &Draft) -> Draft {
    let clean = |list: &str| {
        split_recipients(list)
            .into_iter()
            .filter(|item| {
                let addr = item.rsplit('<').next().unwrap_or(item).trim_end_matches('>').trim();
                addr.split_once('@').is_some_and(|(user, host)| {
                    !user.is_empty() && host.contains('.') && !host.ends_with('.') && !addr.contains(' ')
                })
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut out = draft.clone();
    out.to = clean(&draft.to);
    out.cc = clean(&draft.cc);
    out.bcc = clean(&draft.bcc);
    out
}

fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Keeps the low alpha of a hover color and scales it by the animation value.
fn hover_with(c: Color32, strength: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (c.a() as f32 * strength) as u8)
}

/// Makes toast text short, single line and free of HTML.
fn clean_toast_text(text: &str) -> String {
    let mut s = if text.contains('<') {
        lunamail_core::mime::html_to_text(text)
    } else {
        text.to_string()
    };
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > 240 {
        s = s.chars().take(239).collect::<String>().trim_end().to_string() + "…";
    }
    if s.is_empty() {
        s = "Something went wrong".into();
    }
    s
}

fn ellipsize(painter: &egui::Painter, text: &str, font: FontId, max_width: f32) -> String {
    if max_width <= 0.0 {
        return String::new();
    }
    let fits = |s: &str| -> bool {
        painter
            .layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x
            <= max_width
    };
    if fits(text) {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let candidate: String = chars[..mid].iter().collect::<String>() + "…";
        if fits(&candidate) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>().trim_end().to_string() + "…"
}

fn draw_text_elided(
    painter: &egui::Painter,
    pos: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
    bold: bool,
) {
    if max_width < 4.0 {
        return;
    }
    let fitted = ellipsize(painter, text, font.clone(), max_width);
    let galley = painter.layout_no_wrap(fitted, font, color);
    painter.galley(pos, galley.clone(), color);
    if bold {
        // egui has no variable weight here; a half-pixel second pass reads as medium/bold.
        painter.galley(pos + Vec2::new(0.65, 0.0), galley, color);
    }
}

fn parse_hex(s: &str) -> Option<Color32> {
    let s = s.trim().trim_start_matches('#');
    if s.len() < 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

fn is_visible_label(id: &str, name: &str) -> bool {
    // Hide Gmail's built-in categories that duplicate folders.
    let hidden = [
        "INBOX", "STARRED", "SENT", "DRAFT", "SPAM", "TRASH", "IMPORTANT", "UNREAD", "CHAT",
        "SNOOZED", "CATEGORY_PERSONAL", "CATEGORY_SOCIAL", "CATEGORY_PROMOTIONS",
        "CATEGORY_UPDATES", "CATEGORY_FORUMS",
    ];
    !hidden.contains(&id) && !name.starts_with("CATEGORY_")
}

fn initials_for(name: &str, email: &str) -> String {
    let base = if name.trim().is_empty() { email } else { name };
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

fn draw_search_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let c = center + Vec2::new(-1.5, -1.5);
    painter.circle_stroke(c, 5.0, Stroke::new(1.6, color));
    painter.line_segment(
        [c + Vec2::new(3.6, 3.6), c + Vec2::new(7.0, 7.0)],
        Stroke::new(1.8, color),
    );
}

fn google_button(ui: &mut Ui, p: &Palette) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new("Continue with Google")
            .strong()
            .size(15.0)
            .color(p.on_accent),
    )
    .fill(p.accent)
    .corner_radius(CornerRadius::same(24))
    .min_size(Vec2::new(300.0, 48.0));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

fn pill_icon_button(ui: &mut Ui, p: &Palette, icon: Icon, label: &str) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(13.0), p.text);
    let w = 14.0 + 17.0 + 8.0 + galley.size().x + 16.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::click());
    let fill = if resp.hovered() { p.hover } else { p.surface };
    ui.painter().rect_filled(rect, CornerRadius::same(18), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(18),
        Stroke::new(1.0, with_alpha(p.border, 220)),
        egui::StrokeKind::Inside,
    );
    let ic = Pos2::new(rect.left() + 14.0 + 8.5, rect.center().y);
    icons::draw(ui.painter(), icon, ic, 17.0, p.text_dim);
    ui.painter().galley(
        Pos2::new(rect.left() + 14.0 + 17.0 + 8.0, rect.center().y - galley.size().y * 0.5),
        galley,
        p.text,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn message_time_label(ms: i64) -> String {
    let rel = theme::relative_time(ms);
    match chrono::DateTime::from_timestamp_millis(ms) {
        Some(dt) => {
            let local = dt.with_timezone(&chrono::Local);
            let hm = local.format("%H:%M").to_string();
            if rel == hm {
                hm
            } else {
                format!("{hm} ({rel})")
            }
        }
        None => rel,
    }
}

fn raw_message_text(msg: &MessageFull) -> String {
    let mut out = String::new();
    if !msg.from.name.trim().is_empty() {
        out.push_str(&format!("From: {} <{}>\n", msg.from.name, msg.from.email));
    } else {
        out.push_str(&format!("From: {}\n", msg.from.email));
    }
    out.push_str(&format!(
        "To: {}\n",
        msg.to.iter().map(|a| a.label()).collect::<Vec<_>>().join(", ")
    ));
    if !msg.cc.is_empty() {
        out.push_str(&format!(
            "Cc: {}\n",
            msg.cc.iter().map(|a| a.label()).collect::<Vec<_>>().join(", ")
        ));
    }
    if !msg.bcc.is_empty() {
        out.push_str(&format!(
            "Bcc: {}\n",
            msg.bcc.iter().map(|a| a.label()).collect::<Vec<_>>().join(", ")
        ));
    }
    out.push_str(&format!("Subject: {}\n", msg.subject));
    out.push_str(&format!("Date: {}\n", theme::full_date(msg.date)));
    if !msg.message_id_header.is_empty() {
        out.push_str(&format!("Message-ID: {}\n", msg.message_id_header));
    }
    if !msg.references.is_empty() {
        out.push_str(&format!("References: {}\n", msg.references));
    }
    if !msg.list_unsubscribe.is_empty() {
        out.push_str(&format!("List-Unsubscribe: {}\n", msg.list_unsubscribe));
    }
    out.push('\n');
    if !msg.body_text.trim().is_empty() {
        out.push_str(&msg.body_text);
    } else if let Some(html) = msg.body_html.as_deref() {
        out.push_str(html);
    }
    out
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn printable_html(msg: &MessageFull) -> String {
    let body = msg
        .body_html
        .clone()
        .unwrap_or_else(|| format!("<pre>{}</pre>", escape_html(&msg.body_text)));
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{}</title></head><body style=\"font-family:sans-serif;margin:32px;\"><h2>{}</h2><p><b>{}</b> &lt;{}&gt;<br>{}</p><hr>{}</body></html>",
        escape_html(&msg.subject),
        escape_html(&msg.subject),
        escape_html(&msg.from.name),
        escape_html(&msg.from.email),
        escape_html(&theme::full_date(msg.date)),
        body
    )
}

fn unsubscribe_url(header: &str) -> Option<String> {
    let mut mailto = None;
    for part in header.split('<').skip(1) {
        if let Some(end) = part.find('>') {
            let link = part[..end].trim();
            if link.starts_with("http://") || link.starts_with("https://") {
                return Some(link.to_string());
            }
            if link.starts_with("mailto:") && mailto.is_none() {
                mailto = Some(link.to_string());
            }
        }
    }
    mailto
}

fn percent_encode(input: &str) -> String {
    let mut out = String::new();
    for byte in input.as_bytes() {
        let b = *byte;
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn sanitize_filename(input: &str) -> String {
    let cleaned: String = input
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "message".into()
    } else {
        trimmed.to_string()
    }
}

fn draw_checkbox(ui: &mut Ui, p: &Palette, checked: bool, indeterminate: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let box_rect = Rect::from_center_size(rect.center(), Vec2::splat(16.0));
    let painter = ui.painter();
    if checked || indeterminate {
        painter.rect_filled(box_rect, CornerRadius::same(4), p.accent);
    } else {
        painter.rect_stroke(
            box_rect,
            CornerRadius::same(4),
            Stroke::new(1.5, if resp.hovered() { p.text } else { p.text_faint }),
            egui::StrokeKind::Inside,
        );
    }
    let c = box_rect.center();
    if checked {
        painter.add(egui::Shape::line(
            vec![
                c + Vec2::new(-4.0, 0.2),
                c + Vec2::new(-1.2, 3.0),
                c + Vec2::new(4.2, -3.0),
            ],
            Stroke::new(1.9, p.on_accent),
        ));
    } else if indeterminate {
        painter.line_segment(
            [c + Vec2::new(-3.5, 0.0), c + Vec2::new(3.5, 0.0)],
            Stroke::new(1.9, p.on_accent),
        );
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn option_label(ui: &mut Ui, p: &Palette, label: &str) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(122.0, 24.0), Sense::hover());
    ui.painter().text(
        Pos2::new(r.left() + 12.0, r.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        p.text_dim,
    );
}

/// Draws a visible input box around a text field. The border uses the accent
/// colour while the field has keyboard focus.
fn option_input<R>(
    ui: &mut Ui,
    p: &Palette,
    id: egui::Id,
    width: f32,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let focused = ui.memory(|m| m.has_focus(id));
    let stroke = if focused {
        Stroke::new(1.5, p.accent)
    } else {
        Stroke::new(1.0, with_alpha(p.border, 180))
    };
    Frame::new()
        .fill(p.surface)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_min_width(width);
            add(ui)
        })
        .inner
}

fn option_text_row(ui: &mut Ui, p: &Palette, label: &str, value: &mut String, id: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        option_label(ui, p, label);
        let field_id = egui::Id::unique(id);
        changed = option_input(ui, p, field_id, 380.0, |ui| {
            ui.add(
                TextEdit::singleline(value)
                    .id(field_id)
                    .frame(Frame::new())
                    .desired_width(380.0)
                    .font(FontId::proportional(13.5)),
            )
            .changed()
        });
    });
    changed
}

fn option_dropdown<T: PartialEq + Copy>(
    ui: &mut Ui,
    p: &Palette,
    id: &str,
    current: &mut T,
    options: &[(T, &'static str)],
    width: f32,
) -> bool {
    let _ = id;
    let label = options
        .iter()
        .find(|(v, _)| v == current)
        .map(|(_, l)| *l)
        .unwrap_or("");
    let resp = ui.add_sized(
        [width, 26.0],
        egui::Button::new(RichText::new(label).size(13.0).color(p.text))
            .fill(p.surface)
            .stroke(Stroke::new(1.0, with_alpha(p.border, 180)))
            .corner_radius(CornerRadius::same(6)),
    );
    let mut changed = false;
    egui::Popup::menu(&resp).show(|ui| {
        ui.set_min_width(width);
        for (value, label) in options {
            if ui.selectable_label(*current == *value, *label).clicked() {
                *current = *value;
                changed = true;
                ui.close();
            }
        }
    });
    changed
}

fn parse_date_ms(input: &str) -> Option<i64> {
    use chrono::TimeZone;
    let date = chrono::NaiveDate::parse_from_str(input.trim(), "%Y-%m-%d").ok()?;
    let dt = date.and_hms_opt(0, 0, 0)?;
    chrono::Local
        .from_local_datetime(&dt)
        .earliest()
        .map(|d| d.timestamp_millis())
}

fn gmail_query(text: &str, o: &SearchOptions) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !text.trim().is_empty() {
        parts.push(text.trim().to_string());
    }
    let clean = |s: &str| s.trim().trim_matches('"').replace('"', "");
    if !o.from.trim().is_empty() {
        parts.push(format!("from:\"{}\"", clean(&o.from)));
    }
    if !o.to.trim().is_empty() {
        parts.push(format!("to:\"{}\"", clean(&o.to)));
    }
    if !o.subject.trim().is_empty() {
        parts.push(format!("subject:\"{}\"", clean(&o.subject)));
    }
    if !o.includes.trim().is_empty() {
        parts.push(o.includes.trim().to_string());
    }
    for word in o.excludes.split_whitespace() {
        let w = word.trim_matches('"');
        if !w.is_empty() {
            parts.push(format!("-{w}"));
        }
    }
    if let Ok(size) = o.size_value.trim().parse::<u64>() {
        if size > 0 {
            parts.push(format!("{}:{}{}", o.size_op.gmail(), size, o.size_unit.gmail()));
        }
    }
    if let Some(token) = o.date_within.gmail() {
        parts.push(format!("newer_than:{token}"));
    }
    if !o.after_date.trim().is_empty() && parse_date_ms(&o.after_date).is_some() {
        parts.push(format!("after:{}", o.after_date.trim().replace('-', "/")));
    }
    if let Some(op) = o.scope.in_operator() {
        parts.push(format!("in:{op}"));
    } else if o.scope == SearchScope::Starred {
        parts.push("is:starred".into());
    }
    if o.has_attachment {
        parts.push("has:attachment".into());
    }
    if o.exclude_chats {
        parts.push("-in:chats".into());
    }
    parts.join(" ")
}

fn thread_matches_options(t: &ThreadSummary, o: &SearchOptions, now_ms: i64) -> bool {
    if !person_matches(&t.from_name, &t.from_email, &o.from) {
        return false;
    }
    if !thread_to_matches(t, &o.to) {
        return false;
    }
    if !o.subject.trim().is_empty()
        && !t
            .subject
            .to_ascii_lowercase()
            .contains(&o.subject.trim().to_ascii_lowercase())
    {
        return false;
    }
    let hay = format!(
        "{} {} {} {} {}",
        t.subject,
        t.from_name,
        t.from_email,
        t.snippet,
        t.participants
            .iter()
            .map(|a| format!("{} {}", a.name, a.email))
            .collect::<Vec<_>>()
            .join(" ")
    )
    .to_ascii_lowercase();
    for word in o.includes.split_whitespace() {
        if !hay.contains(&word.to_ascii_lowercase()) {
            return false;
        }
    }
    for word in o.excludes.split_whitespace() {
        if hay.contains(&word.to_ascii_lowercase()) {
            return false;
        }
    }
    if o.has_attachment && !t.has_attachment {
        return false;
    }
    if let Some(days) = o.date_within.days() {
        if t.date < now_ms - days * 86_400_000 {
            return false;
        }
    }
    if !o.after_date.trim().is_empty() {
        if let Some(ms) = parse_date_ms(&o.after_date) {
            if t.date < ms {
                return false;
            }
        }
    }
    true
}

fn person_matches(name: &str, email: &str, query: &str) -> bool {
    let q = query
        .trim()
        .trim_matches(|c| c == '<' || c == '>')
        .to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    name.to_ascii_lowercase().contains(&q) || email.to_ascii_lowercase().contains(&q)
}

/// True when the thread sender matches the From person filter.
fn thread_from_matches(t: &ThreadSummary, query: &str) -> bool {
    person_matches(&t.from_name, &t.from_email, query)
}

/// True when any recipient of the thread matches the To person filter.
fn thread_to_matches(t: &ThreadSummary, query: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    t.participants.iter().any(|p| {
        !p.email.eq_ignore_ascii_case(&t.from_email) && person_matches(&p.name, &p.email, q)
    })
}

fn icon_button(ui: &mut Ui, p: &Palette, icon: Icon) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
    let hov = ui.ctx().animate_bool_with_time(
        ui.scope_id()
            .with(("icon", icon as u8, rect.min.x as i32, rect.min.y as i32)),
        resp.hovered(),
        0.12,
    );
    let painter = ui.painter();
    if hov > 0.0 {
        painter.circle_filled(
            rect.center(),
            17.0,
            hover_with(p.hover, hov),
        );
    }
    icons::draw(painter, icon, rect.center(), 18.0, p.text_dim);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A 1px rule that takes no more height than the line itself.
fn hairline(ui: &mut Ui, p: &Palette, inset: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect.shrink2(Vec2::new(inset, 0.0)), 0.0, p.border);
}

fn divider(ui: &mut Ui, p: &Palette, inset: f32) {
    ui.horizontal(|ui| {
        ui.add_space(inset);
        let (line, _) = ui.allocate_exact_size(
            Vec2::new((ui.available_width() - inset).max(10.0), 1.0),
            Sense::hover(),
        );
        ui.painter().rect_filled(line, 0.0, p.border);
    });
}

/// Ctrl+Shift+Plus / Minus: `Some(true)` to enlarge the mail body, `Some(false)`
/// to shrink it. Must run before egui's own end-of-frame zoom, which ignores
/// Shift and would otherwise resize the whole app as well.
fn mail_zoom_shortcut(ctx: &Context) -> Option<bool> {
    let modifiers = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    ctx.input_mut(|i| {
        // "+" arrives as Plus or Equals, depending on the keyboard layout.
        let plus = i.consume_key(modifiers, egui::Key::Plus) | i.consume_key(modifiers, egui::Key::Equals);
        let minus = i.consume_key(modifiers, egui::Key::Minus);
        (plus || minus).then_some(plus)
    })
}

fn settings_card(ui: &mut Ui, p: &Palette, title: &str, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(14.0).strong().color(p.accent));
            ui.add_space(8.0);
            add(ui);
        });
}

impl eframe::App for LunaApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        if let Some(up) = mail_zoom_shortcut(ui.ctx()) {
            self.settings.mail_zoom = step_zoom(self.settings.mail_zoom, up);
            self.settings.save();
        }
        let ctx = ui.ctx().clone();
        self.handle_clipboard(&ctx);
        // Keep painting every frame while the user scrolls, so scrolling runs at
        // the full frame rate instead of waiting for the next timer tick.
        if ctx.input(|i| i.is_scrolling() || i.pointer.is_decidedly_dragging()) {
            ctx.request_repaint();
        }
        if self.start_hidden {
            self.start_hidden = false;
            self.hidden = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let p = self.palette_for(&ctx);
        let key = (p.dark, self.settings.accent);
        if self.last_theme_key != Some(key) {
            theme::apply(&ctx, &p);
            self.last_theme_key = Some(key);
        }
        // Apply the scroll speed settings every frame, so slider changes take
        // effect at once.
        ctx.options_mut(|o| {
            o.input_options.line_scroll_speed = self
                .settings
                .wheel_scroll_speed
                .clamp(*WHEEL_SCROLL_RANGE.start(), *WHEEL_SCROLL_RANGE.end())
        });
        // Paint the full-window backdrop before panels.
        let screen = ui.max_rect();
        theme::paint_backdrop(&ui.painter().clone(), screen, &p);

        // Close button -> minimize to tray (unless the user chose Quit in the tray).
        // Only intercept the window close when a tray icon was actually
        // registered. On Wayland/Hyprland a StatusNotifier host may be absent;
        // hiding the window in that case leaves the app running invisibly.
        // Hyprland users commonly close windows with the compositor's close
        // binding. Do not turn that request into a hidden background process:
        // keep close-to-tray available on desktop environments where it is
        // explicitly enabled, but always honour close requests under Hyprland.
        // Do not lose a message that is still inside its Undo window.
        if ctx.input(|i| i.viewport().close_requested())
            && self.compose.iter().chain(&self.parked).any(|c| c.send_at.is_some())
            && !(self.settings.close_to_tray && self.tray.is_some() && !self.quitting)
        {
            self.quitting = false;
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.toast("Sending your message, close again in a few seconds", false);
        }
        // Close button -> let the window close, but keep running in the tray.
        if ctx.input(|i| i.viewport().close_requested())
            && self.settings.close_to_tray
            && self.tray.is_some()
            && !self.quitting
        {
            self.hidden = true;
        }

        self.tick(&ctx);
        self.images.poll(&ctx);

        // Keyboard shortcuts
        let (new_mail, focus_search, ctrl_refresh) = ctx.input(|i| (
            i.modifiers.command && i.key_pressed(egui::Key::N),
            i.modifiers.command && i.key_pressed(egui::Key::F),
            i.modifiers.command && i.key_pressed(egui::Key::R),
        ));
        // Single-key shortcuts only apply while nothing has keyboard focus.
        let idle = self.compose.is_none() && !self.settings_open && !self.accounts.is_empty()
            && !egui::Popup::is_any_open(&ctx) && ctx.memory(|m| m.focused().is_none());
        let key = |k| idle && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
        let compose_key = key(egui::Key::C);
        let slash = key(egui::Key::Slash);
        // Gmail keys on the open conversation. Shift+U must be read before U.
        if let (true, Some(thread_id)) = (idle, self.selected_id.clone()) {
            if let Some(account_id) = self.threads.iter().find(|t| t.id == thread_id).map(|t| t.account_id.clone()) {
                let shift_u = ctx.input(|i| i.modifiers.shift && i.key_pressed(egui::Key::U));
                let hash = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(t) if t == "#")));
                let command = if shift_u {
                    ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::U));
                    Some(Command::MarkRead { account_id, thread_id, unread: true })
                } else if key(egui::Key::E) {
                    Some(Command::Archive { account_id, thread_id })
                } else if hash || key(egui::Key::Delete) {
                    Some(Command::Trash { account_id, thread_id })
                } else {
                    None
                };
                if let Some(command) = command {
                    self.send(command);
                    self.selected = None;
                    self.selected_id = None;
                    self.needs_refresh = true;
                }
            }
        }
        let unread = key(egui::Key::U);
        let refresh = key(egui::Key::R);
        let step: isize = if key(egui::Key::J) { 1 } else if key(egui::Key::K) { -1 } else { 0 };
        if (new_mail || (compose_key && self.compose.is_none())) && !self.accounts.is_empty() {
            if let Some(acc) = self.active_account().map(|a| a.id.clone()) {
                self.settings_open = false;
                self.open_compose(Draft::default(), acc);
            }
        }
        if focus_search || slash {
            self.focus_search = true;
        }
        if unread {
            self.section_filter = if self.section_filter == SectionFilter::Unread {
                SectionFilter::All
            } else {
                SectionFilter::Unread
            };
            self.needs_refresh = true;
        }
        if refresh || ctrl_refresh {
            self.send(Command::Sync { notify: true });
            self.needs_refresh = true;
        }
        if step != 0 && !self.threads.is_empty() {
            let current = self.threads.iter().position(|t| Some(&t.id) == self.selected_id.as_ref());
            let next = current.map_or(0, |i| i.saturating_add_signed(step).min(self.threads.len() - 1));
            let (account, id) = (self.threads[next].account_id.clone(), self.threads[next].id.clone());
            self.select_thread(account, id);
        }
        // Esc: close popup, then settings, compose, open mail, search.
        if !egui::Popup::is_any_open(&ctx) && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.settings_open {
                self.settings_open = false;
                ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            } else if self.compose.is_none() {
                if self.selected_id.is_some() {
                    self.selected = None;
                    self.selected_id = None;
                } else if !self.search.is_empty() || self.search_opts.is_active() {
                    self.search.clear();
                    self.search_opts.clear();
                    self.remote_query = None;
                    self.needs_refresh = true;
                }
            }
        }

        if self.needs_refresh {
            self.needs_refresh = false;
            self.reload();
        }

        if !self.accounts.is_empty() {
            // Reload lists when the search text changes.
            let current_search = self.search.trim().to_string();
            if current_search != self.last_search {
                self.last_search = current_search;
                self.needs_refresh = true;
            }
        }

        if self.accounts.is_empty() {
            Frame::new().fill(Color32::TRANSPARENT).show(ui, |ui| {
                self.ui_login(ui, &p);
            });
        } else {
            let collapsed = self.sidebar_collapsed;
            Frame::new()
                .fill(Color32::TRANSPARENT)
                .inner_margin(Margin::ZERO)
                .show(ui, |ui| {
                    egui::Panel::top("lunamail_topbar")
                        .exact_size(60.0)
                        .frame(Frame::new().fill(p.bg))
                        .show(ui, |ui| {
                            self.ui_topbar(ui, &p);
                        });

                    let target = if collapsed {
                        SIDEBAR_COLLAPSED
                    } else {
                        // Width follows the primary navigation labels only.
                        // Longer labels in other sections are truncated.
                        let font = FontId::proportional(14.0);
                        let primary = ["Compose", "Inbox", "Starred", "Sent", "Drafts", "All Mail", "Spam", "Trash"];
                        let mut widest = 0.0_f32;
                        for label in primary {
                            let galley = ui.painter().layout_no_wrap(
                                label.to_string(),
                                font.clone(),
                                Color32::PLACEHOLDER,
                            );
                            widest = widest.max(galley.size().x);
                        }
                        // Icon, text offset, count column, and minimal padding.
                        (widest + 128.0).max(156.0)
                    };
                    let side_w = ctx.animate_value_with_time(
                        egui::Id::unique("lunamail_sidebar_width"),
                        target,
                        0.16,
                    );
                    egui::Panel::left("lunamail_sidebar")
                        .exact_size(side_w)
                        .resizable(false)
                        .frame(
                            Frame::new()
                                .fill(if self.settings.glass {
                                    p.surface_glass
                                } else {
                                    p.sidebar
                                })
                                .inner_margin(Margin::ZERO),
                        )
                        .show(ui, |ui| {
                            self.ui_sidebar(ui, &p, collapsed);
                        });

                    self.ui_undo_bar(&ui.ctx().clone());
                    if !self.parked.is_empty() && !self.settings_open {
                        let offset = if self.compose.is_none() { 20.0 } else if self.compose_min { 200.0 } else if self.compose_full { 940.0 } else { 590.0 };
                        let mut switch = None;
                        egui::Area::new(egui::Id::unique("lunamail_parked"))
                            .order(egui::Order::Foreground)
                            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-offset, -8.0))
                            .show(ui.ctx(), |ui| {
                                ui.vertical(|ui| {
                                    for (i, c) in self.parked.iter().enumerate() {
                                        let subject: String = c.draft.subject.chars().take(20).collect();
                                        let title = if subject.is_empty() { "New message".to_string() } else { subject };
                                        if ui.button(title).clicked() {
                                            switch = Some(i);
                                        }
                                    }
                                });
                            });
                        if let Some(i) = switch {
                            let next = self.parked.remove(i);
                            self.park_compose();
                            self.compose = Some(next);
                            self.compose_min = false;
                        }
                    }
                    // Gmail-style compose window docked bottom-right, above the mail.
                    if self.compose.is_some() && self.compose_min && !self.settings_open {
                        egui::Area::new(egui::Id::unique("lunamail_compose_min"))
                            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-20.0, -12.0))
                            .show(ui.ctx(), |ui| {
                                Frame::new()
                                    .fill(p.surface)
                                    .stroke(Stroke::new(1.0, with_alpha(p.border, 220)))
                                    .corner_radius(CornerRadius::same(12))
                                    .shadow(p.shadow)
                                    .inner_margin(Margin::symmetric(14, 8))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;
                                            icons::draw(
                                                ui.painter(),
                                                Icon::Compose,
                                                ui.cursor().min + Vec2::new(9.0, 14.0),
                                                16.0,
                                                p.accent,
                                            );
                                            ui.add_space(18.0);
                                            let open = egui::Button::new(
                                                RichText::new("New message")
                                                    .size(13.5)
                                                    .strong()
                                                    .color(p.text),
                                            )
                                            .fill(Color32::TRANSPARENT)
                                            .frame(false)
                                            .min_size(Vec2::new(0.0, 28.0));
                                            if ui
                                                .add(open)
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .on_hover_text("Open compose window")
                                                .clicked()
                                            {
                                                self.compose_min = false;
                                            }
                                        });
                                    });
                            });
                    } else if self.compose.is_some() && !self.settings_open {
                        let screen = ui.ctx().content_rect().size();
                        let size = if self.compose_full {
                            Vec2::new((screen.x - 40.0).min(900.0), screen.y - 90.0)
                        } else {
                            Vec2::new((screen.x - 40.0).min(600.0), (screen.y - 110.0).min(640.0))
                        };
                        egui::Area::new(egui::Id::unique("lunamail_compose_window"))
                            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-20.0, -12.0))
                            .show(ui.ctx(), |ui| {
                                ui.set_min_size(size);
                                ui.set_max_size(size);
                                self.ui_compose_page(ui, &p);
                            });
                    }

                    egui::CentralPanel::default()
                        .frame(Frame::new().fill(p.bg).inner_margin(Margin::ZERO))
                        .show(ui, |ui| {
                            if self.settings_open {
                                self.ui_settings_page(ui, &p);
                            } else if self.settings.reading_pane && ui.available_width() > 760.0 {
                                egui::Panel::left("lunamail_list_pane")
                                    .resizable(true)
                                    .default_size(420.0)
                                    .size_range(320.0..=600.0)
                                    .frame(Frame::new().fill(p.bg))
                                    .show(ui, |ui| self.ui_list(ui, &p));
                                egui::CentralPanel::default()
                                    .frame(Frame::new().fill(p.bg))
                                    .show(ui, |ui| {
                                        if self.selected.is_some() {
                                            self.ui_reader(ui, &p, false);
                                        } else {
                                            ui.centered_and_justified(|ui| {
                                                ui.label(RichText::new("Select a conversation to read").color(p.text_faint));
                                            });
                                        }
                                    });
                            } else if self.selected.is_some() {
                                self.ui_reader(ui, &p, true);
                            } else {
                                self.ui_list(ui, &p);
                            }
                        });
                });

            if self.loading_thread {
                // Small overlay spinner near the top of the reader.
                egui::Area::new(egui::Id::unique("reader_spinner"))
                    .fixed_pos(Pos2::new(screen.right() - 48.0, screen.top() + 78.0))
                    .order(egui::Order::Foreground)
                    .show(&ctx, |ui| {
                        ui.add(egui::Spinner::new().size(18.0).color(p.accent));
                    });
            }
        }

        self.ui_toasts(&ctx, &p);

        // `--screenshot <path>`: render a few frames, save the framebuffer and exit.
        // Used for automated visual checks; has no effect in normal use.
        if let Some(path) = &self.screenshot_path {
            self.frame_count += 1;
            if self.frame_count == 12 {
                let path = path.clone();
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(
                    egui::ScreenshotCallback::new(
                        move |image: std::sync::Arc<egui::ColorImage>| {
                            let [w, h] = image.resolution();
                            let rgba = image.as_raw().to_vec();
                            if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, rgba) {
                                let _ = buf.save(&path);
                            }
                            std::process::exit(0);
                        },
                    ),
                ));
            }
        }
        Self::flush_clipboard_output(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.settings.save();
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::*;

    fn scroll(max: f32) -> SmoothScroll {
        SmoothScroll { max, ..Default::default() }
    }

    #[test]
    fn wheel_moves_directly() {
        let mut s = scroll(1000.0);
        s.follow_direct(200.0);
        assert_eq!(s.current, 200.0);
        assert_eq!(s.applied_offset(), Some(200.0));
    }

    #[test]
    fn movement_stays_bounded_at_edges() {
        let mut s = scroll(500.0);
        s.follow_direct(-400.0);
        assert_eq!(s.current, 0.0);
        s.follow_direct(5000.0);
        assert_eq!(s.current, 500.0);
    }

    #[test]
    fn trackpad_and_momentum_move_directly() {
        let mut s = scroll(1000.0);
        s.follow_direct(50.0);
        assert_eq!(s.current, 50.0);
        assert_eq!(s.applied_offset(), Some(50.0));
        // Momentum never leaves the content bounds.
        s.follow_direct(5000.0);
        assert_eq!(s.current, 1000.0);
        s.follow_direct(-9000.0);
        assert_eq!(s.current, 0.0);
    }

    #[test]
    fn finish_follows_scrollbar_and_focus_changes() {
        let mut s = scroll(1000.0);
        s.follow_direct(200.0);
        // The scroll area reports a very different offset: another handler moved it.
        s.finish(600.0, 1500.0, 500.0);
        assert_eq!(s.current, 600.0);
        assert_eq!(s.max, 1000.0);
        assert_eq!(s.viewport, 500.0);
        // A small mismatch while input drives the area keeps our offset.
        s.follow_direct(100.0);
        let cur = s.current;
        s.finish(cur + 0.4, 1500.0, 500.0);
        assert_eq!(s.current, cur);
    }
}

#[cfg(test)]
mod zoom_shortcut_tests {
    use super::*;

    fn press(key: egui::Key, modifiers: egui::Modifiers) -> (Option<bool>, f32) {
        let ctx = Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }],
            ..Default::default()
        };
        let mut result = None;
        ctx.run_ui(input, |ui| result = mail_zoom_shortcut(ui.ctx())).textures_delta.clear();
        // A zoom change made at the end of a pass applies on the next one.
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        (result, ctx.zoom_factor())
    }

    #[test]
    fn ctrl_shift_resizes_mail_but_not_the_app() {
        let keys = egui::Modifiers::COMMAND | egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
        assert_eq!(press(egui::Key::Plus, keys), (Some(true), 1.0));
        assert_eq!(press(egui::Key::Equals, keys), (Some(true), 1.0));
        assert_eq!(press(egui::Key::Minus, keys), (Some(false), 1.0));
        // Without Shift the keys keep their old meaning.
        let (result, app_zoom) = press(egui::Key::Plus, egui::Modifiers::COMMAND | egui::Modifiers::CTRL);
        assert_eq!(result, None);
        assert!(app_zoom > 1.0);
    }
}
