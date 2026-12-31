// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Message flags, server keywords, and local tag overrides.

use std::collections::HashMap;

use buzon_models::Message;
use rusqlite::params;

use crate::messages::{split_keywords, KEYWORDS_COL};
use crate::open::Cache;

impl Cache {
    /// Updates the cached unread flag of a message.
    pub fn set_unread(&self, account_id: u32, folder_path: &str, uid: u32, unread: bool) {
        let _ = self.conn.execute(
            "UPDATE messages SET unread = ?1 WHERE account_id = ?2 AND folder_path = ?3 AND uid = ?4",
            params![i64::from(unread), account_id, folder_path, uid],
        );
    }

    /// Updates the cached `has_attachment` flag of a message.
    pub fn set_has_attachment(&self, account_id: u32, folder_path: &str, uid: u32, has: bool) {
        let _ = self.conn.execute(
            "UPDATE messages SET has_attachment = ?1 WHERE account_id = ?2 AND folder_path = ?3 AND uid = ?4",
            params![i64::from(has), account_id, folder_path, uid],
        );
    }

    /// Marks every cached message in `folder_path` as read.
    pub fn mark_folder_read(&self, account_id: u32, folder_path: &str) {
        let _ = self.conn.execute(
            "UPDATE messages SET unread = 0 WHERE account_id = ?1 AND folder_path = ?2",
            params![account_id, folder_path],
        );
    }

    /// Updates the cached starred flag of a message.
    pub fn set_starred(&self, account_id: u32, folder_path: &str, uid: u32, starred: bool) {
        let _ = self.conn.execute(
            "UPDATE messages SET starred = ?1 WHERE account_id = ?2 AND folder_path = ?3 AND uid = ?4",
            params![i64::from(starred), account_id, folder_path, uid],
        );
    }

    /// Sets either `forwarded = 1` or `answered = 1` on a cached message.
    pub fn set_answered(&self, account_id: u32, folder_path: &str, uid: u32, forwarded: bool) {
        let sql = if forwarded {
            "UPDATE messages SET forwarded = 1 WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3"
        } else {
            "UPDATE messages SET answered = 1 WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3"
        };
        let _ = self
            .conn
            .execute(sql, params![account_id, folder_path, uid]);
    }

    /// Returns `(uid, starred, unread)` for all cached messages in a folder.
    pub fn flag_states(&self, account_id: u32, folder_path: &str) -> Vec<(u32, bool, bool)> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT uid, starred, unread FROM messages WHERE account_id = ?1 AND folder_path = ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, folder_path], |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, i64>(1)? != 0,
                row.get::<_, i64>(2)? != 0,
            ))
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Returns `(answered, forwarded)` for a cached message, defaulting to `(false, false)`.
    pub fn answer_state(&self, account_id: u32, folder_path: &str, uid: u32) -> (bool, bool) {
        self.conn
            .query_row(
                "SELECT answered, forwarded FROM messages
                 WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
                params![account_id, folder_path, uid],
                |row| Ok((row.get::<_, i64>(0)? != 0, row.get::<_, i64>(1)? != 0)),
            )
            .unwrap_or((false, false))
    }

    /// Adds or removes a server keyword on a cached message; returns true if the row existed.
    pub fn set_keyword(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
        keyword: &str,
        add: bool,
    ) -> bool {
        let Ok(existing) = self.conn.query_row(
            "SELECT keywords FROM messages
             WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
            params![account_id, folder_path, uid],
            |row| row.get::<_, String>(0),
        ) else {
            return false;
        };
        let mut list = split_keywords(existing);
        list.retain(|k| !k.eq_ignore_ascii_case(keyword));
        if add {
            list.push(keyword.to_string());
        }
        let joined = list.join(" ");
        self.conn
            .execute(
                "UPDATE messages SET keywords = ?1
                 WHERE account_id = ?2 AND folder_path = ?3 AND uid = ?4",
                params![joined, account_id, folder_path, uid],
            )
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    /// UIDs in `folder_path` carrying server keyword `keyword` (ASCII case-insensitive whole token).
    pub fn uids_with_keyword(&self, account_id: u32, folder_path: &str, keyword: &str) -> Vec<u32> {
        let needle = format!(" {} ", keyword.to_ascii_lowercase());
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT uid FROM messages
             WHERE account_id = ?1 AND folder_path = ?2
               AND instr(' ' || lower(keywords) || ' ', ?3) > 0",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, folder_path, needle], |row| {
            row.get::<_, u32>(0)
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Server-side keywords stored on a single cached message.
    pub fn keywords_of(&self, account_id: u32, folder_path: &str, uid: u32) -> Vec<String> {
        self.conn
            .query_row(
                "SELECT keywords FROM messages
                 WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
                params![account_id, folder_path, uid],
                |row| row.get::<_, String>(0),
            )
            .map(split_keywords)
            .unwrap_or_default()
    }

    /// Adds or removes a local tag bound to `(account_id, message_id)`.
    pub fn set_local_tag(&self, account_id: u32, message_id: &str, keyword: &str, add: bool) {
        if message_id.is_empty() {
            return;
        }
        if add {
            let _ = self.conn.execute(
                "INSERT OR IGNORE INTO local_tags (account_id, message_id, keyword)
                 VALUES (?1, ?2, ?3)",
                params![account_id, message_id, keyword],
            );
        } else {
            let _ = self.conn.execute(
                "DELETE FROM local_tags
                 WHERE account_id = ?1 AND message_id = ?2 AND lower(keyword) = lower(?3)",
                params![account_id, message_id, keyword],
            );
        }
    }

    /// Merges locally stored tags into `messages` in place by matching non-empty `message_id`.
    pub fn apply_local_tags(&self, account_id: u32, messages: &mut [Message]) {
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT message_id, keyword FROM local_tags WHERE account_id = ?1")
        else {
            return;
        };
        let Ok(rows) = stmt.query_map(params![account_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }) else {
            return;
        };
        let mut by_mid: HashMap<String, Vec<String>> = HashMap::new();
        for (mid, kw) in rows.filter_map(Result::ok) {
            by_mid.entry(mid).or_default().push(kw);
        }
        if by_mid.is_empty() {
            return;
        }
        for msg in messages {
            if msg.message_id.is_empty() {
                continue;
            }
            if let Some(tags) = by_mid.get(&msg.message_id) {
                for kw in tags {
                    if !msg.has_keyword(kw) {
                        msg.keywords.push(kw.clone());
                    }
                }
            }
        }
    }

    /// Counts cached messages in `account_id` carrying `keyword` (server or local tag).
    pub fn count_with_keyword(&self, account_id: u32, keyword: &str) -> usize {
        let needle = format!(" {} ", keyword.to_ascii_lowercase());
        let sql = format!(
            "SELECT COUNT(*) FROM messages
             WHERE account_id = ?1 AND instr(' ' || lower({KEYWORDS_COL}) || ' ', ?2) > 0"
        );
        self.conn
            .query_row(&sql, params![account_id, needle], |row| {
                row.get::<_, i64>(0)
            })
            .map(|n| n.max(0) as usize)
            .unwrap_or(0)
    }
}
