// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Cached HTML bodies, sender verification records, attachment blobs, and sibling-copy lookup.

use std::fs;

use buzon_models::{Attachment, SenderCheck, SenderTrust};
use rusqlite::{params, Transaction, TransactionBehavior};

use crate::open::Cache;
use crate::schema::DOWNLOADED_TABLES;

impl Cache {
    fn sibling_copies(&self, account_id: u32, folder_path: &str, uid: u32) -> Vec<(String, u32)> {
        let Ok((message_id, from_addr, ts)) = self.conn.query_row(
            "SELECT message_id, from_addr, ts FROM messages
             WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
            params![account_id, folder_path, uid],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        ) else {
            return Vec::new();
        };
        if message_id.is_empty() {
            return Vec::new();
        }
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT folder_path, uid FROM messages
             WHERE account_id = ?1 AND message_id = ?2 AND from_addr = ?3 AND ts = ?4
               AND NOT (folder_path = ?5 AND uid = ?6)",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(
            params![account_id, message_id, from_addr, ts, folder_path, uid],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?)),
        ) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Returns `(body_bytes, attachment_bytes)` stored in the cache.
    pub fn downloaded_size(&self) -> (u64, u64) {
        let bodies: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(length(body)), 0) FROM bodies",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        let attachments: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(length(data)), 0) FROM attachments",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        (bodies.max(0) as u64, attachments.max(0) as u64)
    }

    /// Deletes cached bodies, attachments, and checked markers (all or strictly older than `before`).
    /// Returns the number of rows deleted from `bodies`.
    pub fn remove_downloaded(&self, before: Option<i64>) -> rusqlite::Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let mut removed_bodies = 0usize;
        for table in DOWNLOADED_TABLES {
            let deleted = match before {
                None => tx.execute(&format!("DELETE FROM {table}"), [])?,
                Some(ts) => tx.execute(
                    &format!(
                        "DELETE FROM {table} WHERE EXISTS (
                            SELECT 1 FROM messages m
                            WHERE m.account_id = {table}.account_id
                              AND m.folder_path = {table}.folder_path
                              AND m.uid = {table}.uid
                              AND m.ts < ?1
                        )"
                    ),
                    params![ts],
                )?,
            };
            if table == "bodies" {
                removed_bodies = deleted;
            }
        }
        tx.commit()?;
        Ok(removed_bodies)
    }

    /// Combined on-disk size in bytes of `cache.db` and `cache.db-wal`.
    pub fn file_size() -> u64 {
        let Some(base) = buzon_config::data_base() else {
            return 0;
        };
        let dir = base.join("buzon");
        let db = fs::metadata(dir.join("cache.db"))
            .map(|m| m.len())
            .unwrap_or(0);
        let wal = fs::metadata(dir.join("cache.db-wal"))
            .map(|m| m.len())
            .unwrap_or(0);
        db.saturating_add(wal)
    }

    /// Reclaims unused database pages via `VACUUM`.
    pub fn compact(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch("VACUUM")
    }

    fn load_body_direct(&self, account_id: u32, folder_path: &str, uid: u32) -> Option<String> {
        self.conn
            .query_row(
                "SELECT body FROM bodies WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
                params![account_id, folder_path, uid],
                |row| row.get(0),
            )
            .ok()
    }

    /// Loads a cached HTML body, falling back to sibling label copies when absent.
    pub fn load_body(&self, account_id: u32, folder_path: &str, uid: u32) -> Option<String> {
        if let Some(body) = self.load_body_direct(account_id, folder_path, uid) {
            return Some(body);
        }
        for (sib_folder, sib_uid) in self.sibling_copies(account_id, folder_path, uid) {
            if let Some(body) = self.load_body_direct(account_id, &sib_folder, sib_uid) {
                return Some(body);
            }
        }
        None
    }

    /// Deletes a cached HTML body (trigger removes the matching FTS5 row).
    pub fn delete_body(&self, account_id: u32, folder_path: &str, uid: u32) {
        let _ = self.conn.execute(
            "DELETE FROM bodies WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
            params![account_id, folder_path, uid],
        );
    }

    /// Atomically saves a cached HTML body and updates the `body_text` FTS5 index.
    pub fn save_body(&self, account_id: u32, folder_path: &str, uid: u32, body: &str) {
        let Ok(tx) = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate) else {
            return;
        };
        if let Some(old_rowid) = self.body_rowid(account_id, folder_path, uid) {
            let _ = tx.execute("DELETE FROM body_text WHERE rowid = ?1", params![old_rowid]);
        }
        if tx
            .execute(
                "INSERT OR REPLACE INTO bodies (account_id, folder_path, uid, body)
                 VALUES (?1, ?2, ?3, ?4)",
                params![account_id, folder_path, uid, body],
            )
            .is_err()
        {
            return;
        }
        let rowid = tx.last_insert_rowid();
        if self.index_body(rowid, body).is_err() {
            return;
        }
        let _ = tx.commit();
    }

    fn load_sender_check_direct(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
    ) -> Option<SenderCheck> {
        self.conn
            .query_row(
                "SELECT trust, summary, findings, pgp, unsubscribe, invite, label, receipt, authority, from_domain
                 FROM sender_checks
                 WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
                params![account_id, folder_path, uid],
                |row| {
                    let trust_tag: String = row.get(0)?;
                    let summary: String = row.get(1)?;
                    let findings_raw: String = row.get(2)?;
                    let _pgp_marker: String = row.get(3)?;
                    let unsubscribe_json: String = row.get(4)?;
                    let invite_json: String = row.get(5)?;
                    let label_json: String = row.get(6)?;
                    let receipt_json: String = row.get(7)?;
                    let authority: Option<String> = row.get(8)?;
                    let from_domain: String = row.get(9)?;

                    let findings = findings_raw
                        .lines()
                        .filter(|line| !line.is_empty())
                        .map(str::to_string)
                        .collect();

                    Ok(SenderCheck {
                        trust: SenderTrust::from_tag(&trust_tag),
                        summary,
                        findings,
                        pgp: None,
                        unsubscribe: serde_json::from_str(&unsubscribe_json).ok(),
                        invite: serde_json::from_str(&invite_json).ok().map(Box::new),
                        label: serde_json::from_str(&label_json).ok(),
                        receipt: serde_json::from_str(&receipt_json).ok(),
                        read: None,
                        authority,
                        from_domain,
                    })
                },
            )
            .ok()
    }

    /// Loads a cached sender verification record, falling back to sibling label copies.
    /// Note: `pgp` is always `None` on load (stored column serves only as a re-decrypt marker).
    pub fn load_sender_check(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
    ) -> Option<SenderCheck> {
        if let Some(check) = self.load_sender_check_direct(account_id, folder_path, uid) {
            return Some(check);
        }
        for (sib_folder, sib_uid) in self.sibling_copies(account_id, folder_path, uid) {
            if let Some(check) = self.load_sender_check_direct(account_id, &sib_folder, sib_uid) {
                return Some(check);
            }
        }
        None
    }

    /// Saves a sender verification record and its JSON-encoded metadata columns.
    pub fn save_sender_check(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
        check: &SenderCheck,
    ) {
        let findings = check.findings.join("\n");
        let pgp = check
            .pgp
            .as_ref()
            .and_then(|v| serde_json::to_string(v).ok())
            .unwrap_or_default();
        let unsubscribe = check
            .unsubscribe
            .as_ref()
            .and_then(|v| serde_json::to_string(v).ok())
            .unwrap_or_default();
        let invite = check
            .invite
            .as_deref()
            .and_then(|v| serde_json::to_string(v).ok())
            .unwrap_or_default();
        let label = check
            .label
            .as_ref()
            .and_then(|v| serde_json::to_string(v).ok())
            .unwrap_or_default();
        let receipt = check
            .receipt
            .as_ref()
            .and_then(|v| serde_json::to_string(v).ok())
            .unwrap_or_default();

        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO sender_checks (
                account_id, folder_path, uid, trust, summary, findings,
                pgp, unsubscribe, invite, label, receipt, authority, from_domain
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                account_id,
                folder_path,
                uid,
                check.trust.as_tag(),
                check.summary,
                findings,
                pgp,
                unsubscribe,
                invite,
                label,
                receipt,
                check.authority,
                check.from_domain,
            ],
        );
    }

    fn load_attachments_direct(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
    ) -> Vec<Attachment> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT name, data FROM attachments
             WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3
             ORDER BY idx",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, folder_path, uid], |row| {
            Ok(Attachment {
                name: row.get(0)?,
                data: row.get(1)?,
            })
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Loads cached attachments for a message, falling back to the first non-empty sibling copy.
    pub fn load_attachments(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
    ) -> Vec<Attachment> {
        let direct = self.load_attachments_direct(account_id, folder_path, uid);
        if !direct.is_empty() {
            return direct;
        }
        for (sib_folder, sib_uid) in self.sibling_copies(account_id, folder_path, uid) {
            let sib = self.load_attachments_direct(account_id, &sib_folder, sib_uid);
            if !sib.is_empty() {
                return sib;
            }
        }
        Vec::new()
    }

    /// Replaces all cached attachment blobs for a message in one transaction.
    pub fn save_attachments(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
        items: &[Attachment],
    ) {
        let Ok(tx) = self.conn.unchecked_transaction() else {
            return;
        };
        if tx
            .execute(
                "DELETE FROM attachments WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
                params![account_id, folder_path, uid],
            )
            .is_err()
        {
            return;
        }
        {
            let Ok(mut stmt) = tx.prepare(
                "INSERT INTO attachments (account_id, folder_path, uid, idx, name, data)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            ) else {
                return;
            };
            for (idx, item) in items.iter().enumerate() {
                if stmt
                    .execute(params![
                        account_id,
                        folder_path,
                        uid,
                        idx as i64,
                        item.name,
                        item.data,
                    ])
                    .is_err()
                {
                    return;
                }
            }
        }
        let _ = tx.commit();
    }

    /// Records that attachments have been inspected/downloaded for `(account_id, folder_path, uid)`.
    pub fn mark_attachments_checked(&self, account_id: u32, folder_path: &str, uid: u32) {
        let _ = self.conn.execute(
            "INSERT OR IGNORE INTO attachments_checked (account_id, folder_path, uid)
             VALUES (?1, ?2, ?3)",
            params![account_id, folder_path, uid],
        );
    }

    fn attachments_checked_direct(&self, account_id: u32, folder_path: &str, uid: u32) -> bool {
        self.conn
            .query_row(
                "SELECT 1 FROM attachments_checked
                 WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
                params![account_id, folder_path, uid],
                |_| Ok(()),
            )
            .is_ok()
    }

    /// True when attachments were already checked on this message or any sibling label copy.
    pub fn attachments_checked(&self, account_id: u32, folder_path: &str, uid: u32) -> bool {
        if self.attachments_checked_direct(account_id, folder_path, uid) {
            return true;
        }
        self.sibling_copies(account_id, folder_path, uid)
            .into_iter()
            .any(|(sib_folder, sib_uid)| {
                self.attachments_checked_direct(account_id, &sib_folder, sib_uid)
            })
    }
}
