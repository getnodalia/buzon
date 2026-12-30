// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Opening, permissions, schema migration pipeline, and account/folder reconciliation.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use buzon_models::{type_bucket, type_keywords, ENCRYPTED_PREVIEW};
use rusqlite::{params, Connection, OpenFlags};

use crate::at_rest::{self, Protection};
use crate::schema::{
    ACCOUNT_TABLES, ADDED_COLUMNS, DOWNLOADED_TABLES, FOLDER_TABLES, LAYOUT_VERSION,
    RENDER_VERSION, SCHEMA, SCHEMA_VERSION,
};

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// SQLite/SQLCipher-backed local cache for folders, message headers, bodies, and search indexes.
pub struct Cache {
    pub(crate) conn: Connection,
    pub(crate) protection: Protection,
}

#[cfg(unix)]
fn restrict_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.mode() & 0o777 != mode {
            perms.set_mode(mode);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

#[cfg(not(unix))]
fn restrict_mode(_path: &Path, _mode: u32) {}

fn invalid_path(msg: &str) -> rusqlite::Error {
    rusqlite::Error::InvalidPath(PathBuf::from(msg))
}

impl Cache {
    /// Underlying SQLite connection handle.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Active at-rest encryption mode of this connection.
    pub fn protection(&self) -> &Protection {
        &self.protection
    }

    /// Opens an in-memory cache initialized to the latest schema version.
    pub fn in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(Self {
            conn,
            protection: Protection::Plain,
        })
    }

    /// Ensures and returns the XDG data directory holding `cache.db` (mode `0700` on Unix).
    pub fn dir() -> rusqlite::Result<PathBuf> {
        let base = buzon_config::data_base()
            .ok_or_else(|| invalid_path("no XDG data directory for the mail cache"))?;
        let dir = base.join("buzon");
        if let Err(err) = fs::create_dir_all(&dir) {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CANTOPEN),
                Some(format!("create cache dir {}: {err}", dir.display())),
            ));
        }
        restrict_mode(&dir, 0o700);
        Ok(dir)
    }

    /// Returns the on-disk path of `cache.db`.
    pub fn db_path() -> rusqlite::Result<PathBuf> {
        Ok(Self::dir()?.join("cache.db"))
    }

    /// Opens the on-disk cache using the process-wide unlocked protection mode.
    pub fn open() -> rusqlite::Result<Self> {
        let path = Self::db_path()?;
        let protection = at_rest::unlocked()?;
        Self::open_at(&path, protection)
    }

    /// Opens or migrates a cache database at `db` with explicit `protection`.
    pub fn open_at(db: &Path, protection: Protection) -> rusqlite::Result<Self> {
        let conn = at_rest::connect(db, OpenFlags::default(), &protection)?;
        restrict_mode(db, 0o600);
        migrate(&conn)?;
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        let _ = conn.busy_timeout(BUSY_TIMEOUT);
        for suffix in ["-wal", "-shm", "-journal"] {
            restrict_mode(&at_rest::sidecar(db, suffix), 0o600);
        }
        Ok(Self { conn, protection })
    }

    /// Opens a read-only connection to the on-disk cache without running migrations.
    pub fn open_reader() -> rusqlite::Result<Self> {
        let path = Self::db_path()?;
        let protection = at_rest::unlocked()?;
        let conn = at_rest::connect(&path, OpenFlags::SQLITE_OPEN_READ_ONLY, &protection)?;
        let _ = conn.busy_timeout(BUSY_TIMEOUT);
        Ok(Self { conn, protection })
    }

    /// Opens a separate read-only connection to the same database file as `self`.
    pub fn read_connection(&self) -> rusqlite::Result<Self> {
        let path = self
            .conn
            .path()
            .filter(|p| !p.is_empty())
            .ok_or_else(|| invalid_path("cache has no database file"))?;
        let conn = at_rest::connect(
            Path::new(path),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
            &self.protection,
        )?;
        let _ = conn.busy_timeout(BUSY_TIMEOUT);
        Ok(Self {
            conn,
            protection: self.protection.clone(),
        })
    }

    /// Re-decodes legacy RFC 2047 subjects still containing `=?...?=` markers.
    pub fn redecode_encoded_subjects(&self) {
        redecode_encoded_subjects_conn(&self.conn);
    }

    /// Strips legacy escaped quotes from `messages.from_name`, `messages.subject`, and `addresses.name`.
    pub fn clean_quoted_names(&self) {
        clean_quoted_names_conn(&self.conn);
    }

    /// Evicts cached bodies, attachments, and sender checks for messages previously marked suspicious.
    pub fn recheck_suspicious_senders(&self) {
        recheck_suspicious_senders_conn(&self.conn);
    }

    /// Clears `unsubscribe.one_click` on untrusted or non-HTTPS sender check rows.
    pub fn drop_unvouched_one_click(&self) {
        drop_unvouched_one_click_conn(&self.conn);
    }

    /// Drops cached plain-text rendered bodies affected by legacy soft line breaks.
    pub fn drop_soft_broken_plain_bodies(&self) {
        drop_soft_broken_plain_bodies_conn(&self.conn);
    }

    /// Remaps `account_id` across all `ACCOUNT_TABLES` when configured account ordering changes.
    pub fn claim_accounts(&self, accounts: &[(u32, String)]) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;

        let mut owners: HashMap<u32, String> = HashMap::new();
        {
            let mut stmt = tx.prepare("SELECT account_id, email FROM account_owner")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, u32>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (id, email) = row?;
                owners.insert(id, email);
            }
        }

        let wanted: Vec<(u32, String)> = accounts
            .iter()
            .map(|(id, email)| (*id, email.trim().to_lowercase()))
            .collect();

        let mut distinct_emails: HashSet<&str> = HashSet::new();
        let all_distinct = wanted
            .iter()
            .all(|(_, email)| distinct_emails.insert(email.as_str()));

        let changed = !owners.is_empty()
            && all_distinct
            && (owners.len() > wanted.len()
                || wanted
                    .iter()
                    .any(|(id, email)| owners.get(id).map(String::as_str) != Some(email.as_str())));

        if changed {
            let mut old_by_email: HashMap<&str, u32> = HashMap::new();
            for (old_id, old_email) in &owners {
                old_by_email.insert(old_email.as_str(), *old_id);
            }

            let mut keep: Vec<u32> = Vec::new();
            let mut moves: Vec<(u32, u32)> = Vec::new();
            for (new_id, email) in &wanted {
                if let Some(&old_id) = old_by_email.get(email.as_str()) {
                    if old_id == *new_id {
                        keep.push(*new_id);
                    } else {
                        moves.push((old_id, *new_id));
                    }
                }
            }

            for table in ACCOUNT_TABLES {
                for &(from_id, to_id) in &moves {
                    let sql = format!("UPDATE {table} SET account_id = ?1 WHERE account_id = ?2");
                    tx.execute(&sql, params![-(to_id as i64), from_id as i64])?;
                }
                if keep.is_empty() {
                    let sql = format!("DELETE FROM {table} WHERE account_id > 0");
                    tx.execute(&sql, [])?;
                } else {
                    let list = keep
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(", ");
                    let sql = format!(
                        "DELETE FROM {table} WHERE account_id > 0 AND account_id NOT IN ({list})"
                    );
                    tx.execute(&sql, [])?;
                }
                let sql =
                    format!("UPDATE {table} SET account_id = -account_id WHERE account_id < 0");
                tx.execute(&sql, [])?;
            }
        }

        tx.execute("DELETE FROM account_owner", [])?;
        {
            let mut insert =
                tx.prepare("INSERT INTO account_owner (account_id, email) VALUES (?1, ?2)")?;
            for (id, email) in &wanted {
                insert.execute(params![*id as i64, email])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Deletes cached rows for folders no longer listed (and not hidden) for each account.
    /// Returns the number of rows removed from `messages`.
    pub fn drop_rows_of_missing_folders(
        &self,
        accounts: &[(u32, Vec<String>)],
    ) -> rusqlite::Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let mut removed_messages = 0usize;

        for (account_id, hidden) in accounts {
            let folder_count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM folders WHERE account_id = ?1",
                params![*account_id as i64],
                |row| row.get(0),
            )?;
            if folder_count == 0 {
                continue;
            }

            let mut values: Vec<rusqlite::types::Value> =
                vec![rusqlite::types::Value::Integer(*account_id as i64)];
            let hidden_clause = if hidden.is_empty() {
                String::new()
            } else {
                let mut placeholders = Vec::with_capacity(hidden.len());
                for path in hidden {
                    values.push(rusqlite::types::Value::Text(path.clone()));
                    placeholders.push("?");
                }
                format!(" AND folder_path NOT IN ({})", placeholders.join(", "))
            };

            for table in FOLDER_TABLES {
                let sql = format!(
                    "DELETE FROM {table} WHERE account_id = ? \
                     AND folder_path NOT IN (SELECT path FROM folders WHERE account_id = {table}.account_id)\
                     {hidden_clause}"
                );
                let deleted = tx.execute(&sql, rusqlite::params_from_iter(values.iter()))?;
                if table == "messages" {
                    removed_messages += deleted;
                }
            }
        }

        tx.commit()?;
        Ok(removed_messages)
    }
}

fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap_or(0);

    drop_stale_tables(conn, version)?;
    conn.execute_batch(SCHEMA)?;

    for alter in ADDED_COLUMNS {
        let _ = conn.execute(alter, []);
    }

    clean_on_every_open(conn);
    repair_rows_from(conn, version);

    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

fn drop_stale_tables(conn: &Connection, version: i64) -> rusqlite::Result<()> {
    if version < LAYOUT_VERSION {
        conn.execute_batch(
            "DROP TABLE IF EXISTS folders;
             DROP TABLE IF EXISTS messages;
             DROP TABLE IF EXISTS bodies;
             DROP TABLE IF EXISTS body_text;
             DROP TABLE IF EXISTS sender_checks;
             DROP TABLE IF EXISTS attachments;
             DROP TABLE IF EXISTS attachments_checked;",
        )?;
    } else if version < RENDER_VERSION {
        conn.execute_batch(
            "DROP TABLE IF EXISTS bodies;
             DROP TABLE IF EXISTS body_text;
             DROP TABLE IF EXISTS sender_checks;",
        )?;
        if version < 13 {
            conn.execute_batch(
                "DROP TABLE IF EXISTS attachments;
                 DROP TABLE IF EXISTS attachments_checked;",
            )?;
        }
    }
    Ok(())
}

fn clean_on_every_open(conn: &Connection) {
    for table in DOWNLOADED_TABLES {
        let sql = format!(
            "DELETE FROM {table} WHERE EXISTS (
                SELECT 1 FROM sender_checks s
                WHERE s.account_id = {table}.account_id
                  AND s.folder_path = {table}.folder_path
                  AND s.uid = {table}.uid
                  AND s.pgp != ''
            )"
        );
        let _ = conn.execute(&sql, []);
    }
    let _ = conn.execute(
        "UPDATE messages SET preview = '' WHERE preview LIKE '--%' OR preview LIKE '( http%'",
        [],
    );
    let _ = conn.execute(
        "UPDATE messages SET preview = ?1 WHERE preview LIKE 'Version: 1' OR preview = 'Encrypted message'",
        params![ENCRYPTED_PREVIEW],
    );
}

fn repair_rows_from(conn: &Connection, version: i64) {
    let upgrading_index = (LAYOUT_VERSION..SCHEMA_VERSION).contains(&version);
    if upgrading_index {
        redecode_encoded_subjects_conn(conn);
    }
    if upgrading_index && version < 20 {
        clean_quoted_names_conn(conn);
    }
    if (LAYOUT_VERSION..21).contains(&version) {
        recheck_suspicious_senders_conn(conn);
    }
    if (LAYOUT_VERSION..23).contains(&version) {
        drop_unvouched_one_click_conn(conn);
    }
    if (LAYOUT_VERSION..24).contains(&version) {
        drop_soft_broken_plain_bodies_conn(conn);
    }
    if version < 14 {
        seed_attachment_meta_conn(conn);
    }
    if version < 19 {
        let _ = conn.execute("DELETE FROM attachment_scan", []);
        let _ = conn.execute("DELETE FROM attachments_checked", []);
    }
    if (14..15).contains(&version) {
        let _ = conn.execute(
            "DELETE FROM attachment_scan WHERE NOT EXISTS (
                SELECT 1 FROM attachment_meta m
                WHERE m.account_id = attachment_scan.account_id
                  AND m.folder_path = attachment_scan.folder_path
                  AND m.uid = attachment_scan.uid
            )",
            [],
        );
    }
}

fn decode_rfc2047_word(input: &str) -> Option<String> {
    let decoder = rfc2047_decoder::Decoder::new()
        .too_long_encoded_word_strategy(rfc2047_decoder::RecoverStrategy::Decode);
    if let Ok(decoded) = decoder.clone().decode(input.as_bytes()) {
        if !decoded.contains("=?") {
            return Some(decoded);
        }
    }
    let repaired = repair_encoded_word_spaces(input);
    if repaired != input {
        if let Ok(decoded) = decoder.decode(repaired.as_bytes()) {
            if !decoded.contains("=?") {
                return Some(decoded);
            }
        }
    }
    None
}

fn repair_encoded_word_spaces(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("=?") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        let Some(q1) = after_open.find('?') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let charset = &after_open[..q1];
        let after_q1 = &after_open[q1 + 1..];
        let Some(q2) = after_q1.find('?') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let encoding = &after_q1[..q2];
        let after_q2 = &after_q1[q2 + 1..];
        let Some(end) = after_q2.find("?=") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let payload = &after_q2[..end];
        out.push_str("=?");
        out.push_str(charset);
        out.push('?');
        out.push_str(encoding);
        out.push('?');
        if encoding.eq_ignore_ascii_case("q") {
            for ch in payload.chars() {
                if ch == ' ' {
                    out.push('_');
                } else {
                    out.push(ch);
                }
            }
        } else {
            for ch in payload.chars() {
                if ch != ' ' {
                    out.push(ch);
                }
            }
        }
        out.push_str("?=");
        rest = &after_q2[end + 2..];
    }
    out.push_str(rest);
    out
}

fn redecode_encoded_subjects_conn(conn: &Connection) {
    let rows: Vec<(u32, String, u32, String)> = {
        let Ok(mut stmt) = conn.prepare(
            "SELECT account_id, folder_path, uid, subject FROM messages WHERE subject LIKE '%=?%?=%'",
        ) else {
            return;
        };
        let Ok(mapped) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u32>(2)?,
                row.get::<_, String>(3)?,
            ))
        }) else {
            return;
        };
        mapped.filter_map(Result::ok).collect()
    };

    for (account_id, folder_path, uid, subject) in rows {
        if let Some(decoded) = decode_rfc2047_word(&subject) {
            if decoded != subject {
                let _ = conn.execute(
                    "UPDATE messages SET subject = ?1 WHERE account_id = ?2 AND folder_path = ?3 AND uid = ?4",
                    params![decoded, account_id, folder_path, uid],
                );
            }
        }
    }
}

fn unescape_quoted_str(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn clean_display_name(input: &str) -> String {
    let unescaped = unescape_quoted_str(input);
    let trimmed = unescaped.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        trimmed[1..trimmed.len() - 1].trim().to_string()
    } else {
        trimmed.to_string()
    }
}

fn clean_quoted_names_conn(conn: &Connection) {
    let msg_rows: Vec<(i64, String, String)> = {
        let Ok(mut stmt) = conn.prepare(
            "SELECT rowid, from_name, subject FROM messages \
             WHERE from_name LIKE '%\\%' OR from_name LIKE '\"%' OR subject LIKE '%\\%'",
        ) else {
            return;
        };
        let Ok(mapped) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        }) else {
            return;
        };
        mapped.filter_map(Result::ok).collect()
    };

    for (rowid, from_name, subject) in msg_rows {
        let new_from = clean_display_name(&from_name);
        let new_subject = unescape_quoted_str(&subject);
        if new_from != from_name || new_subject != subject {
            let _ = conn.execute(
                "UPDATE messages SET from_name = ?1, subject = ?2 WHERE rowid = ?3",
                params![new_from, new_subject, rowid],
            );
        }
    }

    let addr_rows: Vec<(String, String)> = {
        let Ok(mut stmt) = conn
            .prepare("SELECT email, name FROM addresses WHERE name LIKE '%\\%' OR name LIKE '\"%'")
        else {
            return;
        };
        let Ok(mapped) = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }) else {
            return;
        };
        mapped.filter_map(Result::ok).collect()
    };

    for (email, name) in addr_rows {
        let cleaned = clean_display_name(&name);
        if cleaned != name {
            let _ = conn.execute(
                "UPDATE addresses SET name = ?1 WHERE email = ?2",
                params![cleaned, email],
            );
        }
    }
}

fn recheck_suspicious_senders_conn(conn: &Connection) {
    for table in DOWNLOADED_TABLES {
        let sql = format!(
            "DELETE FROM {table} WHERE EXISTS (
                SELECT 1 FROM sender_checks s
                WHERE s.account_id = {table}.account_id
                  AND s.folder_path = {table}.folder_path
                  AND s.uid = {table}.uid
                  AND s.trust = 'suspicious'
            )"
        );
        let _ = conn.execute(&sql, []);
    }
    let _ = conn.execute("DELETE FROM sender_checks WHERE trust = 'suspicious'", []);
}

fn drop_unvouched_one_click_conn(conn: &Connection) {
    let _ = conn.execute(
        "UPDATE sender_checks
         SET unsubscribe = json_set(unsubscribe, '$.one_click', NULL)
         WHERE json_valid(unsubscribe)
           AND json_extract(unsubscribe, '$.one_click') IS NOT NULL
           AND (trust IN ('suspicious', 'fail')
                OR lower(ltrim(json_extract(unsubscribe, '$.one_click'))) NOT LIKE 'https://%')",
        [],
    );
}

fn drop_soft_broken_plain_bodies_conn(conn: &Connection) {
    let _ = conn.execute(
        "DELETE FROM bodies
         WHERE (instr(body, 'class=\"buzon-plain\"') > 0
                OR instr(body, 'sans-serif;white-space:pre-wrap') > 0)
           AND (instr(body, ' ' || char(10)) > 0
                OR instr(body, ' ' || char(13)) > 0)",
        [],
    );
}

fn seed_attachment_meta_conn(conn: &Connection) {
    let rows: Vec<(u32, String, u32, u32, String, i64)> = {
        let Ok(mut stmt) = conn.prepare(
            "SELECT account_id, folder_path, uid, idx, name, LENGTH(data) FROM attachments",
        ) else {
            return;
        };
        let Ok(mapped) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u32>(2)?,
                row.get::<_, u32>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
            ))
        }) else {
            return;
        };
        mapped.filter_map(Result::ok).collect()
    };

    for (account_id, folder_path, uid, idx, name, size) in rows {
        let bucket = type_bucket(&name);
        let keywords = type_keywords(&name);
        let _ = conn.execute(
            "INSERT OR IGNORE INTO attachment_meta
                (account_id, folder_path, uid, idx, name, mime, size, section, bucket, keywords)
             VALUES (?1, ?2, ?3, ?4, ?5, '', ?6, '', ?7, ?8)",
            params![
                account_id,
                folder_path,
                uid,
                idx,
                name,
                size.max(0),
                bucket,
                keywords
            ],
        );
        let _ = conn.execute(
            "INSERT OR IGNORE INTO attachment_scan (account_id, folder_path, uid)
             VALUES (?1, ?2, ?3)",
            params![account_id, folder_path, uid],
        );
    }
}
