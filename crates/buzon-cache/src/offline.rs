// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Offline download queues, local-copy pending counts, and retention pruning.

use std::collections::HashSet;

use rusqlite::types::Value;

use crate::local_copies::COPIED;
use crate::open::Cache;
use crate::schema::DOWNLOADED_TABLES;

const PLACE_ORDER: &str = "CASE \
    WHEN upper(m.folder_path) = 'INBOX' THEN 0 \
    WHEN m.folder_path LIKE '%All Mail' OR m.folder_path LIKE '%Starred' OR m.folder_path LIKE '%Important' THEN 2 \
    ELSE 1 END";

fn kept_in(table: &str) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM {table} t \
          WHERE t.account_id = m.account_id AND t.folder_path = m.folder_path AND t.uid = m.uid) \
         OR (m.message_id != '' AND EXISTS ( \
             SELECT 1 FROM messages s INDEXED BY messages_by_message_id \
             JOIN {table} t ON t.account_id = s.account_id AND t.folder_path = s.folder_path AND t.uid = s.uid \
             WHERE s.message_id = m.message_id AND s.account_id = m.account_id \
               AND s.from_addr = m.from_addr AND s.ts = m.ts)))"
    )
}

impl Cache {
    /// Lists `(folder_path, uid)` needing offline body/attachment downloads or local archival copies,
    /// deduplicated across sibling copies with INBOX preferred over regular and catch-all folders.
    pub fn offline_missing(
        &self,
        account_id: u32,
        since: Option<i64>,
        attachments: bool,
        copy: bool,
        skip: &[String],
        limit: usize,
    ) -> Vec<(String, u32)> {
        if (since.is_none() && !copy) || limit == 0 {
            return Vec::new();
        }

        let bodies_kept = kept_in("bodies");
        let missing = if attachments {
            let att_kept = kept_in("attachments_checked");
            format!("(NOT {bodies_kept} OR (m.has_attachment = 1 AND NOT {att_kept}))")
        } else {
            format!("NOT {bodies_kept}")
        };

        let mut values: Vec<Value> = vec![Value::Integer(i64::from(account_id))];

        let wanted = match (since, copy) {
            (Some(ts), true) => {
                values.push(Value::Integer(ts));
                format!("((m.ts >= ? AND {missing}) OR NOT {COPIED})")
            }
            (Some(ts), false) => {
                values.push(Value::Integer(ts));
                format!("(m.ts >= ? AND {missing})")
            }
            (None, true) => format!("NOT {COPIED}"),
            (None, false) => unreachable!(),
        };

        let skip_clause = if skip.is_empty() {
            String::new()
        } else {
            let placeholders = vec!["?"; skip.len()].join(", ");
            for path in skip {
                values.push(Value::Text(path.clone()));
            }
            format!(" AND m.folder_path NOT IN ({placeholders})")
        };

        values.push(Value::Integer(limit as i64));

        let sql = format!(
            "SELECT m.folder_path, m.uid, m.message_id, m.from_addr, m.ts
             FROM messages m
             WHERE m.account_id = ?
               AND {wanted}
               {skip_clause}
               AND m.folder_path IN (SELECT f.path FROM folders f WHERE f.account_id = m.account_id)
             ORDER BY m.ts DESC, {PLACE_ORDER}
             LIMIT ?"
        );

        let mut stmt = match self.conn.prepare(&sql) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("offline_missing prepare failed: {err}");
                return Vec::new();
            }
        };
        let rows = match stmt.query_map(rusqlite::params_from_iter(values.iter()), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, u32>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
            ))
        }) {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!("offline_missing query failed: {err}");
                return Vec::new();
            }
        };

        let mut seen: HashSet<(String, String, i64)> = HashSet::new();
        let mut out = Vec::new();
        for (folder_path, uid, message_id, from_addr, ts) in rows.filter_map(Result::ok) {
            if !message_id.is_empty() && !seen.insert((message_id, from_addr, ts)) {
                continue;
            }
            out.push((folder_path, uid));
        }
        out
    }

    /// Counts distinct messages in listed, non-skipped folders not yet backed up in `local_copies`.
    pub fn local_copy_pending(&self, account_id: u32, skip: &[String]) -> usize {
        let mut values: Vec<Value> = vec![Value::Integer(i64::from(account_id))];
        let skip_clause = if skip.is_empty() {
            String::new()
        } else {
            let placeholders = vec!["?"; skip.len()].join(", ");
            for path in skip {
                values.push(Value::Text(path.clone()));
            }
            format!(" AND m.folder_path NOT IN ({placeholders})")
        };

        let sql = format!(
            "SELECT COUNT(DISTINCT CASE WHEN m.message_id = '' \
                 THEN m.folder_path || char(10) || m.uid ELSE m.message_id END) \
             FROM messages m \
             WHERE m.account_id = ? \
               {skip_clause} \
               AND m.folder_path IN (SELECT f.path FROM folders f WHERE f.account_id = m.account_id) \
               AND NOT {COPIED}"
        );
        self.conn
            .query_row(&sql, rusqlite::params_from_iter(values.iter()), |row| {
                row.get::<_, i64>(0)
            })
            .map(|n| n.max(0) as usize)
            .unwrap_or(0)
    }

    /// Evicts cached bodies and attachments older than `before`, while sparing each account in `keep`
    /// back to `since.min(before)`. Returns the number of rows deleted from `bodies`.
    pub fn remove_downloaded_sparing(
        &self,
        before: i64,
        keep: &[(u32, i64)],
    ) -> rusqlite::Result<usize> {
        let mut values: Vec<Value> = Vec::with_capacity(keep.len() * 2 + 1);
        let cutoff_expr = if keep.is_empty() {
            values.push(Value::Integer(before));
            "?".to_string()
        } else {
            let mut expr = String::from("CASE m.account_id");
            for &(account_id, since) in keep {
                expr.push_str(" WHEN ? THEN ?");
                values.push(Value::Integer(i64::from(account_id)));
                values.push(Value::Integer(since.min(before)));
            }
            expr.push_str(" ELSE ? END");
            values.push(Value::Integer(before));
            expr
        };

        let tx = self.conn.unchecked_transaction()?;
        let mut removed_bodies = 0usize;
        for table in DOWNLOADED_TABLES {
            let sql = format!(
                "DELETE FROM {table} WHERE EXISTS (
                    SELECT 1 FROM messages m
                    WHERE m.account_id = {table}.account_id
                      AND m.folder_path = {table}.folder_path
                      AND m.uid = {table}.uid
                      AND m.ts < {cutoff_expr}
                )"
            );
            let deleted = tx.execute(&sql, rusqlite::params_from_iter(values.iter()))?;
            if table == "bodies" {
                removed_bodies = deleted;
            }
        }
        tx.commit()?;
        Ok(removed_bodies)
    }
}
