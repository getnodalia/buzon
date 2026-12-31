// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Smart-folder streaming scans and tag/Gmail-label view queries.

use buzon_config::smart_folders::SmartPrefilter;
use buzon_models::Message;
use rusqlite::{params, types::Value};

use crate::messages::{message_columns, message_from_row, KEYWORDS_COL, LABEL_SEP};
use crate::open::Cache;

const TAG_VIEW_LIMIT: i64 = 5000;

impl Cache {
    /// Streams messages for `account_id` matching folder scope and `pre` newest-first (`ts DESC`),
    /// returning up to `limit` items accepted by `keep`.
    pub fn smart_scan(
        &self,
        account_id: u32,
        include: Option<&[String]>,
        exclude: &[String],
        pre: SmartPrefilter,
        limit: usize,
        mut keep: impl FnMut(&Message) -> bool,
    ) -> Vec<(String, Message)> {
        if limit == 0 || matches!(include, Some([])) {
            return Vec::new();
        }

        let mut values: Vec<Value> = vec![Value::Integer(i64::from(account_id))];
        let mut clauses: Vec<String> = vec!["account_id = ?".to_string()];

        if let Some(paths) = include {
            let placeholders = vec!["?"; paths.len()].join(", ");
            for path in paths {
                values.push(Value::Text(path.clone()));
            }
            clauses.push(format!("folder_path IN ({placeholders})"));
        }

        if !exclude.is_empty() {
            let placeholders = vec!["?"; exclude.len()].join(", ");
            for path in exclude {
                values.push(Value::Text(path.clone()));
            }
            clauses.push(format!("folder_path NOT IN ({placeholders})"));
        }

        if let Some(starred) = pre.starred {
            clauses.push(if starred {
                "starred = 1".to_string()
            } else {
                "starred = 0".to_string()
            });
        }
        if let Some(unread) = pre.unread {
            clauses.push(if unread {
                "unread = 1".to_string()
            } else {
                "unread = 0".to_string()
            });
        }
        if let Some(has_attachment) = pre.attachment {
            clauses.push(if has_attachment {
                "has_attachment = 1".to_string()
            } else {
                "has_attachment = 0".to_string()
            });
        }

        let sql = format!(
            "SELECT folder_path, {} FROM messages WHERE {} ORDER BY ts DESC",
            message_columns(),
            clauses.join(" AND ")
        );

        let mut stmt = match self.conn.prepare(&sql) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("smart_scan prepare failed: {err}");
                return Vec::new();
            }
        };
        let mut rows = match stmt.query(rusqlite::params_from_iter(values.iter())) {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!("smart_scan query failed: {err}");
                return Vec::new();
            }
        };

        let mut out = Vec::new();
        while let Ok(Some(row)) = rows.next() {
            let Ok(folder_path) = row.get::<_, String>(0) else {
                continue;
            };
            let Ok(msg) = message_from_row(row, 1, account_id, 0) else {
                continue;
            };
            if keep(&msg) {
                out.push((folder_path, msg));
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }

    /// Returns up to 5000 messages in `account_id` matching `keyword` (in server keywords or
    /// `local_tags`) or matching `keyword`/`name` as a whole Gmail label (modified UTF-7 encoded).
    pub fn messages_with_keyword(
        &self,
        account_id: u32,
        keyword: &str,
        name: &str,
    ) -> Vec<(String, Message)> {
        let kw_needle = format!(" {} ", keyword.to_ascii_lowercase());
        let sep = LABEL_SEP.to_string();
        let kw_label = format!(
            "{LABEL_SEP}{}{LABEL_SEP}",
            buzon_formats::folder_name::encode(keyword).to_lowercase()
        );
        let name_label = format!(
            "{LABEL_SEP}{}{LABEL_SEP}",
            buzon_formats::folder_name::encode(name).to_lowercase()
        );

        let sql = format!(
            "SELECT folder_path, {}
             FROM messages
             WHERE account_id = ?1
               AND (instr(' ' || lower({KEYWORDS_COL}) || ' ', ?2) > 0
                    OR (gmail_labels <> ''
                        AND (instr(?4 || lower(gmail_labels) || ?4, ?5) > 0
                             OR instr(?4 || lower(gmail_labels) || ?4, ?6) > 0)))
             ORDER BY ts DESC LIMIT ?3",
            message_columns()
        );

        let mut stmt = match self.conn.prepare(&sql) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("messages_with_keyword prepare failed: {err}");
                return Vec::new();
            }
        };
        let rows = match stmt.query_map(
            params![
                account_id,
                kw_needle,
                TAG_VIEW_LIMIT,
                sep,
                kw_label,
                name_label
            ],
            |row| {
                let folder_path: String = row.get(0)?;
                let msg = message_from_row(row, 1, account_id, 0)?;
                Ok((folder_path, msg))
            },
        ) {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!("messages_with_keyword query failed: {err}");
                return Vec::new();
            }
        };
        rows.filter_map(Result::ok).collect()
    }
}
