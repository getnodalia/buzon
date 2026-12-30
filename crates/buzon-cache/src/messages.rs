// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Folder, IMAP hierarchy, message header storage, and shared SQLite row hydration helpers.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use buzon_models::{Folder, FolderHierarchy, FolderKind, Importance, Message};
use rusqlite::{params, Row};

use crate::open::Cache;

/// SQL expression combining server `messages.keywords` with matching `local_tags`.
pub const KEYWORDS_COL: &str = "messages.keywords || ' ' || COALESCE((SELECT group_concat(lt.keyword, ' ') FROM local_tags lt WHERE lt.account_id = messages.account_id AND messages.message_id <> '' AND lt.message_id = messages.message_id), '')";

/// ASCII Unit Separator used to join/split stored Gmail label lists.
pub const LABEL_SEP: char = '\u{1f}';

const MSGID_CASE_CAP: usize = 50_000;

const RELOCATE_TABLES: [&str; 7] = [
    "messages",
    "bodies",
    "sender_checks",
    "attachments",
    "attachments_checked",
    "attachment_meta",
    "attachment_scan",
];

/// Splits whitespace-delimited keywords and deduplicates ASCII case-insensitively in first-seen order.
pub fn split_keywords(col: String) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for token in col.split_whitespace() {
        if !seen.iter().any(|k| k.eq_ignore_ascii_case(token)) {
            seen.push(token.to_string());
        }
    }
    seen
}

/// Joins Gmail labels with [`LABEL_SEP`].
pub fn join_labels(labels: &[String]) -> String {
    let sep = LABEL_SEP.to_string();
    labels.join(&sep)
}

/// Splits stored Gmail labels on [`LABEL_SEP`], dropping empty segments.
pub fn split_labels(col: String) -> Vec<String> {
    col.split(LABEL_SEP)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// The 22-column SQL projection read by [`message_from_row`].
pub fn message_columns() -> String {
    format!(
        "uid, from_name, from_addr, subject, date, ts, unread, starred, has_attachment, \
         recipients, cc, message_id, references_, preview, reply_to, {KEYWORDS_COL}, \
         importance, due, gmail_labels, answered, forwarded, bcc"
    )
}

/// Hydrates a [`Message`] from a 22-column row starting at index `first`.
pub fn message_from_row(
    row: &Row<'_>,
    first: usize,
    account_id: u32,
    folder_id: u32,
) -> rusqlite::Result<Message> {
    let uid: u32 = row.get(first)?;
    let mut msg = Message {
        id: uid,
        account_id,
        folder_id,
        uid,
        from_name: row.get(first + 1)?,
        from_addr: row.get(first + 2)?,
        subject: row.get(first + 3)?,
        date: row.get(first + 4)?,
        timestamp: row.get(first + 5)?,
        unread: row.get::<_, i64>(first + 6)? != 0,
        starred: row.get::<_, i64>(first + 7)? != 0,
        has_attachment: row.get::<_, i64>(first + 8)? != 0,
        to: row.get(first + 9)?,
        cc: row.get(first + 10)?,
        message_id: row.get(first + 11)?,
        references: row.get(first + 12)?,
        preview: row.get(first + 13)?,
        reply_to: row.get(first + 14)?,
        keywords: split_keywords(row.get(first + 15)?),
        importance: Importance::from_i64(row.get(first + 16)?),
        due: row.get(first + 17)?,
        labels: split_labels(row.get(first + 18)?),
        answered: row.get::<_, i64>(first + 19)? != 0,
        forwarded: row.get::<_, i64>(first + 20)? != 0,
        bcc: row.get(first + 21)?,
        body: String::new(),
    };
    msg.scrub_nuls();
    Ok(msg)
}

/// Stable integer encoding of [`FolderKind`] stored in `folders.kind`.
pub fn kind_to_i64(kind: FolderKind) -> i64 {
    match kind {
        FolderKind::Inbox => 0,
        FolderKind::Starred => 1,
        FolderKind::Sent => 2,
        FolderKind::Drafts => 3,
        FolderKind::Archive => 4,
        FolderKind::Junk => 5,
        FolderKind::Trash => 6,
        FolderKind::Custom => 7,
        FolderKind::Templates => 8,
        FolderKind::Snoozed => 9,
    }
}

/// Decodes a stored `folders.kind` integer, defaulting to `Custom`.
pub fn kind_from_i64(value: i64) -> FolderKind {
    match value {
        0 => FolderKind::Inbox,
        1 => FolderKind::Starred,
        2 => FolderKind::Sent,
        3 => FolderKind::Drafts,
        4 => FolderKind::Archive,
        5 => FolderKind::Junk,
        6 => FolderKind::Trash,
        7 => FolderKind::Custom,
        8 => FolderKind::Templates,
        9 => FolderKind::Snoozed,
        _ => FolderKind::Custom,
    }
}

#[cfg(not(test))]
pub fn msgid_case_pending() -> &'static Mutex<HashMap<String, String>> {
    static PENDING: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(test)]
pub fn msgid_case_pending() -> &'static Mutex<HashMap<String, String>> {
    thread_local! {
        static PENDING: OnceLock<&'static Mutex<HashMap<String, String>>> = const { OnceLock::new() };
    }
    PENDING.with(|cell| *cell.get_or_init(|| Box::leak(Box::new(Mutex::new(HashMap::new())))))
}

/// Records the original mixed-case spelling of a Message-ID for flushing on the next upsert.
pub fn note_msgid_case(exact: &str) {
    if exact.is_empty() || !exact.bytes().any(|b| b.is_ascii_uppercase()) {
        return;
    }
    if let Ok(mut guard) = msgid_case_pending().lock() {
        if guard.len() >= MSGID_CASE_CAP {
            return;
        }
        guard
            .entry(exact.to_ascii_lowercase())
            .or_insert_with(|| exact.to_string());
    }
}

/// Compares two folder slices by `(path, name, kind, unread, childless)` ignoring `id`/`account_id`.
pub fn folders_equal(a: &[Folder], b: &[Folder]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            x.path == y.path
                && x.name == y.name
                && x.kind == y.kind
                && x.unread == y.unread
                && x.childless == y.childless
        })
}

fn char_len(s: &str) -> i64 {
    s.chars().count() as i64
}

impl Cache {
    /// Finds cached `(account_id, folder_path, uid)` entries matching `message_id`, newest first.
    pub fn locate_by_message_id(&self, message_id: &str) -> Vec<(u32, String, u32)> {
        if message_id.is_empty() {
            return Vec::new();
        }
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT account_id, folder_path, uid FROM messages WHERE message_id = ?1 ORDER BY ts DESC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![message_id], |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u32>(2)?,
            ))
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Loads cached folders for `account_id` ordered by `ord`, assigning 1-based sequential IDs.
    pub fn load_folders(&self, account_id: u32) -> Vec<Folder> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT path, name, kind, unread, childless FROM folders WHERE account_id = ?1 ORDER BY ord",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, u32>(3)?,
                row.get::<_, i64>(4)? != 0,
            ))
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok)
            .enumerate()
            .map(|(idx, (path, name, kind, unread, childless))| Folder {
                id: idx as u32 + 1,
                account_id,
                name,
                path,
                kind: kind_from_i64(kind),
                unread,
                childless,
            })
            .collect()
    }

    /// Replaces all cached folders for `account_id` in one transaction.
    pub fn save_folders(&self, account_id: u32, folders: &[Folder]) {
        let Ok(tx) = self.conn.unchecked_transaction() else {
            return;
        };
        if tx
            .execute(
                "DELETE FROM folders WHERE account_id = ?1",
                params![account_id],
            )
            .is_err()
        {
            return;
        }
        {
            let Ok(mut stmt) = tx.prepare(
                "INSERT INTO folders (account_id, path, name, kind, unread, ord, childless)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            ) else {
                return;
            };
            for (idx, folder) in folders.iter().enumerate() {
                if stmt
                    .execute(params![
                        account_id,
                        folder.path,
                        folder.name,
                        kind_to_i64(folder.kind),
                        folder.unread,
                        idx as i64,
                        i64::from(folder.childless),
                    ])
                    .is_err()
                {
                    return;
                }
            }
        }
        let _ = tx.commit();
    }

    /// Updates a single folder's cached unread count.
    pub fn set_folder_unread(&self, account_id: u32, path: &str, unread: u32) {
        let _ = self.conn.execute(
            "UPDATE folders SET unread = ?1 WHERE account_id = ?2 AND path = ?3",
            params![unread, account_id, path],
        );
    }

    /// Loads the cached IMAP folder hierarchy metadata for `account_id`, if present.
    pub fn load_imap_hierarchy(&self, account_id: u32) -> Option<FolderHierarchy> {
        let row: (Option<String>, Option<String>, i64) = self
            .conn
            .query_row(
                "SELECT delimiter, prefix, said FROM imap_hierarchy WHERE account_id = ?1",
                params![account_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok()?;
        let delimiter = row.0.and_then(|d| d.chars().next());
        let hierarchy = FolderHierarchy::imap(delimiter, row.1);
        Some(if row.2 == 0 {
            hierarchy.unsaid()
        } else {
            hierarchy
        })
    }

    /// Persists IMAP folder hierarchy metadata for `account_id`.
    pub fn save_imap_hierarchy(&self, account_id: u32, hierarchy: &FolderHierarchy) {
        let delimiter = hierarchy.delimiter.map(|c| c.to_string());
        let prefix = hierarchy.top_level.then_some(hierarchy.prefix.as_str());
        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO imap_hierarchy (account_id, delimiter, prefix, said)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                account_id,
                delimiter,
                prefix,
                i64::from(hierarchy.prefix_said)
            ],
        );
    }

    /// Returns `(folder_path, uid)` for all messages in `account_id` sent by `addr`.
    pub fn messages_from_address(&self, account_id: u32, addr: &str) -> Vec<(String, u32)> {
        let needle = addr.trim();
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT folder_path, uid FROM messages
             WHERE account_id = ?1 AND lower(from_addr) = lower(?2)",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, needle], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Loads all cached messages in a folder ordered by `uid DESC`, clearing false `has_attachment` flags.
    pub fn load_messages(
        &self,
        account_id: u32,
        folder_path: &str,
        folder_id: u32,
    ) -> Vec<Message> {
        let sql = format!(
            "SELECT {} FROM messages WHERE account_id = ?1 AND folder_path = ?2 ORDER BY uid DESC",
            message_columns()
        );
        let Ok(mut stmt) = self.conn.prepare(&sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, folder_path], |row| {
            message_from_row(row, 0, account_id, folder_id)
        }) else {
            return Vec::new();
        };
        let mut msgs: Vec<Message> = rows.filter_map(Result::ok).collect();
        self.clear_attachmentless_flags(account_id, folder_path, &mut msgs);
        msgs
    }

    /// Counts cached messages in a folder.
    pub fn count_messages(&self, account_id: u32, folder_path: &str) -> usize {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE account_id = ?1 AND folder_path = ?2",
                params![account_id, folder_path],
                |row| row.get::<_, i64>(0),
            )
            .map(|n| n.max(0) as usize)
            .unwrap_or(0)
    }

    /// Loads up to `limit` newest messages (`ts DESC`) in a folder, clearing false `has_attachment` flags.
    pub fn load_newest(
        &self,
        account_id: u32,
        folder_path: &str,
        folder_id: u32,
        limit: usize,
    ) -> Vec<Message> {
        let sql = format!(
            "SELECT {} FROM messages
             WHERE account_id = ?1 AND folder_path = ?2
             ORDER BY ts DESC LIMIT ?3",
            message_columns()
        );
        let Ok(mut stmt) = self.conn.prepare(&sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, folder_path, limit as i64], |row| {
            message_from_row(row, 0, account_id, folder_id)
        }) else {
            return Vec::new();
        };
        let mut msgs: Vec<Message> = rows.filter_map(Result::ok).collect();
        self.clear_attachmentless_flags(account_id, folder_path, &mut msgs);
        msgs
    }

    fn clear_attachmentless_flags(&self, account_id: u32, folder_path: &str, msgs: &mut [Message]) {
        if !msgs.iter().any(|m| m.has_attachment) {
            return;
        }
        let empty = self.attachmentless_uids(account_id, folder_path);
        if empty.is_empty() {
            return;
        }
        for msg in msgs {
            if msg.has_attachment && empty.contains(&msg.uid) {
                msg.has_attachment = false;
            }
        }
    }

    /// UIDs already inspected for attachments that turned out to have zero attachments.
    pub fn attachmentless_uids(&self, account_id: u32, folder_path: &str) -> HashSet<u32> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT c.uid FROM attachments_checked c
             WHERE c.account_id = ?1 AND c.folder_path = ?2
               AND NOT EXISTS (
                   SELECT 1 FROM attachments a
                   WHERE a.account_id = c.account_id
                     AND a.folder_path = c.folder_path
                     AND a.uid = c.uid
               )",
        ) else {
            return HashSet::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, folder_path], |row| row.get::<_, u32>(0))
        else {
            return HashSet::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Replaces all cached messages in a folder in one transaction.
    pub fn save_messages(&self, account_id: u32, folder_path: &str, messages: &[Message]) {
        let Ok(tx) = self.conn.unchecked_transaction() else {
            return;
        };
        if tx
            .execute(
                "DELETE FROM messages WHERE account_id = ?1 AND folder_path = ?2",
                params![account_id, folder_path],
            )
            .is_err()
        {
            return;
        }
        {
            let Ok(mut stmt) = tx.prepare(
                "INSERT INTO messages (
                    account_id, folder_path, uid, from_name, from_addr, recipients, cc,
                    subject, date, ts, unread, starred, has_attachment, message_id,
                    references_, preview, reply_to, keywords, importance, due,
                    gmail_labels, answered, forwarded, bcc
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                    ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24
                )",
            ) else {
                return;
            };
            for msg in messages {
                if insert_message_row(&mut stmt, account_id, folder_path, msg).is_err() {
                    return;
                }
            }
        }
        let _ = tx.commit();
    }

    /// Upserts messages while preserving non-empty cached previews when incoming previews are empty.
    pub fn upsert_messages(&self, account_id: u32, folder_path: &str, messages: &[Message]) {
        let drained: Vec<(String, String)> = msgid_case_pending()
            .lock()
            .map(|mut g| g.drain().collect())
            .unwrap_or_default();

        let Ok(tx) = self.conn.unchecked_transaction() else {
            return;
        };
        if !drained.is_empty() {
            if let Ok(mut stmt) =
                tx.prepare("INSERT OR REPLACE INTO msgid_case (lower, exact) VALUES (?1, ?2)")
            {
                for (lower, exact) in drained {
                    let _ = stmt.execute(params![lower, exact]);
                }
            }
        }

        {
            let Ok(mut stmt) = tx.prepare(
                "INSERT INTO messages (
                    account_id, folder_path, uid, from_name, from_addr, recipients, cc,
                    subject, date, ts, unread, starred, has_attachment, message_id,
                    references_, preview, reply_to, keywords, importance, due,
                    gmail_labels, answered, forwarded, bcc
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                    ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24
                )
                ON CONFLICT(account_id, folder_path, uid) DO UPDATE SET
                    from_name = excluded.from_name,
                    from_addr = excluded.from_addr,
                    recipients = excluded.recipients,
                    cc = excluded.cc,
                    subject = excluded.subject,
                    date = excluded.date,
                    ts = excluded.ts,
                    unread = excluded.unread,
                    starred = excluded.starred,
                    has_attachment = excluded.has_attachment,
                    message_id = excluded.message_id,
                    references_ = excluded.references_,
                    preview = CASE WHEN excluded.preview = '' THEN messages.preview ELSE excluded.preview END,
                    reply_to = excluded.reply_to,
                    keywords = excluded.keywords,
                    importance = excluded.importance,
                    due = excluded.due,
                    gmail_labels = excluded.gmail_labels,
                    answered = excluded.answered,
                    forwarded = excluded.forwarded,
                    bcc = excluded.bcc",
            ) else {
                return;
            };
            for msg in messages {
                if insert_message_row(&mut stmt, account_id, folder_path, msg).is_err() {
                    return;
                }
            }
        }
        let _ = tx.commit();
    }

    /// Restores recorded mixed-case Message-IDs for each whitespace-delimited ID in `ids`.
    pub fn exact_msgids(&self, ids: &str) -> String {
        let mut out = Vec::new();
        for token in ids.split_whitespace() {
            let lower = token.to_ascii_lowercase();
            let from_pending = msgid_case_pending()
                .lock()
                .ok()
                .and_then(|g| g.get(&lower).cloned());
            if let Some(exact) = from_pending {
                out.push(exact);
                continue;
            }
            let from_db: Option<String> = self
                .conn
                .query_row(
                    "SELECT exact FROM msgid_case WHERE lower = ?1",
                    params![lower],
                    |row| row.get(0),
                )
                .ok();
            out.push(from_db.unwrap_or_else(|| token.to_string()));
        }
        out.join(" ")
    }

    /// Set of all cached UIDs in a folder.
    pub fn cached_uids(&self, account_id: u32, folder_path: &str) -> HashSet<u32> {
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT uid FROM messages WHERE account_id = ?1 AND folder_path = ?2")
        else {
            return HashSet::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, folder_path], |row| row.get::<_, u32>(0))
        else {
            return HashSet::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Map of cached `uid -> ts` in a folder.
    pub fn cached_uid_times(&self, account_id: u32, folder_path: &str) -> HashMap<u32, i64> {
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT uid, ts FROM messages WHERE account_id = ?1 AND folder_path = ?2")
        else {
            return HashMap::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, folder_path], |row| {
            Ok((row.get::<_, u32>(0)?, row.get::<_, i64>(1)?))
        }) else {
            return HashMap::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Cached UIDs strictly below `below_uid` in descending order, capped at `limit`.
    pub fn uids_below(
        &self,
        account_id: u32,
        folder_path: &str,
        below_uid: u32,
        limit: usize,
    ) -> Vec<u32> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT uid FROM messages
             WHERE account_id = ?1 AND folder_path = ?2 AND uid < ?3
             ORDER BY uid DESC LIMIT ?4",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(
            params![account_id, folder_path, below_uid, limit as i64],
            |row| row.get::<_, u32>(0),
        ) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Adds or removes one or more Gmail labels on a cached message case-insensitively.
    pub fn set_gmail_label(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
        labels: &[String],
        add: bool,
    ) {
        let Ok(current) = self.conn.query_row(
            "SELECT gmail_labels FROM messages
             WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
            params![account_id, folder_path, uid],
            |row| row.get::<_, String>(0),
        ) else {
            return;
        };
        let mut updated = split_labels(current);
        updated.retain(|existing| !labels.iter().any(|l| existing.eq_ignore_ascii_case(l)));
        if add {
            for label in labels {
                if !label.is_empty() {
                    updated.push(label.clone());
                }
            }
        }
        let joined = join_labels(&updated);
        let _ = self.conn.execute(
            "UPDATE messages SET gmail_labels = ?1
             WHERE account_id = ?2 AND folder_path = ?3 AND uid = ?4",
            params![joined, account_id, folder_path, uid],
        );
    }

    /// Batch-updates `gmail_labels` for rows whose serialized value changed; returns changed count.
    pub fn set_gmail_labels(
        &self,
        account_id: u32,
        folder_path: &str,
        labels: &HashMap<u32, Vec<String>>,
    ) -> usize {
        let Ok(tx) = self.conn.unchecked_transaction() else {
            return 0;
        };
        let mut changed = 0usize;
        {
            let Ok(mut stmt) = tx.prepare(
                "UPDATE messages SET gmail_labels = ?1
                 WHERE account_id = ?2 AND folder_path = ?3 AND uid = ?4 AND gmail_labels <> ?1",
            ) else {
                return 0;
            };
            for (uid, list) in labels {
                let joined = join_labels(list);
                if let Ok(n) = stmt.execute(params![joined, account_id, folder_path, uid]) {
                    changed += n;
                }
            }
        }
        let _ = tx.commit();
        changed
    }

    /// Removes cached copies sharing the same `message_id` in folders other than `from_path`/`keep_path`.
    pub fn drop_label_copies(
        &self,
        account_id: u32,
        from_path: &str,
        uids: &[u32],
        keep_path: &str,
    ) -> usize {
        let mut msg_ids: Vec<String> = Vec::new();
        for &uid in uids {
            if let Ok(mid) = self.conn.query_row(
                "SELECT message_id FROM messages
                 WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
                params![account_id, from_path, uid],
                |row| row.get::<_, String>(0),
            ) {
                if !mid.is_empty() && !msg_ids.contains(&mid) {
                    msg_ids.push(mid);
                }
            }
        }
        if msg_ids.is_empty() {
            return 0;
        }

        let mut victims: Vec<(String, u32)> = Vec::new();
        for mid in msg_ids {
            let Ok(mut stmt) = self.conn.prepare(
                "SELECT folder_path, uid FROM messages
                 WHERE account_id = ?1 AND message_id = ?2
                   AND folder_path <> ?3 AND folder_path <> ?4",
            ) else {
                continue;
            };
            let Ok(rows) = stmt.query_map(params![account_id, mid, from_path, keep_path], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
            }) else {
                continue;
            };
            for pair in rows.filter_map(Result::ok) {
                victims.push(pair);
            }
        }

        let count = victims.len();
        for (folder_path, uid) in victims {
            self.delete_message(account_id, &folder_path, uid);
        }
        count
    }

    /// Moves a cached message and its associated tables to `(dest, new_uid)`.
    pub fn relocate_message(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
        dest: &str,
        new_uid: u32,
    ) {
        for table in RELOCATE_TABLES {
            let sql = format!(
                "UPDATE OR REPLACE {table} SET folder_path = ?1, uid = ?2
                 WHERE account_id = ?3 AND folder_path = ?4 AND uid = ?5"
            );
            let _ = self
                .conn
                .execute(&sql, params![dest, new_uid, account_id, folder_path, uid]);
        }
    }

    /// Rewrites `folder_path` prefix across message/payload tables when a folder is renamed.
    pub fn rename_folder_rows(&self, account_id: u32, old: &str, new: &str) {
        let old_len = char_len(old);
        let old_prefix = format!("{old}/");
        let prefix_len = old_len + 1;
        for table in RELOCATE_TABLES {
            let sql = format!(
                "UPDATE OR REPLACE {table}
                 SET folder_path = ?1 || substr(folder_path, ?2)
                 WHERE account_id = ?3
                   AND (folder_path = ?4 OR substr(folder_path, 1, ?5) = ?6)"
            );
            let _ = self.conn.execute(
                &sql,
                params![new, old_len + 1, account_id, old, prefix_len, old_prefix],
            );
        }
    }

    /// Deletes a single cached message and its downloaded body/attachment rows.
    pub fn delete_message(&self, account_id: u32, folder_path: &str, uid: u32) {
        for table in ["messages", "bodies", "attachments", "attachments_checked"] {
            let sql = format!(
                "DELETE FROM {table} WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3"
            );
            let _ = self
                .conn
                .execute(&sql, params![account_id, folder_path, uid]);
        }
    }
}

fn insert_message_row(
    stmt: &mut rusqlite::Statement<'_>,
    account_id: u32,
    folder_path: &str,
    msg: &Message,
) -> rusqlite::Result<usize> {
    let keywords = msg.keywords.join(" ");
    let labels = join_labels(&msg.labels);
    stmt.execute(params![
        account_id,
        folder_path,
        msg.uid,
        msg.from_name,
        msg.from_addr,
        msg.to,
        msg.cc,
        msg.subject,
        msg.date,
        msg.timestamp,
        i64::from(msg.unread),
        i64::from(msg.starred),
        i64::from(msg.has_attachment),
        msg.message_id,
        msg.references,
        msg.preview,
        msg.reply_to,
        keywords,
        msg.importance.to_i64(),
        msg.due,
        labels,
        i64::from(msg.answered),
        i64::from(msg.forwarded),
        msg.bcc,
    ])
}
