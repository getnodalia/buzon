// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! HTML-to-plain text extraction and FTS5 `body_text` indexing and search.

use rusqlite::{params, types::Value};

use crate::open::Cache;

const MAX_TEXT: usize = 256 * 1024;
const UID_CHUNK: usize = 500;

/// FTS5 body search hit: `(account_id, folder_path, uid, message_id)`.
pub type BodyHit = (u32, String, u32, String);

fn is_line_break_tag(tag: &str) -> bool {
    matches!(
        tag,
        "br" | "p"
            | "div"
            | "tr"
            | "li"
            | "hr"
            | "pre"
            | "blockquote"
            | "table"
            | "ul"
            | "ol"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
    )
}

fn is_skipped_block_tag(tag: &str) -> bool {
    matches!(tag, "style" | "script" | "head" | "title")
}

fn find_closing_tag_ascii(haystack: &str, tag: &str) -> Option<usize> {
    let needle = format!("</{tag}");
    let h_bytes = haystack.as_bytes();
    let n_bytes = needle.as_bytes();
    if n_bytes.len() > h_bytes.len() {
        return None;
    }
    for pos in 0..=(h_bytes.len() - n_bytes.len()) {
        if h_bytes[pos..pos + n_bytes.len()].eq_ignore_ascii_case(n_bytes) {
            return Some(pos);
        }
    }
    None
}

fn truncate_utf8(mut text: String, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

/// Extracts plain searchable text from cached HTML, stripping comments, tags, and style/script/head/title blocks.
pub fn index_text(html: &str) -> String {
    let mut raw = String::with_capacity(html.len().min(MAX_TEXT));
    let mut rest = html;

    while !rest.is_empty() && raw.len() < MAX_TEXT {
        let Some(lt) = rest.find('<') else {
            raw.push_str(rest);
            break;
        };
        raw.push_str(&rest[..lt]);
        if raw.len() >= MAX_TEXT {
            break;
        }
        let after_lt = &rest[lt + 1..];

        let raw_tag: String = after_lt
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '!' || *c == '-')
            .map(|c| c.to_ascii_lowercase())
            .collect();

        let elem_tag: String = after_lt
            .strip_prefix('/')
            .unwrap_or(after_lt)
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();

        raw.push(if is_line_break_tag(&elem_tag) {
            '\n'
        } else {
            ' '
        });

        if raw_tag.starts_with("!--") {
            match after_lt.find("-->") {
                Some(end) => {
                    rest = &after_lt[end + 3..];
                    continue;
                }
                None => break,
            }
        }

        let Some(gt) = after_lt.find('>') else {
            break;
        };
        rest = &after_lt[gt + 1..];

        if is_skipped_block_tag(&raw_tag) {
            match find_closing_tag_ascii(rest, &raw_tag) {
                Some(close_pos) => {
                    rest = &rest[close_pos..];
                }
                None => break,
            }
        }
    }

    let decoded = buzon_formats::html::unescape(&raw);
    truncate_utf8(decoded, MAX_TEXT)
}

/// Renders cached HTML as clean plain text with trimmed lines and collapsed blank runs.
pub fn body_text(html: &str) -> String {
    let extracted = index_text(html);
    let mut lines: Vec<&str> = Vec::new();
    let mut prev_empty = true;
    for line in extracted.lines().map(str::trim) {
        if line.is_empty() {
            if !prev_empty {
                lines.push("");
                prev_empty = true;
            }
        } else {
            lines.push(line);
            prev_empty = false;
        }
    }
    lines.join("\n").trim_end().to_string()
}

/// Formats a user search term into a safe FTS5 MATCH query (`"prefix"*` or `"exact phrase"`).
pub(crate) fn fts_term(term: &str) -> Option<String> {
    if !term.chars().any(char::is_alphanumeric) {
        return None;
    }
    let escaped = term.replace('"', "\"\"");
    if term.chars().any(char::is_whitespace) {
        Some(format!("\"{escaped}\""))
    } else {
        Some(format!("\"{escaped}\"*"))
    }
}

impl Cache {
    pub(crate) fn body_rowid(&self, account_id: u32, folder_path: &str, uid: u32) -> Option<i64> {
        self.conn
            .query_row(
                "SELECT rowid FROM bodies WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
                params![account_id, folder_path, uid],
                |row| row.get(0),
            )
            .ok()
    }

    pub(crate) fn index_body(&self, rowid: i64, body: &str) -> rusqlite::Result<()> {
        let text = index_text(body);
        self.conn.execute(
            "INSERT INTO body_text (rowid, text) VALUES (?1, ?2)",
            params![rowid, text],
        )?;
        Ok(())
    }

    /// Indexes up to `batch` unindexed bodies with `rowid > after`; returns the last indexed rowid.
    pub fn index_missing_bodies(&self, after: i64, batch: usize) -> rusqlite::Result<Option<i64>> {
        let rows: Vec<(i64, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT b.rowid, b.body FROM bodies b
                 WHERE b.rowid > ?1
                   AND NOT EXISTS (SELECT 1 FROM body_text t WHERE t.rowid = b.rowid)
                 ORDER BY b.rowid LIMIT ?2",
            )?;
            let mapped = stmt.query_map(params![after, batch as i64], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };

        let Some(&(last_rowid, _)) = rows.last() else {
            return Ok(None);
        };

        let indexed: Vec<(i64, String)> = rows
            .into_iter()
            .map(|(rowid, body)| (rowid, index_text(&body)))
            .collect();

        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare("INSERT INTO body_text (rowid, text) VALUES (?1, ?2)")?;
            for (rowid, text) in indexed {
                stmt.execute(params![rowid, text])?;
            }
        }
        tx.commit()?;
        Ok(Some(last_rowid))
    }

    /// Searches cached bodies via FTS5 `body_text`, returning `(account_id, folder_path, uid, message_id)`.
    pub fn find_body_text(&self, term: &str, limit: usize) -> Vec<BodyHit> {
        let Some(query) = fts_term(term) else {
            return Vec::new();
        };
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT b.account_id, b.folder_path, b.uid, COALESCE(m.message_id, '')
             FROM body_text t
             JOIN bodies b ON b.rowid = t.rowid
             LEFT JOIN messages m
               ON m.account_id = b.account_id
              AND m.folder_path = b.folder_path
              AND m.uid = b.uid
             WHERE body_text MATCH ?1 LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![query, limit as i64], |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u32>(2)?,
                row.get::<_, String>(3)?,
            ))
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Maps cached `uids` in a folder to `(uid, message_id)` pairs, chunked to stay within SQLite limits.
    pub fn indexed_message_ids(
        &self,
        account_id: u32,
        folder_path: &str,
        uids: &[u32],
    ) -> Vec<(u32, String)> {
        let mut out = Vec::new();
        for chunk in uids.chunks(UID_CHUNK) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql = format!(
                "SELECT uid, message_id FROM messages
                 WHERE account_id = ? AND folder_path = ? AND uid IN ({placeholders})"
            );
            let mut values: Vec<Value> = Vec::with_capacity(chunk.len() + 2);
            values.push(Value::Integer(i64::from(account_id)));
            values.push(Value::Text(folder_path.to_string()));
            for &uid in chunk {
                values.push(Value::Integer(i64::from(uid)));
            }
            let mut stmt = match self.conn.prepare(&sql) {
                Ok(s) => s,
                Err(err) => {
                    tracing::warn!("indexed_message_ids prepare failed: {err}");
                    continue;
                }
            };
            let rows = match stmt.query_map(rusqlite::params_from_iter(values.iter()), |row| {
                Ok((row.get::<_, u32>(0)?, row.get::<_, String>(1)?))
            }) {
                Ok(r) => r,
                Err(err) => {
                    tracing::warn!("indexed_message_ids query failed: {err}");
                    continue;
                }
            };
            for pair in rows.filter_map(Result::ok) {
                out.push(pair);
            }
        }
        out
    }
}
