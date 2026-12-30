// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Cross-folder header-based thread lookup, summaries, and reference/label backfill watermarks.

use std::collections::{HashMap, HashSet};

use buzon_models::{FolderKind, Message, ThreadLatest, ThreadSummary};
use rusqlite::{params, types::Value};

use crate::messages::{message_columns, message_from_row};
use crate::open::Cache;

const THREAD_ID_LIMIT: usize = 24;
const THREAD_MEMBER_LIMIT: usize = 100;
const THREAD_COUNT_ID_LIMIT: usize = 256;
const THREAD_COUNT_ROW_LIMIT: i64 = 5_000;

pub(crate) fn join_rowids(rowids: impl IntoIterator<Item = i64>) -> String {
    let mut out = String::new();
    for (idx, rowid) in rowids.into_iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        use std::fmt::Write;
        let _ = write!(&mut out, "{rowid}");
    }
    out
}

fn collect_matching_rowids(
    conn: &rusqlite::Connection,
    account_id: u32,
    wanted: &[&str],
) -> Vec<i64> {
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut rowids: HashSet<i64> = HashSet::new();

    // Pass 1: indexed lookup on message_id.
    let placeholders = vec!["?"; wanted.len()].join(", ");
    let sql = format!(
        "SELECT rowid FROM messages WHERE account_id = ? AND message_id IN ({placeholders})"
    );
    let mut values: Vec<Value> = Vec::with_capacity(wanted.len() + 1);
    values.push(Value::Integer(i64::from(account_id)));
    for &id in wanted {
        values.push(Value::Text(id.to_string()));
    }
    if let Ok(mut stmt) = conn.prepare(&sql) {
        if let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(values.iter()), |row| {
            row.get::<_, i64>(0)
        }) {
            for rowid in rows.filter_map(Result::ok) {
                rowids.insert(rowid);
            }
        }
    }

    // Pass 2: exact whole-token scan over non-empty references_ for this account.
    let wanted_set: HashSet<&str> = wanted.iter().copied().collect();
    if let Ok(mut stmt) = conn.prepare_cached(
        "SELECT rowid, references_ FROM messages WHERE account_id = ?1 AND references_ <> ''",
    ) {
        if let Ok(rows) = stmt.query_map(params![account_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        }) {
            for (rowid, refs) in rows.filter_map(Result::ok) {
                if refs.split_whitespace().any(|tok| wanted_set.contains(tok)) {
                    rowids.insert(rowid);
                }
            }
        }
    }

    rowids.into_iter().collect()
}

impl Cache {
    /// Finds up to 100 messages across all folders in `account_id` matching any of `ids`
    /// by `message_id` or whole-token `references_`, newest first (`ts DESC`).
    pub fn messages_by_thread_ids(
        &self,
        account_id: u32,
        ids: &[String],
    ) -> Vec<(String, Message)> {
        let wanted: Vec<&str> = ids
            .iter()
            .map(String::as_str)
            .filter(|id| !id.is_empty())
            .take(THREAD_ID_LIMIT)
            .collect();
        if wanted.is_empty() {
            return Vec::new();
        }
        let rowids = collect_matching_rowids(&self.conn, account_id, &wanted);
        if rowids.is_empty() {
            return Vec::new();
        }
        let sql = format!(
            "SELECT folder_path, {} FROM messages WHERE rowid IN ({}) ORDER BY ts DESC LIMIT ?1",
            message_columns(),
            join_rowids(rowids)
        );
        let mut stmt = match self.conn.prepare(&sql) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("messages_by_thread_ids prepare failed: {err}");
                return Vec::new();
            }
        };
        let rows = match stmt.query_map(params![THREAD_MEMBER_LIMIT as i64], |row| {
            let folder_path: String = row.get(0)?;
            let msg = message_from_row(row, 1, account_id, 0)?;
            Ok((folder_path, msg))
        }) {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!("messages_by_thread_ids query failed: {err}");
                return Vec::new();
            }
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Computes cross-folder thread counts and latest visible metadata for a batch of thread groups.
    pub fn thread_summaries(
        &self,
        account_id: u32,
        groups: &[(String, Vec<String>)],
    ) -> Vec<(String, ThreadSummary)> {
        let mut wanted: Vec<&str> = Vec::new();
        let mut wanted_seen: HashSet<&str> = HashSet::new();
        let mut owners: HashMap<&str, Vec<usize>> = HashMap::new();

        for (group_idx, (_, ids)) in groups.iter().enumerate() {
            for id in ids {
                if id.is_empty() {
                    continue;
                }
                let id_str = id.as_str();
                if wanted_seen.contains(id_str) {
                    let list = owners.entry(id_str).or_default();
                    if !list.contains(&group_idx) {
                        list.push(group_idx);
                    }
                } else if wanted.len() < THREAD_COUNT_ID_LIMIT {
                    wanted_seen.insert(id_str);
                    wanted.push(id_str);
                    owners.entry(id_str).or_default().push(group_idx);
                }
            }
        }
        if wanted.is_empty() {
            return Vec::new();
        }

        let rowids = collect_matching_rowids(&self.conn, account_id, &wanted);
        if rowids.is_empty() {
            return Vec::new();
        }

        let folders = self.load_folders(account_id);
        let hidden: HashSet<String> = folders
            .iter()
            .filter(|f| {
                matches!(
                    f.kind,
                    FolderKind::Trash | FolderKind::Junk | FolderKind::Templates
                )
            })
            .map(|f| f.path.clone())
            .collect();
        let unsent: HashSet<String> = folders
            .iter()
            .filter(|f| f.kind == FolderKind::Drafts)
            .map(|f| f.path.clone())
            .collect();

        let sql = format!(
            "SELECT folder_path, message_id, references_, from_name, from_addr, preview, date, ts
             FROM messages
             WHERE rowid IN ({})
             ORDER BY ts DESC
             LIMIT ?1",
            join_rowids(rowids)
        );
        let mut stmt = match self.conn.prepare(&sql) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("thread_summaries prepare failed: {err}");
                return Vec::new();
            }
        };
        let rows = match stmt.query_map(params![THREAD_COUNT_ROW_LIMIT], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, i64>(7)?,
            ))
        }) {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!("thread_summaries query failed: {err}");
                return Vec::new();
            }
        };

        struct Accum {
            seen_ids: HashSet<String>,
            anonymous: usize,
            latest: Option<ThreadLatest>,
        }
        let mut accums: Vec<Accum> = (0..groups.len())
            .map(|_| Accum {
                seen_ids: HashSet::new(),
                anonymous: 0,
                latest: None,
            })
            .collect();

        let mut matched_groups: Vec<usize> = Vec::new();
        for (folder_path, message_id, references, from_name, from_addr, preview, date, ts) in
            rows.filter_map(Result::ok)
        {
            if hidden.contains(&folder_path) {
                continue;
            }
            matched_groups.clear();
            if !message_id.is_empty() {
                if let Some(list) = owners.get(message_id.as_str()) {
                    for &idx in list {
                        if !matched_groups.contains(&idx) {
                            matched_groups.push(idx);
                        }
                    }
                }
            }
            for token in references.split_whitespace() {
                if let Some(list) = owners.get(token) {
                    for &idx in list {
                        if !matched_groups.contains(&idx) {
                            matched_groups.push(idx);
                        }
                    }
                }
            }
            if matched_groups.is_empty() {
                continue;
            }
            let can_be_latest = !unsent.contains(&folder_path);
            for &group_idx in &matched_groups {
                let acc = &mut accums[group_idx];
                if message_id.is_empty() {
                    acc.anonymous += 1;
                } else {
                    acc.seen_ids.insert(message_id.clone());
                }
                if can_be_latest && acc.latest.is_none() {
                    acc.latest = Some(ThreadLatest {
                        from_name: from_name.clone(),
                        from_addr: from_addr.clone(),
                        preview: preview.clone(),
                        timestamp: ts,
                        date: date.clone(),
                    });
                }
            }
        }

        let mut out = Vec::new();
        for ((tag, _), acc) in groups.iter().zip(accums) {
            let count = acc.seen_ids.len() + acc.anonymous;
            if count > 0 {
                out.push((
                    tag.clone(),
                    ThreadSummary {
                        count,
                        latest: acc.latest,
                        members: Vec::new(),
                    },
                ));
            }
        }
        out
    }

    /// Lists replies below `below_uid` that carry 0 or 1 reference token and need header backfill.
    pub fn uids_needing_references(
        &self,
        account_id: u32,
        folder_path: &str,
        below_uid: u32,
        limit: usize,
    ) -> Vec<(u32, String)> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT uid, references_ FROM messages
             WHERE account_id = ?1 AND folder_path = ?2 AND uid < ?3
               AND instr(trim(references_), ' ') = 0
               AND (references_ <> ''
                    OR subject LIKE 'Re:%' OR subject LIKE 'Fwd:%'
                    OR subject LIKE 'Fw:%' OR subject LIKE 'Aw:%' OR subject LIKE 'Sv:%')
             ORDER BY uid DESC LIMIT ?4",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(
            params![account_id, folder_path, below_uid, limit as i64],
            |row| Ok((row.get::<_, u32>(0)?, row.get::<_, String>(1)?)),
        ) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Updates a message's cached `references_` column.
    pub fn set_references(&self, account_id: u32, folder_path: &str, uid: u32, references: &str) {
        let _ = self.conn.execute(
            "UPDATE messages SET references_ = ?1
             WHERE account_id = ?2 AND folder_path = ?3 AND uid = ?4",
            params![references, account_id, folder_path, uid],
        );
    }

    /// Returns `(next_uid, done)` for reference backfill in `folder_path`, defaulting to `(u32::MAX, false)`.
    pub fn refs_repair_state(&self, account_id: u32, folder_path: &str) -> (u32, bool) {
        self.watermark_state("refs_repair", account_id, folder_path)
    }

    /// Persists `(next_uid, done)` for reference backfill in `folder_path`.
    pub fn set_refs_repair_state(
        &self,
        account_id: u32,
        folder_path: &str,
        next_uid: u32,
        done: bool,
    ) {
        self.set_watermark_state("refs_repair", account_id, folder_path, next_uid, done);
    }

    /// Returns `(next_uid, done)` for Gmail label backfill in `folder_path`, defaulting to `(u32::MAX, false)`.
    pub fn label_fill_state(&self, account_id: u32, folder_path: &str) -> (u32, bool) {
        self.watermark_state("label_fill", account_id, folder_path)
    }

    /// Persists `(next_uid, done)` for Gmail label backfill in `folder_path`.
    pub fn set_label_fill_state(
        &self,
        account_id: u32,
        folder_path: &str,
        next_uid: u32,
        done: bool,
    ) {
        self.set_watermark_state("label_fill", account_id, folder_path, next_uid, done);
    }

    fn watermark_state(&self, table: &str, account_id: u32, folder_path: &str) -> (u32, bool) {
        let sql = format!(
            "SELECT next_uid, done FROM {table} WHERE account_id = ?1 AND folder_path = ?2"
        );
        self.conn
            .query_row(&sql, params![account_id, folder_path], |row| {
                Ok((row.get::<_, u32>(0)?, row.get::<_, i64>(1)? != 0))
            })
            .unwrap_or((u32::MAX, false))
    }

    fn set_watermark_state(
        &self,
        table: &str,
        account_id: u32,
        folder_path: &str,
        next_uid: u32,
        done: bool,
    ) {
        let sql = format!(
            "INSERT INTO {table} (account_id, folder_path, next_uid, done)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(account_id, folder_path) DO UPDATE SET next_uid = ?3, done = ?4"
        );
        let _ = self.conn.execute(
            &sql,
            params![account_id, folder_path, next_uid, i64::from(done)],
        );
    }
}
