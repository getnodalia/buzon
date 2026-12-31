// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Prefetched raw draft and template RFC 5322 byte cache.

use rusqlite::{params, types::Value};

use crate::open::Cache;

impl Cache {
    /// Returns cached raw draft bytes only when all 5 coordinates `(account_id, folder_path, uid, message_id, ts)` match.
    pub fn load_draft_copy(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
        message_id: &str,
        ts: i64,
    ) -> Option<Vec<u8>> {
        self.conn
            .query_row(
                "SELECT raw FROM draft_copies
                 WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3
                   AND message_id = ?4 AND ts = ?5",
                params![account_id, folder_path, uid, message_id, ts],
                |row| row.get(0),
            )
            .ok()
    }

    /// Lists `(uid, message_id, ts)` of all cached draft copies in a folder.
    pub fn draft_copies_in(&self, account_id: u32, folder_path: &str) -> Vec<(u32, String, i64)> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT uid, message_id, ts FROM draft_copies
             WHERE account_id = ?1 AND folder_path = ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, folder_path], |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Stores or replaces prefetched raw draft bytes for a message.
    pub fn save_draft_copy(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
        message_id: &str,
        ts: i64,
        raw: &[u8],
    ) {
        if let Err(err) = self.conn.execute(
            "INSERT OR REPLACE INTO draft_copies (account_id, folder_path, uid, message_id, ts, raw)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![account_id, folder_path, uid, message_id, ts, raw],
        ) {
            tracing::warn!("save_draft_copy failed: {err}");
        }
    }

    /// Deletes cached draft copies in a folder whose UID is no longer present in `kept`.
    pub fn prune_draft_copies(&self, account_id: u32, folder_path: &str, kept: &[u32]) {
        if kept.is_empty() {
            let _ = self.conn.execute(
                "DELETE FROM draft_copies WHERE account_id = ?1 AND folder_path = ?2",
                params![account_id, folder_path],
            );
            return;
        }
        let placeholders = vec!["?"; kept.len()].join(", ");
        let sql = format!(
            "DELETE FROM draft_copies
             WHERE account_id = ? AND folder_path = ? AND uid NOT IN ({placeholders})"
        );
        let mut values: Vec<Value> = Vec::with_capacity(kept.len() + 2);
        values.push(Value::Integer(i64::from(account_id)));
        values.push(Value::Text(folder_path.to_string()));
        for &uid in kept {
            values.push(Value::Integer(i64::from(uid)));
        }
        let _ = self
            .conn
            .execute(&sql, rusqlite::params_from_iter(values.iter()));
    }
}
