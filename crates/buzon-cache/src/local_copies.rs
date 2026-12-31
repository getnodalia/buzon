// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! "On This Computer" local archival copy ledger.

use rusqlite::params;

use crate::open::Cache;

/// Copy ledger key: `(message_id, folder_path, uid)`.
pub type CopyKey = (String, String, u32);

/// SQL predicate on `messages m` matching rows already backed up in `local_copies`.
pub(crate) const COPIED: &str = "EXISTS (
    SELECT 1 FROM local_copies c
    WHERE c.account_id = m.account_id
      AND ((m.message_id != '' AND c.message_id = m.message_id)
           OR (m.message_id = '' AND c.message_id = '' AND c.folder_path = m.folder_path AND c.uid = m.uid))
)";

fn normalize_key(key: &CopyKey) -> (&str, &str, u32) {
    if key.0.is_empty() {
        ("", key.1.as_str(), key.2)
    } else {
        (key.0.as_str(), "", 0)
    }
}

impl Cache {
    /// Marks a single message as copied to the local Maildir archive.
    pub fn note_local_copy(&self, account_id: u32, key: &CopyKey) {
        self.note_local_copies(account_id, std::slice::from_ref(key));
    }

    /// Marks a batch of messages as copied to the local Maildir archive in one transaction.
    pub fn note_local_copies(&self, account_id: u32, keys: &[CopyKey]) {
        if keys.is_empty() {
            return;
        }
        let tx = match self.conn.unchecked_transaction() {
            Ok(tx) => tx,
            Err(err) => {
                tracing::warn!("note_local_copies begin failed: {err}");
                return;
            }
        };
        {
            let mut stmt = match tx.prepare(
                "INSERT OR IGNORE INTO local_copies (account_id, message_id, folder_path, uid)
                 VALUES (?1, ?2, ?3, ?4)",
            ) {
                Ok(stmt) => stmt,
                Err(err) => {
                    tracing::warn!("note_local_copies prepare failed: {err}");
                    return;
                }
            };
            for key in keys {
                let (mid, folder, uid) = normalize_key(key);
                if let Err(err) = stmt.execute(params![account_id, mid, folder, uid]) {
                    tracing::warn!("note_local_copies insert failed: {err}");
                }
            }
        }
        if let Err(err) = tx.commit() {
            tracing::warn!("note_local_copies commit failed: {err}");
        }
    }

    /// True when the normalized key already exists in `local_copies` for `account_id`.
    pub fn is_local_copy(&self, account_id: u32, key: &CopyKey) -> bool {
        let (mid, folder, uid) = normalize_key(key);
        self.conn
            .query_row(
                "SELECT 1 FROM local_copies
                 WHERE account_id = ?1 AND message_id = ?2 AND folder_path = ?3 AND uid = ?4",
                params![account_id, mid, folder, uid],
                |_| Ok(()),
            )
            .is_ok()
    }

    /// Counts entries recorded in `local_copies` for `account_id`.
    pub fn local_copy_count(&self, account_id: u32) -> usize {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM local_copies WHERE account_id = ?1",
                params![account_id],
                |row| row.get::<_, i64>(0),
            )
            .map(|n| n.max(0) as usize)
            .unwrap_or(0)
    }

    /// Reads `(unread, starred, message_id)` for a single cached message.
    pub fn message_state(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
    ) -> Option<(bool, bool, String)> {
        self.conn
            .query_row(
                "SELECT unread, starred, message_id FROM messages
                 WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
                params![account_id, folder_path, uid],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)? != 0,
                        row.get::<_, i64>(1)? != 0,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .ok()
    }
}
