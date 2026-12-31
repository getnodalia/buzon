// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Batched cross-folder thread-member hydration across multiple conversation groups.

use std::collections::HashMap;

use buzon_models::Message;
use rusqlite::{params, types::Value};

use crate::messages::{message_columns, message_from_row};
use crate::open::Cache;
use crate::threads::join_rowids;

const GROUP_ID_LIMIT: usize = 24;
const GROUP_MEMBER_LIMIT: usize = 100;
const IDS_PER_QUERY: usize = 500;

impl Cache {
    /// Batched equivalent of calling [`Self::messages_by_thread_ids`] for each group in `groups`,
    /// preserving per-group membership, 100-message cap, and `ts DESC` ordering.
    pub fn messages_by_thread_groups(
        &self,
        account_id: u32,
        groups: &[&[String]],
    ) -> Vec<Vec<(String, Message)>> {
        let mut out: Vec<Vec<(String, Message)>> = vec![Vec::new(); groups.len()];
        if groups.is_empty() {
            return out;
        }

        let mut owners: HashMap<&str, Vec<usize>> = HashMap::new();
        for (group_idx, ids) in groups.iter().enumerate() {
            for id in ids
                .iter()
                .map(String::as_str)
                .filter(|id| !id.is_empty())
                .take(GROUP_ID_LIMIT)
            {
                let list = owners.entry(id).or_default();
                if !list.contains(&group_idx) {
                    list.push(group_idx);
                }
            }
        }
        if owners.is_empty() {
            return out;
        }

        let unique_ids: Vec<&str> = owners.keys().copied().collect();
        let mut row_groups: HashMap<i64, Vec<usize>> = HashMap::new();

        // Pass 1: chunked indexed own-ID lookup.
        for chunk in unique_ids.chunks(IDS_PER_QUERY) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql = format!(
                "SELECT rowid, message_id FROM messages
                 WHERE account_id = ? AND message_id IN ({placeholders})"
            );
            let mut values: Vec<Value> = Vec::with_capacity(chunk.len() + 1);
            values.push(Value::Integer(i64::from(account_id)));
            for &id in chunk {
                values.push(Value::Text(id.to_string()));
            }
            let mut stmt = match self.conn.prepare(&sql) {
                Ok(s) => s,
                Err(err) => {
                    tracing::warn!("messages_by_thread_groups own-id prepare failed: {err}");
                    return vec![Vec::new(); groups.len()];
                }
            };
            let rows = match stmt.query_map(rusqlite::params_from_iter(values.iter()), |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            }) {
                Ok(r) => r,
                Err(err) => {
                    tracing::warn!("messages_by_thread_groups own-id query failed: {err}");
                    return vec![Vec::new(); groups.len()];
                }
            };
            for (rowid, mid) in rows.filter_map(Result::ok) {
                if let Some(group_list) = owners.get(mid.as_str()) {
                    let entry = row_groups.entry(rowid).or_default();
                    for &g in group_list {
                        if !entry.contains(&g) {
                            entry.push(g);
                        }
                    }
                }
            }
        }

        // Pass 2: single whole-token references_ scan for this account.
        {
            let mut stmt = match self.conn.prepare_cached(
                "SELECT rowid, references_ FROM messages WHERE account_id = ?1 AND references_ <> ''",
            ) {
                Ok(s) => s,
                Err(err) => {
                    tracing::warn!("messages_by_thread_groups refs prepare failed: {err}");
                    return vec![Vec::new(); groups.len()];
                }
            };
            let rows = match stmt.query_map(params![account_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            }) {
                Ok(r) => r,
                Err(err) => {
                    tracing::warn!("messages_by_thread_groups refs query failed: {err}");
                    return vec![Vec::new(); groups.len()];
                }
            };
            for (rowid, refs) in rows.filter_map(Result::ok) {
                for token in refs.split_whitespace() {
                    if let Some(group_list) = owners.get(token) {
                        let entry = row_groups.entry(rowid).or_default();
                        for &g in group_list {
                            if !entry.contains(&g) {
                                entry.push(g);
                            }
                        }
                    }
                }
            }
        }

        if row_groups.is_empty() {
            return out;
        }

        let sql = format!(
            "SELECT rowid, folder_path, {} FROM messages WHERE rowid IN ({}) ORDER BY ts DESC",
            message_columns(),
            join_rowids(row_groups.keys().copied())
        );
        let mut stmt = match self.conn.prepare(&sql) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("messages_by_thread_groups hydrate prepare failed: {err}");
                return vec![Vec::new(); groups.len()];
            }
        };
        let mut rows = match stmt.query([]) {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!("messages_by_thread_groups hydrate query failed: {err}");
                return vec![Vec::new(); groups.len()];
            }
        };

        while let Ok(Some(row)) = rows.next() {
            let Ok(rowid) = row.get::<_, i64>(0) else {
                continue;
            };
            let Some(group_indices) = row_groups.get(&rowid) else {
                continue;
            };
            let eligible: Vec<usize> = group_indices
                .iter()
                .copied()
                .filter(|&g| out[g].len() < GROUP_MEMBER_LIMIT)
                .collect();
            if eligible.is_empty() {
                continue;
            }
            let Ok(folder_path) = row.get::<_, String>(1) else {
                continue;
            };
            let Ok(msg) = message_from_row(row, 2, account_id, 0) else {
                continue;
            };
            for (idx, group_idx) in eligible.iter().copied().enumerate() {
                if idx + 1 == eligible.len() {
                    out[group_idx].push((folder_path, msg));
                    break;
                }
                out[group_idx].push((folder_path.clone(), msg.clone()));
            }
        }

        out
    }
}
