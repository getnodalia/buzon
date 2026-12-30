// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Outbound send queue persistence.

use std::time::{SystemTime, UNIX_EPOCH};

use buzon_models::OutboxItem;
use rusqlite::params;

use crate::open::Cache;

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Cache {
    /// Queues an outbound message in `outbox` with `attempts = 1` and returns its assigned row ID.
    #[allow(clippy::too_many_arguments)]
    pub fn queue_outbox(
        &self,
        account_id: u32,
        from_addr: &str,
        rcpts: &[String],
        recipients: &str,
        subject: &str,
        preview: &str,
        raw: &[u8],
        sent_path: Option<&str>,
        error: &str,
        send_at: Option<i64>,
    ) -> Option<u32> {
        self.queue_outbox_at(
            account_id,
            from_addr,
            rcpts,
            recipients,
            subject,
            preview,
            raw,
            sent_path,
            error,
            send_at,
            now_unix(),
        )
    }

    /// Deterministic variant of [`Self::queue_outbox`] with an explicit `queued_at` timestamp.
    #[allow(clippy::too_many_arguments)]
    pub fn queue_outbox_at(
        &self,
        account_id: u32,
        from_addr: &str,
        rcpts: &[String],
        recipients: &str,
        subject: &str,
        preview: &str,
        raw: &[u8],
        sent_path: Option<&str>,
        error: &str,
        send_at: Option<i64>,
        queued_at: i64,
    ) -> Option<u32> {
        let joined_rcpts = rcpts.join("\n");
        match self.conn.execute(
            "INSERT INTO outbox (
                account_id, from_addr, rcpts, recipients, subject, preview,
                raw, sent_path, queued_at, attempts, last_error, send_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, ?10, ?11)",
            params![
                account_id,
                from_addr,
                joined_rcpts,
                recipients,
                subject,
                preview,
                raw,
                sent_path,
                queued_at,
                error,
                send_at,
            ],
        ) {
            Ok(_) => Some(self.conn.last_insert_rowid() as u32),
            Err(err) => {
                tracing::warn!("queue_outbox failed: {err}");
                None
            }
        }
    }

    /// Records the source message coordinates forwarded by a queued outbox item.
    pub fn set_outbox_forwards(&self, id: u32, forwards: &str) {
        let _ = self.conn.execute(
            "UPDATE outbox SET forwards = ?1 WHERE id = ?2",
            params![forwards, id],
        );
    }

    /// Lists queued outbound items for `account_id`, oldest first (`queued_at ASC, id ASC`).
    pub fn outbox_items(&self, account_id: u32) -> Vec<OutboxItem> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, account_id, from_addr, rcpts, recipients, subject, preview,
                    raw, sent_path, queued_at, attempts, last_error, send_at, forwards
             FROM outbox
             WHERE account_id = ?1
             ORDER BY queued_at, id",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id], |row| {
            let rcpts_raw: String = row.get(3)?;
            Ok(OutboxItem {
                id: row.get(0)?,
                account_id: row.get(1)?,
                from_addr: row.get(2)?,
                rcpts: rcpts_raw.lines().map(str::to_string).collect(),
                recipients: row.get(4)?,
                subject: row.get(5)?,
                preview: row.get(6)?,
                raw: row.get(7)?,
                sent_path: row.get(8)?,
                queued_at: row.get(9)?,
                attempts: row.get(10)?,
                last_error: row.get(11)?,
                send_at: row.get(12)?,
                forwards: row.get(13)?,
                status: String::new(),
            })
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Removes a delivered or discarded outbox item.
    pub fn delete_outbox(&self, id: u32) {
        let _ = self
            .conn
            .execute("DELETE FROM outbox WHERE id = ?1", params![id]);
    }

    /// Increments delivery attempts and stores the latest failure message for an outbox item.
    pub fn record_outbox_failure(&self, id: u32, error: &str) {
        let _ = self.conn.execute(
            "UPDATE outbox SET attempts = attempts + 1, last_error = ?2 WHERE id = ?1",
            params![id, error],
        );
    }
}
