//! Fills a LunaMail SQLite cache with sample mail for UI development:
//! `cargo run -p lunamail-core --example seed_demo -- /path/to/lunamail.db`

use lunamail_core::sync::SharedState;
use lunamail_core::{Address, Db, Label, LabelKind, MessageFull, ThreadDetail, ThreadSummary};

fn main() {
    let path = std::env::args()
        .nth(1)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            let mut p = std::env::temp_dir();
            p.push("lunamail-demo.db");
            p
        });
    let db = Db::open(&path).expect("open db");
    let account = lunamail_core::Account {
        id: "demoaccount00001".into(),
        email: "luna@example.com".into(),
        name: "Luna".into(),
        picture: None,
        added_at: 1,
    };
    db.upsert_account(&account).unwrap();

    let mk_label = |id: &str, name: &str, kind: LabelKind, unread: u32, total: u32, pos: i32, color: Option<&str>| Label {
        id: id.into(),
        account_id: account.id.clone(),
        name: name.into(),
        kind,
        color: color.map(|c| c.to_string()),
        unread,
        total,
        position: pos,
    };
    db.replace_labels(
        &account.id,
        &[
            mk_label("INBOX", "INBOX", LabelKind::System, 3, 5, 0, None),
            mk_label("STARRED", "STARRED", LabelKind::System, 1, 2, 1, None),
            mk_label("SENT", "SENT", LabelKind::System, 0, 1, 2, None),
            mk_label("DRAFT", "DRAFT", LabelKind::System, 0, 0, 3, None),
            mk_label("SPAM", "SPAM", LabelKind::System, 0, 0, 4, None),
            mk_label("TRASH", "TRASH", LabelKind::System, 0, 0, 5, None),
            mk_label("Label_work", "Work", LabelKind::User, 1, 2, 6, Some("#7c8cff")),
            mk_label("Label_travel", "Travel", LabelKind::User, 0, 1, 7, Some("#34d399")),
        ],
    )
    .unwrap();

    let now = chrono::Utc::now().timestamp_millis();
    let samples: Vec<(&str, &str, &str, &str, &str, &str, i64, bool, bool, Vec<&str>)> = vec![
        (
            "t1",
            "Design review for the new inbox",
            "Ada Lovelace",
            "ada@example.com",
            "The mockups look great. I left a few notes on spacing and color in the shared file.",
            "INBOX",
            now - 8 * 60 * 1000,
            true,
            true,
            vec!["INBOX", "UNREAD", "STARRED", "Label_work"],
        ),
        (
            "t2",
            "Your flight to Lisbon is confirmed",
            "Luna Air",
            "booking@lunaair.example",
            "Booking reference LX8K2P. Online check-in opens 24 hours before departure.",
            "INBOX",
            now - 3 * 3600 * 1000,
            true,
            false,
            vec!["INBOX", "UNREAD", "Label_travel"],
        ),
        (
            "t3",
            "Weekly sync notes",
            "Grace Hopper",
            "grace@example.com",
            "Here are the notes from this morning. Next steps are on the board and owners are assigned.",
            "INBOX",
            now - 26 * 3600 * 1000,
            false,
            false,
            vec!["INBOX", "Label_work"],
        ),
        (
            "t4",
            "Re: Lunch on Friday?",
            "Katherine Johnson",
            "katherine@example.com",
            "Friday works for me. How about the place near the park at 12:30?",
            "INBOX",
            now - 49 * 3600 * 1000,
            true,
            false,
            vec!["INBOX", "UNREAD"],
        ),
        (
            "t5",
            "Receipt for your order #4821",
            "Luna Store",
            "billing@lunastore.example",
            "Thank you for your order. Total charged: $42.00. Your receipt is attached.",
            "INBOX",
            now - 6 * 24 * 3600 * 1000,
            false,
            false,
            vec!["INBOX", "Label_travel"],
        ),
    ];

    for (id, subject, from_name, from_email, body, _label, date, unread, starred, labels) in samples {
        let mut msg = MessageFull {
            id: format!("m-{id}"),
            thread_id: id.into(),
            account_id: account.id.clone(),
            subject: subject.into(),
            from: Address::new(from_name, from_email),
            to: vec![Address::new("Luna", "luna@example.com")],
            date,
            body_text: body.into(),
            snippet: body.into(),
            message_id_header: format!("<{id}@example.com>"),
            unread,
            starred,
            ..Default::default()
        };
        let label_ids: Vec<String> = labels.iter().map(|s| s.to_string()).collect();
        msg.label_ids = label_ids.clone();
        if id == "t5" {
            msg.attachments.push(lunamail_core::AttachmentMeta {
                message_id: msg.id.clone(),
                attachment_id: "demo-attachment".into(),
                filename: "receipt-4821.pdf".into(),
                mime: "application/pdf".into(),
                size: 48_213,
                part_id: "1".into(),
                content_id: String::new(),
                inline: false,
            });
        }
        let mut messages = vec![msg];
        let mut summary = ThreadSummary {
            id: id.into(),
            account_id: account.id.clone(),
            subject: subject.into(),
            snippet: body.into(),
            from_name: from_name.into(),
            from_email: from_email.into(),
            participants: vec![
                Address::new(from_name, from_email),
                Address::new("Luna", "luna@example.com"),
            ],
            date,
            unread,
            starred,
            important: false,
            has_attachment: id == "t5",
            label_ids,
            message_count: 1,
        };
        if id == "t3" {
            // A thread with two messages for the reading pane.
            let reply = MessageFull {
                id: "m-t3-reply".into(),
                thread_id: "t3".into(),
                account_id: account.id.clone(),
                subject: "Re: Weekly sync notes".into(),
                from: Address::new("Luna", "luna@example.com"),
                to: vec![Address::new("Grace Hopper", "grace@example.com")],
                date: date + 1800 * 1000,
                body_text: "Thanks Grace, I will pick up the first two items today.".into(),
                snippet: "Thanks Grace, I will pick up the first two items today.".into(),
                message_id_header: "<t3-reply@example.com>".into(),
                label_ids: vec!["INBOX".into(), "Label_work".into()],
                ..Default::default()
            };
            messages.push(reply);
            messages.sort_by_key(|m| m.date);
            summary = lunamail_core::gmail::summary_from_messages(&account.id, "t3", &mut messages);
            summary.label_ids = vec!["INBOX".into(), "Label_work".into()];
            summary.subject = "Weekly sync notes".into();
        }
        db.upsert_thread(&summary, &messages).unwrap();
        let _ = ThreadDetail {
            summary,
            messages,
        };
    }
    db.set_sync_state(&account.id, Some("1000"), now, true).unwrap();
    let state = SharedState::new(db);
    println!("Seeded {} with {} threads", path.display(), state.db.list_threads(&account.id, Some("INBOX"), None, 100, 0).unwrap().len());
}
