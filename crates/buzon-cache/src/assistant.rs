// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Scoped read and search queries for the MCP assistant boundary.

use std::collections::HashSet;

use buzon_models::Message;
use rusqlite::{params, types::Value};

use crate::messages::{message_columns, message_from_row};
use crate::open::Cache;
use crate::text_index::fts_term;

const COPIES_PER_MESSAGE: usize = 3;

/// Folder restriction applied within a [`MailScope`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopedFolder {
    Path(String),
    Starred,
}

/// Account-level permission scope for assistant searches.
#[derive(Debug, Clone)]
pub struct MailScope {
    pub account_id: u32,
    pub read_bodies: bool,
    pub shared_paths: Vec<String>,
    pub folder: Option<ScopedFolder>,
}

/// Pure-Rust structured search query accepted by [`Cache::find_messages`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub terms: Vec<String>,
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub subject: Vec<String>,
    pub folder: Vec<String>,
    pub attachment: bool,
    pub unread: Option<bool>,
    pub starred: bool,
}

fn like_anywhere(term: &str) -> String {
    let mut out = String::with_capacity(term.len() + 2);
    out.push('%');
    for ch in term.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out.push('%');
    out
}

impl Cache {
    /// Returns up to `limit` newest messages in a single folder (`folder_id = 0`).
    pub fn newest_messages(
        &self,
        account_id: u32,
        folder_path: &str,
        unread_only: bool,
        limit: usize,
    ) -> Vec<Message> {
        let unread_clause = if unread_only { " AND unread = 1" } else { "" };
        let sql = format!(
            "SELECT {} FROM messages
             WHERE account_id = ?1 AND folder_path = ?2{unread_clause}
             ORDER BY ts DESC LIMIT ?3",
            message_columns()
        );
        let Ok(mut stmt) = self.conn.prepare(&sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, folder_path, limit as i64], |row| {
            message_from_row(row, 0, account_id, 0)
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Returns up to `limit` newest starred messages in listed non-Junk/non-Trash folders (`folder_id = 0`).
    pub fn newest_starred(
        &self,
        account_id: u32,
        unread_only: bool,
        limit: usize,
    ) -> Vec<(String, Message)> {
        let unread_clause = if unread_only { " AND unread = 1" } else { "" };
        let sql = format!(
            "SELECT folder_path, {} FROM messages
             WHERE account_id = ?1 AND starred = 1{unread_clause}
               AND EXISTS (
                   SELECT 1 FROM folders f
                   WHERE f.account_id = messages.account_id
                     AND f.path = messages.folder_path
                     AND f.kind NOT IN (5, 6)
               )
             ORDER BY ts DESC LIMIT ?2",
            message_columns()
        );
        let Ok(mut stmt) = self.conn.prepare(&sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, limit as i64], |row| {
            let folder_path: String = row.get(0)?;
            let msg = message_from_row(row, 1, account_id, 0)?;
            Ok((folder_path, msg))
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Fetches a single cached message by `(account_id, folder_path, uid)` (`folder_id = 0`).
    pub fn message_at(&self, account_id: u32, folder_path: &str, uid: u32) -> Option<Message> {
        let sql = format!(
            "SELECT {} FROM messages
             WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
            message_columns()
        );
        self.conn
            .query_row(&sql, params![account_id, folder_path, uid], |row| {
                message_from_row(row, 0, account_id, 0)
            })
            .ok()
    }

    /// Executes a scoped assistant search with strict parameter binding, body-read isolation,
    /// multi-label deduplication, and `offset`/`limit` pagination.
    pub fn find_messages(
        &self,
        scopes: &[MailScope],
        query: &SearchQuery,
        limit: usize,
        offset: usize,
    ) -> Vec<(u32, String, Message)> {
        if scopes.is_empty() || limit == 0 {
            return Vec::new();
        }

        let mut values: Vec<Value> = Vec::new();
        let mut scope_clauses: Vec<String> = Vec::with_capacity(scopes.len());
        let mut readable_accounts: Vec<u32> = Vec::new();

        for scope in scopes {
            if scope.read_bodies && !readable_accounts.contains(&scope.account_id) {
                readable_accounts.push(scope.account_id);
            }
            if scope.shared_paths.is_empty() {
                scope_clauses.push("(0 = 1)".to_string());
                continue;
            }
            let placeholders = vec!["?"; scope.shared_paths.len()].join(", ");
            values.push(Value::Integer(i64::from(scope.account_id)));
            for path in &scope.shared_paths {
                values.push(Value::Text(path.clone()));
            }
            let extra = match &scope.folder {
                None => String::new(),
                Some(ScopedFolder::Path(path)) => {
                    values.push(Value::Text(path.clone()));
                    " AND folder_path = ?".to_string()
                }
                Some(ScopedFolder::Starred) => " AND starred = 1".to_string(),
            };
            scope_clauses.push(format!(
                "(account_id = ? AND folder_path IN ({placeholders}){extra})"
            ));
        }

        let mut predicates: Vec<String> = vec![format!("({})", scope_clauses.join(" OR "))];

        for term in &query.terms {
            let pat = like_anywhere(term);
            let mut branch = String::from(
                "(subject LIKE ? ESCAPE '\\' \
                  OR from_name LIKE ? ESCAPE '\\' \
                  OR from_addr LIKE ? ESCAPE '\\' \
                  OR recipients LIKE ? ESCAPE '\\' \
                  OR cc LIKE ? ESCAPE '\\' \
                  OR preview LIKE ? ESCAPE '\\'",
            );
            for _ in 0..6 {
                values.push(Value::Text(pat.clone()));
            }
            if term.chars().count() >= 2 && !readable_accounts.is_empty() {
                if let Some(fts) = fts_term(term) {
                    let acct_placeholders = vec!["?"; readable_accounts.len()].join(", ");
                    branch.push_str(&format!(
                        " OR (account_id, folder_path, uid) IN (\
                            SELECT b.account_id, b.folder_path, b.uid \
                            FROM body_text t \
                            JOIN bodies b ON b.rowid = t.rowid \
                            WHERE body_text MATCH ? AND b.account_id IN ({acct_placeholders}))"
                    ));
                    values.push(Value::Text(fts));
                    for &acct_id in &readable_accounts {
                        values.push(Value::Integer(i64::from(acct_id)));
                    }
                }
            }
            branch.push(')');
            predicates.push(branch);
        }

        for term in &query.from {
            let pat = like_anywhere(term);
            predicates
                .push("(from_name LIKE ? ESCAPE '\\' OR from_addr LIKE ? ESCAPE '\\')".to_string());
            values.push(Value::Text(pat.clone()));
            values.push(Value::Text(pat));
        }

        for term in &query.to {
            let pat = like_anywhere(term);
            predicates.push(
                "(recipients LIKE ? ESCAPE '\\' OR cc LIKE ? ESCAPE '\\' OR bcc LIKE ? ESCAPE '\\')"
                    .to_string(),
            );
            values.push(Value::Text(pat.clone()));
            values.push(Value::Text(pat.clone()));
            values.push(Value::Text(pat));
        }

        for term in &query.subject {
            predicates.push("subject LIKE ? ESCAPE '\\'".to_string());
            values.push(Value::Text(like_anywhere(term)));
        }

        for term in &query.folder {
            predicates.push("folder_path LIKE ? ESCAPE '\\'".to_string());
            values.push(Value::Text(like_anywhere(term)));
        }

        if query.attachment {
            predicates.push("has_attachment = 1".to_string());
        }
        if let Some(unread) = query.unread {
            predicates.push(if unread {
                "unread = 1".to_string()
            } else {
                "unread = 0".to_string()
            });
        }
        if query.starred {
            predicates.push("starred = 1".to_string());
        }

        let sql_limit = limit
            .saturating_add(offset)
            .saturating_mul(COPIES_PER_MESSAGE);
        values.push(Value::Integer(sql_limit as i64));

        let sql = format!(
            "SELECT account_id, folder_path, {}
             FROM messages
             WHERE {}
             ORDER BY ts DESC
             LIMIT ?",
            message_columns(),
            predicates.join(" AND ")
        );

        let mut stmt = match self.conn.prepare(&sql) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("find_messages prepare failed: {err}");
                return Vec::new();
            }
        };
        let rows = match stmt.query_map(rusqlite::params_from_iter(values.iter()), |row| {
            let account_id: u32 = row.get(0)?;
            let folder_path: String = row.get(1)?;
            let msg = message_from_row(row, 2, account_id, 0)?;
            Ok((account_id, folder_path, msg))
        }) {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!("find_messages query failed: {err}");
                return Vec::new();
            }
        };

        let mut seen: HashSet<(u32, String)> = HashSet::new();
        let mut deduped: Vec<(u32, String, Message)> = Vec::new();
        for (account_id, folder_path, msg) in rows.filter_map(Result::ok) {
            let dedup_key = if msg.message_id.is_empty() {
                (account_id, format!("{folder_path}|{}", msg.uid))
            } else {
                (account_id, msg.message_id.clone())
            };
            if seen.insert(dedup_key) {
                deduped.push((account_id, folder_path, msg));
            }
        }

        deduped.into_iter().skip(offset).take(limit).collect()
    }
}
