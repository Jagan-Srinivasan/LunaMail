//! SQLite cache for accounts, labels, threads and full messages. LunaMail is the
//! only writer (unlike Mailspring, where a separate sync process owned the DB).

use crate::models::{Account, Label, MessageFull, ThreadDetail, ThreadSummary};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("Database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

impl Db {
    pub fn open(path: &Path) -> Result<Self, DbError> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        // Larger page cache and memory-mapped I/O speed up reads on big caches.
        let _ = conn.pragma_update(None, "cache_size", "-8192");
        let _ = conn.pragma_update(None, "mmap_size", "268435456");
        let _ = conn.pragma_update(None, "temp_store", "MEMORY");
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.migrate()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS accounts (
                id TEXT PRIMARY KEY,
                email TEXT NOT NULL,
                name TEXT NOT NULL,
                picture TEXT,
                added_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS labels (
                account_id TEXT NOT NULL,
                id TEXT NOT NULL,
                name TEXT NOT NULL,
                kind TEXT NOT NULL,
                color TEXT,
                unread INTEGER NOT NULL DEFAULT 0,
                total INTEGER NOT NULL DEFAULT 0,
                position INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (account_id, id)
            );
            CREATE TABLE IF NOT EXISTS threads (
                account_id TEXT NOT NULL,
                id TEXT NOT NULL,
                subject TEXT NOT NULL,
                snippet TEXT NOT NULL,
                from_name TEXT NOT NULL,
                from_email TEXT NOT NULL,
                participants TEXT NOT NULL,
                date INTEGER NOT NULL,
                unread INTEGER NOT NULL,
                starred INTEGER NOT NULL,
                important INTEGER NOT NULL,
                has_attachment INTEGER NOT NULL,
                label_ids TEXT NOT NULL,
                message_count INTEGER NOT NULL,
                PRIMARY KEY (account_id, id)
            );
            CREATE INDEX IF NOT EXISTS idx_threads_date ON threads(account_id, date DESC);
            CREATE TABLE IF NOT EXISTS thread_labels (
                account_id TEXT NOT NULL,
                thread_id TEXT NOT NULL,
                label_id TEXT NOT NULL,
                PRIMARY KEY (account_id, thread_id, label_id)
            );
            CREATE INDEX IF NOT EXISTS idx_thread_labels_label ON thread_labels(account_id, label_id);
            CREATE TABLE IF NOT EXISTS messages (
                account_id TEXT NOT NULL,
                id TEXT NOT NULL,
                thread_id TEXT NOT NULL,
                date INTEGER NOT NULL,
                json TEXT NOT NULL,
                PRIMARY KEY (account_id, id)
            );
            CREATE INDEX IF NOT EXISTS idx_messages_thread ON messages(account_id, thread_id, date);
            CREATE INDEX IF NOT EXISTS idx_messages_date ON messages(account_id, date);
            CREATE TABLE IF NOT EXISTS sync_state (
                account_id TEXT PRIMARY KEY,
                history_id TEXT,
                last_sync_ms INTEGER NOT NULL DEFAULT 0,
                seeded INTEGER NOT NULL DEFAULT 0
            );
            "#,
        )?;
        Ok(())
    }

    // ---- accounts ----

    pub fn upsert_account(&self, account: &Account) -> Result<(), DbError> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO accounts (id, email, name, picture, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET email=?2, name=?3, picture=?4",
            params![account.id, account.email, account.name, account.picture, account.added_at],
        )?;
        Ok(())
    }

    pub fn accounts(&self) -> Result<Vec<Account>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id, email, name, picture, added_at FROM accounts ORDER BY added_at")?;
        let rows = stmt.query_map([], |r| {
            Ok(Account {
                id: r.get(0)?,
                email: r.get(1)?,
                name: r.get(2)?,
                picture: r.get(3)?,
                added_at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn remove_account(&self, account_id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM messages WHERE account_id=?1", params![account_id])?;
        conn.execute("DELETE FROM thread_labels WHERE account_id=?1", params![account_id])?;
        conn.execute("DELETE FROM threads WHERE account_id=?1", params![account_id])?;
        conn.execute("DELETE FROM labels WHERE account_id=?1", params![account_id])?;
        conn.execute("DELETE FROM sync_state WHERE account_id=?1", params![account_id])?;
        conn.execute("DELETE FROM accounts WHERE id=?1", params![account_id])?;
        Ok(())
    }

    /// Delete all cached mail, labels and sync state but keep the accounts.
    pub fn clear_cache(&self) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            "DELETE FROM messages; DELETE FROM thread_labels; DELETE FROM threads;\n             DELETE FROM labels; DELETE FROM sync_state;",
        )?;
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;");
        Ok(())
    }

    /// Delete all local data, including accounts. Used by "Remove app data".
    pub fn clear_all(&self) -> Result<(), DbError> {
        self.clear_cache()?;
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM accounts", [])?;
        Ok(())
    }

    // ---- labels ----

    pub fn replace_labels(&self, account_id: &str, labels: &[Label]) -> Result<(), DbError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM labels WHERE account_id=?1", params![account_id])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO labels (account_id, id, name, kind, color, unread, total, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for l in labels {
                let kind = match l.kind {
                    crate::models::LabelKind::System => "system",
                    crate::models::LabelKind::User => "user",
                };
                stmt.execute(params![
                    account_id,
                    l.id,
                    l.name,
                    kind,
                    l.color,
                    l.unread,
                    l.total,
                    l.position
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn labels(&self, account_id: &str) -> Result<Vec<Label>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, kind, color, unread, total, position FROM labels
             WHERE account_id=?1 ORDER BY position, name",
        )?;
        let rows = stmt.query_map(params![account_id], |r| {
            let kind: String = r.get(2)?;
            Ok(Label {
                id: r.get(0)?,
                account_id: account_id.to_string(),
                name: r.get(1)?,
                kind: if kind == "system" {
                    crate::models::LabelKind::System
                } else {
                    crate::models::LabelKind::User
                },
                color: r.get(3)?,
                unread: r.get(4)?,
                total: r.get(5)?,
                position: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn set_label_counts(&self, account_id: &str, label_id: &str, unread: u32, total: u32) -> Result<(), DbError> {
        self.conn.lock().unwrap().execute(
            "UPDATE labels SET unread=?3, total=?4 WHERE account_id=?1 AND id=?2",
            params![account_id, label_id, unread, total],
        )?;
        Ok(())
    }

    // ---- threads ----

    pub fn upsert_thread(
        &self,
        summary: &ThreadSummary,
        messages: &[MessageFull],
    ) -> Result<(), DbError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO threads (account_id, id, subject, snippet, from_name, from_email, participants,
                date, unread, starred, important, has_attachment, label_ids, message_count)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
             ON CONFLICT(account_id, id) DO UPDATE SET
                subject=?3, snippet=?4, from_name=?5, from_email=?6, participants=?7, date=?8,
                unread=?9, starred=?10, important=?11, has_attachment=?12, label_ids=?13, message_count=?14",
            params![
                summary.account_id,
                summary.id,
                summary.subject,
                summary.snippet,
                summary.from_name,
                summary.from_email,
                serde_json::to_string(&summary.participants)?,
                summary.date,
                summary.unread as i32,
                summary.starred as i32,
                summary.important as i32,
                summary.has_attachment as i32,
                serde_json::to_string(&summary.label_ids)?,
                summary.message_count,
            ],
        )?;
        tx.execute(
            "DELETE FROM thread_labels WHERE account_id=?1 AND thread_id=?2",
            params![summary.account_id, summary.id],
        )?;
        for lid in &summary.label_ids {
            tx.execute(
                "INSERT OR IGNORE INTO thread_labels (account_id, thread_id, label_id) VALUES (?1,?2,?3)",
                params![summary.account_id, summary.id, lid],
            )?;
        }
        {
            let mut stmt = tx.prepare(
                "INSERT INTO messages (account_id, id, thread_id, date, json)
                 VALUES (?1,?2,?3,?4,?5)
                 ON CONFLICT(account_id, id) DO UPDATE SET json=?5, date=?4, thread_id=?3",
            )?;
            for m in messages {
                stmt.execute(params![
                    m.account_id,
                    m.id,
                    m.thread_id,
                    m.date,
                    serde_json::to_string(m)?
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn thread_labels(&self, account_id: &str, thread_id: &str) -> Result<Vec<String>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT label_id FROM thread_labels WHERE account_id=?1 AND thread_id=?2")?;
        let rows = stmt.query_map(params![account_id, thread_id], |r| r.get(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn set_thread_labels(&self, account_id: &str, thread_id: &str, labels: &[String]) -> Result<(), DbError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM thread_labels WHERE account_id=?1 AND thread_id=?2",
            params![account_id, thread_id],
        )?;
        for l in labels {
            tx.execute(
                "INSERT OR IGNORE INTO thread_labels (account_id, thread_id, label_id) VALUES (?1,?2,?3)",
                params![account_id, thread_id, l],
            )?;
        }
        tx.execute(
            "UPDATE threads SET label_ids=?3 WHERE account_id=?1 AND id=?2",
            params![account_id, thread_id, serde_json::to_string(labels)?],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_thread_unread(&self, account_id: &str, thread_id: &str, unread: bool) -> Result<(), DbError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE threads SET unread=?3 WHERE account_id=?1 AND id=?2",
            params![account_id, thread_id, unread as i32],
        )?;
        if !unread {
            tx.execute(
                "UPDATE messages SET json = json_set(json, '$.unread', json('false'))
                 WHERE account_id=?1 AND thread_id=?2",
                params![account_id, thread_id],
            )
            .ok();
            tx.execute(
                "DELETE FROM thread_labels WHERE account_id=?1 AND thread_id=?2 AND label_id='UNREAD'",
                params![account_id, thread_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_thread_starred(&self, account_id: &str, thread_id: &str, starred: bool) -> Result<(), DbError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE threads SET starred=?3 WHERE account_id=?1 AND id=?2",
            params![account_id, thread_id, starred as i32],
        )?;
        if starred {
            tx.execute(
                "INSERT OR IGNORE INTO thread_labels (account_id, thread_id, label_id) VALUES (?1,?2,'STARRED')",
                params![account_id, thread_id],
            )?;
        } else {
            tx.execute(
                "DELETE FROM thread_labels WHERE account_id=?1 AND thread_id=?2 AND label_id='STARRED'",
                params![account_id, thread_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove_thread(&self, account_id: &str, thread_id: &str) -> Result<(), DbError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM messages WHERE account_id=?1 AND thread_id=?2", params![account_id, thread_id])?;
        tx.execute("DELETE FROM thread_labels WHERE account_id=?1 AND thread_id=?2", params![account_id, thread_id])?;
        tx.execute("DELETE FROM threads WHERE account_id=?1 AND id=?2", params![account_id, thread_id])?;
        tx.commit()?;
        Ok(())
    }

    /// Marks every unread inbox thread of an account as read in the local cache
    /// and recomputes label unread counts. Used by the desktop widget so it can
    /// clear unread without starting the app.
    pub fn mark_inbox_read(&self, account_id: &str) -> Result<(), DbError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE threads SET unread=0 WHERE account_id=?1 AND unread=1 AND id IN
             (SELECT thread_id FROM thread_labels WHERE account_id=?1 AND label_id='INBOX')",
            params![account_id],
        )?;
        tx.execute(
            "UPDATE messages SET json = json_set(json, '$.unread', json('false'))
             WHERE account_id=?1 AND thread_id IN
               (SELECT t.id FROM threads t JOIN thread_labels tl
                  ON tl.account_id=t.account_id AND tl.thread_id=t.id
                WHERE t.account_id=?1 AND tl.label_id='INBOX')",
            params![account_id],
        )
        .ok();
        tx.execute(
            "UPDATE labels SET unread = (
                SELECT COUNT(*) FROM threads t
                  JOIN thread_labels tl ON tl.account_id=t.account_id AND tl.thread_id=t.id
                 WHERE tl.account_id=labels.account_id AND tl.label_id=labels.id AND t.unread=1
             ) WHERE account_id=?1",
            params![account_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn thread_ids(&self, account_id: &str, label_id: Option<&str>) -> Result<Vec<String>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut out = Vec::new();
        match label_id {
            Some(l) => {
                let mut stmt = conn.prepare(
                    "SELECT t.id FROM threads t JOIN thread_labels tl
                     ON tl.account_id=t.account_id AND tl.thread_id=t.id
                     WHERE t.account_id=?1 AND tl.label_id=?2 ORDER BY t.date DESC",
                )?;
                let rows = stmt.query_map(params![account_id, l], |r| r.get(0))?;
                for row in rows {
                    out.push(row?);
                }
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT id FROM threads WHERE account_id=?1 ORDER BY date DESC",
                )?;
                let rows = stmt.query_map(params![account_id], |r| r.get(0))?;
                for row in rows {
                    out.push(row?);
                }
            }
        }
        Ok(out)
    }

    /// Lists thread summaries for one label or All Mail, optionally filtered by a
    /// case-insensitive substring on subject/sender/snippet.
    pub fn list_threads(
        &self,
        account_id: &str,
        label_id: Option<&str>,
        query: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<ThreadSummary>, DbError> {
        let conn = self.conn.lock().unwrap();
        let sql = match (label_id, query) {
            (Some(_), _) => {
                "SELECT t.id, t.account_id, t.subject, t.snippet, t.from_name, t.from_email, t.participants,
                        t.date, t.unread, t.starred, t.important, t.has_attachment, t.label_ids, t.message_count
                 FROM threads t JOIN thread_labels tl
                   ON tl.account_id=t.account_id AND tl.thread_id=t.id
                 WHERE t.account_id=?1 AND tl.label_id=?2
                   AND (?3='' OR t.subject LIKE '%'||?3||'%' COLLATE NOCASE
                        OR t.from_name LIKE '%'||?3||'%' COLLATE NOCASE
                        OR t.from_email LIKE '%'||?3||'%' COLLATE NOCASE
                        OR t.snippet LIKE '%'||?3||'%' COLLATE NOCASE)
                 ORDER BY t.date DESC LIMIT ?4 OFFSET ?5"
            }
            (None, _) => {
                "SELECT t.id, t.account_id, t.subject, t.snippet, t.from_name, t.from_email, t.participants,
                        t.date, t.unread, t.starred, t.important, t.has_attachment, t.label_ids, t.message_count
                 FROM threads t
                 WHERE t.account_id=?1
                   AND (?3='' OR t.subject LIKE '%'||?3||'%' COLLATE NOCASE
                        OR t.from_name LIKE '%'||?3||'%' COLLATE NOCASE
                        OR t.from_email LIKE '%'||?3||'%' COLLATE NOCASE
                        OR t.snippet LIKE '%'||?3||'%' COLLATE NOCASE)
                 ORDER BY t.date DESC LIMIT ?4 OFFSET ?5"
            }
        };
        let label = label_id.unwrap_or("");
        let q = query.unwrap_or("").trim();
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<ThreadSummary> {
            let participants: String = r.get(6)?;
            let labels: String = r.get(12)?;
            Ok(ThreadSummary {
                id: r.get(0)?,
                account_id: r.get(1)?,
                subject: r.get(2)?,
                snippet: r.get(3)?,
                from_name: r.get(4)?,
                from_email: r.get(5)?,
                participants: serde_json::from_str(&participants).unwrap_or_default(),
                date: r.get(7)?,
                unread: r.get::<_, i32>(8)? != 0,
                starred: r.get::<_, i32>(9)? != 0,
                important: r.get::<_, i32>(10)? != 0,
                has_attachment: r.get::<_, i32>(11)? != 0,
                label_ids: serde_json::from_str(&labels).unwrap_or_default(),
                message_count: r.get(13)?,
            })
        };
        let rows = if label_id.is_some() {
            let mut stmt = conn.prepare(sql)?;
            let mapped = stmt.query_map(params![account_id, label, q, limit, offset], map_row)?;
            mapped.collect::<Result<Vec<_>, _>>()?
        } else {
            let mut stmt = conn.prepare(sql)?;
            let mapped = stmt.query_map(params![account_id, "", q, limit, offset], map_row)?;
            mapped.collect::<Result<Vec<_>, _>>()?
        };
        Ok(rows)
    }

    pub fn thread_detail(&self, account_id: &str, thread_id: &str) -> Result<Option<ThreadDetail>, DbError> {
        let conn = self.conn.lock().unwrap();
        let summary = conn
            .query_row(
                "SELECT id, account_id, subject, snippet, from_name, from_email, participants, date,
                        unread, starred, important, has_attachment, label_ids, message_count
                 FROM threads WHERE account_id=?1 AND id=?2",
                params![account_id, thread_id],
                |r| {
                    let participants: String = r.get(6)?;
                    let labels: String = r.get(12)?;
                    Ok(ThreadSummary {
                        id: r.get(0)?,
                        account_id: r.get(1)?,
                        subject: r.get(2)?,
                        snippet: r.get(3)?,
                        from_name: r.get(4)?,
                        from_email: r.get(5)?,
                        participants: serde_json::from_str(&participants).unwrap_or_default(),
                        date: r.get(7)?,
                        unread: r.get::<_, i32>(8)? != 0,
                        starred: r.get::<_, i32>(9)? != 0,
                        important: r.get::<_, i32>(10)? != 0,
                        has_attachment: r.get::<_, i32>(11)? != 0,
                        label_ids: serde_json::from_str(&labels).unwrap_or_default(),
                        message_count: r.get(13)?,
                    })
                },
            )
            .optional()?;
        let Some(summary) = summary else {
            return Ok(None);
        };
        let mut stmt = conn.prepare(
            "SELECT json FROM messages WHERE account_id=?1 AND thread_id=?2 ORDER BY date ASC",
        )?;
        let messages: Vec<MessageFull> = stmt
            .query_map(params![account_id, thread_id], |r| r.get::<_, String>(0))?
            .filter_map(|row| row.ok())
            .filter_map(|json| serde_json::from_str::<MessageFull>(&json).ok())
            .collect();
        Ok(Some(ThreadDetail { summary, messages }))
    }

    pub fn message_date(&self, account_id: &str, message_id: &str) -> Result<Option<i64>, DbError> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT date FROM messages WHERE account_id=?1 AND id=?2",
                params![account_id, message_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn thread_exists(&self, account_id: &str, thread_id: &str) -> Result<bool, DbError> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT 1 FROM threads WHERE account_id=?1 AND id=?2",
                params![account_id, thread_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    // ---- sync state ----

    pub fn sync_state(&self, account_id: &str) -> Result<Option<(Option<String>, i64, bool)>, DbError> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT history_id, last_sync_ms, seeded FROM sync_state WHERE account_id=?1",
                params![account_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i32>(2)? != 0)),
            )
            .optional()?)
    }

    pub fn set_sync_state(
        &self,
        account_id: &str,
        history_id: Option<&str>,
        last_sync_ms: i64,
        seeded: bool,
    ) -> Result<(), DbError> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO sync_state (account_id, history_id, last_sync_ms, seeded) VALUES (?1,?2,?3,?4)
             ON CONFLICT(account_id) DO UPDATE SET history_id=COALESCE(?2, history_id), last_sync_ms=?3, seeded=?4",
            params![account_id, history_id, last_sync_ms, seeded as i32],
        )?;
        Ok(())
    }

    pub fn unread_inbox_count(&self, account_id: &str) -> Result<u32, DbError> {
        Ok(self.conn.lock().unwrap().query_row(
            "SELECT COUNT(*) FROM threads t JOIN thread_labels tl
               ON tl.account_id=t.account_id AND tl.thread_id=t.id
             WHERE t.account_id=?1 AND tl.label_id='INBOX' AND t.unread=1",
            params![account_id],
            |r| r.get::<_, i64>(0),
        )? as u32)
    }

    /// Delete cached messages and threads older than `cutoff_ms`.
    /// Returns the number of deleted threads.
    pub fn prune_before(&self, cutoff_ms: i64) -> Result<usize, DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM messages WHERE date < ?1", params![cutoff_ms])?;
        let threads = conn.execute("DELETE FROM threads WHERE date < ?1", params![cutoff_ms])?;
        conn.execute(
            "DELETE FROM thread_labels WHERE NOT EXISTS (SELECT 1 FROM threads t\n               WHERE t.account_id = thread_labels.account_id AND t.id = thread_labels.thread_id)",
            [],
        )?;
        Ok(threads)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Address, LabelKind, MessageFull, ThreadSummary};

    fn sample() -> (ThreadSummary, Vec<MessageFull>) {
        let m = MessageFull {
            id: "m1".into(),
            thread_id: "t1".into(),
            account_id: "a1".into(),
            subject: "Invoice".into(),
            from: Address::new("Ada", "ada@example.com"),
            snippet: "Please pay".into(),
            date: 1_700_000_000_000,
            unread: true,
            label_ids: vec!["INBOX".into(), "UNREAD".into()],
            ..Default::default()
        };
        let s = ThreadSummary {
            id: "t1".into(),
            account_id: "a1".into(),
            subject: "Invoice".into(),
            snippet: "Please pay".into(),
            from_name: "Ada".into(),
            from_email: "ada@example.com".into(),
            date: 1_700_000_000_000,
            unread: true,
            label_ids: vec!["INBOX".into(), "UNREAD".into()],
            message_count: 1,
            ..Default::default()
        };
        (s, vec![m])
    }

    #[test]
    fn stores_and_lists_threads_by_label() {
        let db = Db::open_in_memory().unwrap();
        db.upsert_account(&Account {
            id: "a1".into(),
            email: "me@gmail.com".into(),
            name: "Me".into(),
            picture: None,
            added_at: 1,
        })
        .unwrap();
        db.replace_labels(
            "a1",
            &[Label {
                id: "INBOX".into(),
                account_id: "a1".into(),
                name: "INBOX".into(),
                kind: LabelKind::System,
                color: None,
                unread: 1,
                total: 1,
                position: 0,
            }],
        )
        .unwrap();
        let (s, msgs) = sample();
        db.upsert_thread(&s, &msgs).unwrap();

        let inbox = db.list_threads("a1", Some("INBOX"), None, 50, 0).unwrap();
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].subject, "Invoice");

        let all = db.list_threads("a1", None, Some("invoice"), 50, 0).unwrap();
        assert_eq!(all.len(), 1);
        let none = db.list_threads("a1", None, Some("zzz"), 50, 0).unwrap();
        assert_eq!(none.len(), 0);

        let detail = db.thread_detail("a1", "t1").unwrap().unwrap();
        assert_eq!(detail.messages.len(), 1);
        assert_eq!(db.unread_inbox_count("a1").unwrap(), 1);

        db.set_thread_unread("a1", "t1", false).unwrap();
        assert_eq!(db.unread_inbox_count("a1").unwrap(), 0);

        db.set_thread_starred("a1", "t1", true).unwrap();
        let starred = db.list_threads("a1", Some("STARRED"), None, 50, 0).unwrap();
        assert_eq!(starred.len(), 1);

        db.remove_thread("a1", "t1").unwrap();
        assert!(db.list_threads("a1", None, None, 50, 0).unwrap().is_empty());
    }

    #[test]
    fn mark_inbox_read_clears_unread_and_label_counts() {
        let db = Db::open_in_memory().unwrap();
        db.upsert_account(&Account {
            id: "a1".into(),
            email: "me@gmail.com".into(),
            name: "Me".into(),
            picture: None,
            added_at: 1,
        })
        .unwrap();
        db.replace_labels(
            "a1",
            &[Label {
                id: "INBOX".into(),
                account_id: "a1".into(),
                name: "INBOX".into(),
                kind: LabelKind::System,
                color: None,
                unread: 1,
                total: 1,
                position: 0,
            }],
        )
        .unwrap();
        let (s, msgs) = sample();
        db.upsert_thread(&s, &msgs).unwrap();
        assert_eq!(db.unread_inbox_count("a1").unwrap(), 1);
        db.mark_inbox_read("a1").unwrap();
        assert_eq!(db.unread_inbox_count("a1").unwrap(), 0);
        assert_eq!(db.labels("a1").unwrap()[0].unread, 0);
    }
}
