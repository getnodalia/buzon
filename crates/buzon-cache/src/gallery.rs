// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Attachments gallery filtering, pagination, sorting, and metadata scan tracking.

use buzon_models::{ext_of, type_bucket, type_keywords, AttachmentMeta, GalleryItem, GallerySort};
use rusqlite::{params, types::Value};

use crate::open::Cache;

/// Filter, sort, and pagination parameters for Attachments Gallery queries.
pub struct GalleryQuery<'a> {
    pub folders: &'a [(u32, String)],
    pub account_id: Option<u32>,
    pub tokens: &'a [String],
    pub bucket: u32,
    pub sort: GallerySort,
    pub limit: u32,
    pub offset: u32,
    pub data_cap: i64,
}

fn escape_like_pattern(token: &str) -> String {
    let lower = token.to_lowercase();
    let mut out = String::with_capacity(lower.len() + 2);
    out.push('%');
    for ch in lower.chars() {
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

fn build_where(q: &GalleryQuery<'_>, values: &mut Vec<Value>) -> String {
    let mut clauses: Vec<String> = Vec::new();

    if let Some(account_id) = q.account_id {
        clauses.push("am.account_id = ?".to_string());
        values.push(Value::Integer(i64::from(account_id)));
    }

    if !q.folders.is_empty() {
        let mut parts = Vec::with_capacity(q.folders.len());
        for (account_id, path) in q.folders {
            parts.push("(am.account_id = ? AND am.folder_path = ?)");
            values.push(Value::Integer(i64::from(*account_id)));
            values.push(Value::Text(path.clone()));
        }
        clauses.push(format!("({})", parts.join(" OR ")));
    }

    if q.bucket != 0 {
        clauses.push("am.bucket = ?".to_string());
        values.push(Value::Integer(i64::from(q.bucket)));
    }

    for token in q.tokens {
        let pat = escape_like_pattern(token);
        clauses.push(
            "(LOWER(am.name) LIKE ? ESCAPE '\\' \
              OR am.keywords LIKE ? ESCAPE '\\' \
              OR LOWER(COALESCE(m.from_name, '')) LIKE ? ESCAPE '\\' \
              OR LOWER(COALESCE(m.subject, '')) LIKE ? ESCAPE '\\' \
              OR LOWER(am.folder_path) LIKE ? ESCAPE '\\')"
                .to_string(),
        );
        for _ in 0..5 {
            values.push(Value::Text(pat.clone()));
        }
    }

    if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    }
}

fn order_by(sort: GallerySort) -> &'static str {
    match sort {
        GallerySort::Newest => "COALESCE(m.ts, 0) DESC, am.account_id ASC, am.uid DESC, am.idx ASC",
        GallerySort::Oldest => "COALESCE(m.ts, 0) ASC, am.account_id ASC, am.uid DESC, am.idx ASC",
        GallerySort::Name => "am.name COLLATE NOCASE ASC, am.account_id ASC, am.uid DESC, am.idx ASC",
        GallerySort::NameDesc => {
            "am.name COLLATE NOCASE DESC, am.account_id ASC, am.uid DESC, am.idx ASC"
        }
        GallerySort::Sender => {
            "COALESCE(m.from_name, '') COLLATE NOCASE ASC, am.account_id ASC, am.uid DESC, am.idx ASC"
        }
        GallerySort::SenderDesc => {
            "COALESCE(m.from_name, '') COLLATE NOCASE DESC, am.account_id ASC, am.uid DESC, am.idx ASC"
        }
        GallerySort::Largest => "am.size DESC, am.account_id ASC, am.uid DESC, am.idx ASC",
        GallerySort::Smallest => "am.size ASC, am.account_id ASC, am.uid DESC, am.idx ASC",
        GallerySort::Type => {
            "am.ext ASC, am.name COLLATE NOCASE ASC, am.account_id ASC, am.uid DESC, am.idx ASC"
        }
        GallerySort::TypeDesc => {
            "am.ext DESC, am.name COLLATE NOCASE DESC, am.account_id ASC, am.uid DESC, am.idx ASC"
        }
    }
}

impl Cache {
    /// Returns a page of attachments matching `q`, embedding cached blob bytes up to `q.data_cap`.
    pub fn gallery_page(&self, q: &GalleryQuery<'_>) -> Vec<GalleryItem> {
        let mut values: Vec<Value> = vec![Value::Integer(q.data_cap)];
        let where_sql = build_where(q, &mut values);
        values.push(Value::Integer(i64::from(q.limit)));
        values.push(Value::Integer(i64::from(q.offset)));

        let sql = format!(
            "SELECT am.account_id, am.folder_path, am.uid, am.idx, am.name, am.size,
                    COALESCE(m.from_name, ''), COALESCE(m.subject, ''), COALESCE(m.ts, 0),
                    CASE WHEN a.data IS NOT NULL AND LENGTH(a.data) <= ? THEN a.data ELSE NULL END,
                    a.uid IS NOT NULL,
                    COALESCE(f.name, '')
             FROM attachment_meta am
             LEFT JOIN folders f
               ON f.account_id = am.account_id AND f.path = am.folder_path
             LEFT JOIN messages m
               ON m.account_id = am.account_id AND m.folder_path = am.folder_path AND m.uid = am.uid
             LEFT JOIN attachments a
               ON a.account_id = am.account_id AND a.folder_path = am.folder_path
              AND a.uid = am.uid AND a.idx = am.idx
             {where_sql}
             ORDER BY {}
             LIMIT ? OFFSET ?",
            order_by(q.sort)
        );

        let mut stmt = match self.conn.prepare(&sql) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("gallery_page prepare failed: {err}");
                return Vec::new();
            }
        };
        let rows = match stmt.query_map(rusqlite::params_from_iter(values.iter()), |row| {
            let size: i64 = row.get(5)?;
            Ok(GalleryItem {
                account_id: row.get(0)?,
                folder_path: row.get(1)?,
                uid: row.get(2)?,
                name: row.get(4)?,
                size: size.max(0) as u64,
                from_name: row.get(6)?,
                subject: row.get(7)?,
                timestamp: row.get(8)?,
                data: row.get(9)?,
                downloaded: row.get::<_, i64>(10)? != 0,
                folder_name: row.get(11)?,
            })
        }) {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!("gallery_page query failed: {err}");
                return Vec::new();
            }
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Counts total attachments matching `q` across all pages.
    pub fn gallery_total(&self, q: &GalleryQuery<'_>) -> u32 {
        let mut values: Vec<Value> = Vec::new();
        let where_sql = build_where(q, &mut values);
        let sql = format!(
            "SELECT COUNT(*)
             FROM attachment_meta am
             LEFT JOIN messages m
               ON m.account_id = am.account_id AND m.folder_path = am.folder_path AND m.uid = am.uid
             {where_sql}"
        );
        self.conn
            .query_row(&sql, rusqlite::params_from_iter(values.iter()), |row| {
                row.get::<_, i64>(0)
            })
            .map(|n| n.max(0) as u32)
            .unwrap_or(0)
    }

    /// Replaces scanned attachment metadata for a message and marks it scanned in `attachment_scan`.
    pub fn save_attachment_meta(
        &self,
        account_id: u32,
        folder_path: &str,
        uid: u32,
        metas: &[AttachmentMeta],
    ) {
        let Ok(tx) = self.conn.unchecked_transaction() else {
            return;
        };
        if tx
            .execute(
                "DELETE FROM attachment_meta WHERE account_id = ?1 AND folder_path = ?2 AND uid = ?3",
                params![account_id, folder_path, uid],
            )
            .is_err()
        {
            return;
        }
        {
            let Ok(mut stmt) = tx.prepare(
                "INSERT OR REPLACE INTO attachment_meta
                    (account_id, folder_path, uid, idx, name, mime, size, section, ext, bucket, keywords)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            ) else {
                return;
            };
            for meta in metas {
                let ext = ext_of(&meta.name);
                let bucket = type_bucket(&meta.name);
                let keywords = type_keywords(&meta.name);
                if stmt
                    .execute(params![
                        account_id,
                        folder_path,
                        uid,
                        meta.idx,
                        meta.name,
                        meta.mime,
                        meta.size as i64,
                        meta.section,
                        ext,
                        bucket,
                        keywords,
                    ])
                    .is_err()
                {
                    return;
                }
            }
        }
        if tx
            .execute(
                "INSERT OR IGNORE INTO attachment_scan (account_id, folder_path, uid)
                 VALUES (?1, ?2, ?3)",
                params![account_id, folder_path, uid],
            )
            .is_err()
        {
            return;
        }
        let _ = tx.commit();
    }

    /// Lists up to `limit` newest UIDs in a folder flagged with `has_attachment = 1` not yet in `attachment_scan`.
    pub fn unscanned_attachment_uids(
        &self,
        account_id: u32,
        folder_path: &str,
        limit: u32,
    ) -> Vec<u32> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT m.uid FROM messages m
             WHERE m.account_id = ?1 AND m.folder_path = ?2 AND m.has_attachment = 1
               AND NOT EXISTS (
                   SELECT 1 FROM attachment_scan s
                   WHERE s.account_id = m.account_id
                     AND s.folder_path = m.folder_path
                     AND s.uid = m.uid
               )
             ORDER BY m.ts DESC LIMIT ?3",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![account_id, folder_path, i64::from(limit)], |row| {
            row.get::<_, u32>(0)
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Counts messages in a folder flagged with `has_attachment = 1` not yet in `attachment_scan`.
    pub fn unscanned_attachment_count(&self, account_id: u32, folder_path: &str) -> u32 {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM messages m
                 WHERE m.account_id = ?1 AND m.folder_path = ?2 AND m.has_attachment = 1
                   AND NOT EXISTS (
                       SELECT 1 FROM attachment_scan s
                       WHERE s.account_id = m.account_id
                         AND s.folder_path = m.folder_path
                         AND s.uid = m.uid
                   )",
                params![account_id, folder_path],
                |row| row.get::<_, i64>(0),
            )
            .map(|n| n.max(0) as u32)
            .unwrap_or(0)
    }
}
