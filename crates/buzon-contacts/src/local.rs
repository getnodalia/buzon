// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Buzón's own SQLite address book (`local_contacts.db`, schema v1), `.vcf` import/export,
//! vCard 2.1 quoted-printable decoding, and deterministic content UIDs.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags};
use sha2::{Digest, Sha256};

use crate::details::parse_vcard_fields;
use crate::vcard::split_vcard_line;

/// Reserved UID of Buzón's own local SQLite address book.
pub const LOCAL_BOOK_UID: &str = "buzon-local";

/// Current SQLite `PRAGMA user_version` for `local_contacts.db`.
pub const SCHEMA_VERSION: i64 = 1;

/// Maximum `.vcf` file size admitted on import (50 MiB).
pub const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Maximum single vCard size admitted (5 MiB).
pub const MAX_VCARD_BYTES: usize = 5 * 1024 * 1024;

const GROUP_WHERE: &str = "vcard LIKE '%X-EVOLUTION-LIST:TRUE%' OR vcard LIKE '%KIND:group%'";

const UNRESERVED: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";

/// Summary counters returned by `.vcf` imports into the local address book.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportOutcome {
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
    pub errors: usize,
    pub failed_files: Vec<String>,
}

/// Errors produced by local address book operations that can be localized by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalError {
    MissingFields,
    ContactTooLarge,
    Utf16Unsupported,
    NotTextFile,
    FileTooLarge { limit_mb: u64 },
    NewerSchema { version: i64 },
    Other(String),
}

impl std::fmt::Display for LocalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingFields => {
                write!(
                    f,
                    "A contact needs a name, an email address or a phone number"
                )
            }
            Self::ContactTooLarge => write!(f, "The contact is too large"),
            Self::Utf16Unsupported => write!(f, "UTF-16 files are not supported"),
            Self::NotTextFile => write!(f, "The file is not a text file"),
            Self::FileTooLarge { limit_mb } => {
                write!(f, "The file is larger than {limit_mb} MB")
            }
            Self::NewerSchema { version } => {
                write!(
                    f,
                    "the local address book is from a newer Buzón (schema {version})"
                )
            }
            Self::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for LocalError {}

/// Path to `local_contacts.db` under Buzón's data directory.
pub fn db_path() -> Option<PathBuf> {
    Some(
        buzon_config::data_base()?
            .join("buzon")
            .join("local_contacts.db"),
    )
}

/// Paths watched for filesystem changes (`local_contacts.db`, `-journal`, `-wal`).
pub fn db_paths() -> Vec<PathBuf> {
    let Some(base) = db_path() else {
        return Vec::new();
    };
    let mut paths = vec![base.clone()];
    let mut journal = base.as_os_str().to_os_string();
    journal.push("-journal");
    paths.push(PathBuf::from(journal));
    let mut wal = base.as_os_str().to_os_string();
    wal.push("-wal");
    paths.push(PathBuf::from(wal));
    paths
}

/// Returns `true` when `local_contacts.db` exists on disk.
pub fn exists() -> bool {
    db_path().is_some_and(|p| p.exists())
}

/// Generates a 24-character random UID suffix prefixed with `"buzon-"`.
pub fn random_uid() -> String {
    let mut raw = [0u8; 24];
    let _ = getrandom::fill(&mut raw);
    let mut out = String::with_capacity(6 + 24);
    out.push_str("buzon-");
    for b in raw {
        let ch = UNRESERVED[(b as usize) % UNRESERVED.len()] as char;
        out.push(ch);
    }
    out
}

/// Computes the deterministic content-based UID used during `.vcf` imports for cards lacking `UID`.
pub fn content_uid(vcard: &str) -> String {
    let normalized = vcard.replace("\r\n", "\n");
    let trimmed = normalized.trim();
    let digest = Sha256::digest(trimmed.as_bytes());
    let mut out = String::with_capacity(6 + 24);
    out.push_str("buzon-");
    for byte in &digest[..12] {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Inserts `UID:{uid}\r\n` immediately before the last `END:VCARD` marker (case-insensitive).
pub fn insert_uid(vcard: &str, uid: &str) -> String {
    let lower = vcard.to_ascii_lowercase();
    let Some(pos) = lower.rfind("end:vcard") else {
        return vcard.to_string();
    };
    let head = &vcard[..pos];
    let tail = &vcard[pos..];
    let sep = if head.is_empty() || head.ends_with('\n') {
        ""
    } else {
        "\r\n"
    };
    format!("{head}{sep}UID:{uid}\r\n{tail}")
}

/// Decodes raw `.vcf` bytes into UTF-8 text, rejecting UTF-16 BOMs and NUL bytes and falling
/// back to Latin-1 for invalid UTF-8 sequences.
pub fn decode_text(bytes: &[u8]) -> Result<String, LocalError> {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return Err(LocalError::Utf16Unsupported);
    }
    if bytes.contains(&0x00) {
        return Err(LocalError::NotTextFile);
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(body) {
        Ok(text) => Ok(text.to_string()),
        Err(_) => Ok(body.iter().map(|&b| b as char).collect()),
    }
}

/// Splits a `.vcf` text stream into CRLF-normalized vCard blocks plus a count of truncated cards.
pub fn split_vcards(text: &str) -> (Vec<String>, usize) {
    let mut cards = Vec::new();
    let mut truncated = 0usize;
    let mut current: Option<Vec<&str>> = None;

    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim_end();
        if trimmed.eq_ignore_ascii_case("BEGIN:VCARD") {
            if current.is_some() {
                truncated += 1;
            }
            current = Some(vec![line]);
            continue;
        }
        if let Some(buf) = current.as_mut() {
            buf.push(line);
            if trimmed.eq_ignore_ascii_case("END:VCARD") {
                let mut card = buf.join("\r\n");
                card.push_str("\r\n");
                cards.push(card);
                current = None;
            }
        }
    }
    if current.is_some() {
        truncated += 1;
    }
    (cards, truncated)
}

/// Decodes vCard 2.1 `ENCODING=QUOTED-PRINTABLE` lines inside a single card block.
pub fn decode_quoted_printable(block: &str) -> String {
    let lines: Vec<&str> = block.split("\r\n").flat_map(|s| s.split('\n')).collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut idx = 0usize;

    while idx < lines.len() {
        let line = lines[idx];
        let Some((prop, raw_val)) = split_vcard_line(line) else {
            out.push(line.to_string());
            idx += 1;
            continue;
        };
        let mut parts = prop.split(';');
        let prop_name = parts.next().unwrap_or("");
        let params: Vec<&str> = parts.collect();
        let is_qp = params.iter().any(|p| {
            let trimmed = p.trim();
            trimmed.eq_ignore_ascii_case("QUOTED-PRINTABLE")
                || trimmed.eq_ignore_ascii_case("ENCODING=QUOTED-PRINTABLE")
        });
        if !is_qp {
            out.push(line.to_string());
            idx += 1;
            continue;
        }

        // Determine charset (default UTF-8) and strip QP / CHARSET parameters.
        let mut use_utf8 = true;
        let mut kept_params: Vec<&str> = Vec::new();
        for p in params {
            let trimmed = p.trim();
            if trimmed.eq_ignore_ascii_case("QUOTED-PRINTABLE")
                || trimmed.eq_ignore_ascii_case("ENCODING=QUOTED-PRINTABLE")
            {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                if k.trim().eq_ignore_ascii_case("CHARSET") {
                    let cs = v.trim().trim_matches('"');
                    use_utf8 = cs.is_empty() || cs.eq_ignore_ascii_case("UTF-8");
                    continue;
                }
            }
            kept_params.push(p);
        }

        // Join RFC 2045 soft line breaks ending with `=`.
        let mut joined = raw_val.to_string();
        while joined.ends_with('=') && idx + 1 < lines.len() {
            joined.pop();
            idx += 1;
            joined.push_str(lines[idx]);
        }

        let decoded_bytes = decode_qp_bytes(&joined);
        let decoded_str = if use_utf8 {
            match String::from_utf8(decoded_bytes.clone()) {
                Ok(s) => s,
                Err(_) => decoded_bytes.iter().map(|&b| b as char).collect(),
            }
        } else {
            decoded_bytes.iter().map(|&b| b as char).collect()
        };
        let normalized = decoded_str.replace("\r\n", "\\n").replace('\n', "\\n");

        let mut rebuilt = String::from(prop_name);
        for p in kept_params {
            rebuilt.push(';');
            rebuilt.push_str(p);
        }
        rebuilt.push(':');
        rebuilt.push_str(&normalized);
        out.push(rebuilt);
        idx += 1;
    }

    let mut result = out.join("\r\n");
    if block.ends_with('\n') && !result.ends_with("\r\n") {
        result.push_str("\r\n");
    }
    result
}

fn decode_qp_bytes(input: &str) -> Vec<u8> {
    let raw = input.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'=' && i + 2 < raw.len() {
            if let (Some(hi), Some(lo)) = (hex_val(raw[i + 1]), hex_val(raw[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Opens the local contacts database at `path` for writing, creating it with `0600` permissions
/// and initializing schema v1 if needed. Does not modify existing v1 DB bytes until written.
pub fn open_at(path: &Path) -> Result<Connection, LocalError> {
    if let Some(parent) = path.parent() {
        buzon_config::private_dir(parent).map_err(|e| LocalError::Other(e.to_string()))?;
    }
    if !path.exists() {
        let mut opts = OpenOptions::new();
        opts.write(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        opts.open(path)
            .map_err(|e| LocalError::Other(e.to_string()))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }

    let conn = Connection::open(path).map_err(|e| LocalError::Other(e.to_string()))?;
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| LocalError::Other(e.to_string()))?;
    if version > SCHEMA_VERSION {
        return Err(LocalError::NewerSchema { version });
    }
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(|e| LocalError::Other(e.to_string()))?;
    if version < SCHEMA_VERSION {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS contact (
                uid TEXT PRIMARY KEY,
                vcard TEXT NOT NULL,
                name TEXT NOT NULL,
                updated INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS contact_email (
                uid TEXT NOT NULL REFERENCES contact(uid) ON DELETE CASCADE,
                email_lower TEXT NOT NULL,
                email TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS contact_email_idx ON contact_email(email_lower);
            PRAGMA user_version = 1;",
        )
        .map_err(|e| LocalError::Other(e.to_string()))?;
    }
    Ok(conn)
}

/// Opens the local contacts database at `path` strictly read-only without touching file mtime/bytes.
pub fn open_read_at(path: &Path) -> Result<Option<Connection>, LocalError> {
    if !path.exists() {
        return Ok(None);
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_URI;
    let conn =
        Connection::open_with_flags(path, flags).map_err(|e| LocalError::Other(e.to_string()))?;
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| LocalError::Other(e.to_string()))?;
    if version == 0 {
        return Ok(None);
    }
    if version > SCHEMA_VERSION {
        return Err(LocalError::NewerSchema { version });
    }
    Ok(Some(conn))
}

fn open_default() -> Result<Connection, LocalError> {
    let path = db_path().ok_or_else(|| LocalError::Other("no data directory".into()))?;
    open_at(&path)
}

fn open_read_default() -> Result<Option<Connection>, LocalError> {
    let Some(path) = db_path() else {
        return Ok(None);
    };
    open_read_at(&path)
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

enum UpsertStatus {
    Added(String),
    Updated(String),
}

fn upsert_card(
    conn: &Connection,
    vcard: &str,
    stable_uid: bool,
) -> Result<UpsertStatus, LocalError> {
    if vcard.len() > MAX_VCARD_BYTES {
        return Err(LocalError::ContactTooLarge);
    }
    let details = parse_vcard_fields(vcard).ok_or(LocalError::MissingFields)?;
    let (uid, stored_vcard) = if details.eds_uid.is_empty() {
        let generated = if stable_uid {
            content_uid(vcard)
        } else {
            random_uid()
        };
        let patched = insert_uid(vcard, &generated);
        (generated, patched)
    } else {
        (details.eds_uid.clone(), vcard.to_string())
    };

    let existed: bool = conn
        .query_row(
            "SELECT 1 FROM contact WHERE uid = ?1",
            params![&uid],
            |_| Ok(true),
        )
        .unwrap_or(false);

    let updated = now_unix();
    conn.execute(
        "INSERT OR REPLACE INTO contact (uid, vcard, name, updated) VALUES (?1, ?2, ?3, ?4)",
        params![&uid, &stored_vcard, &details.name, updated],
    )
    .map_err(|e| LocalError::Other(e.to_string()))?;

    conn.execute("DELETE FROM contact_email WHERE uid = ?1", params![&uid])
        .map_err(|e| LocalError::Other(e.to_string()))?;

    if !details.is_group() {
        for email in &details.emails {
            let trimmed = email.value.trim();
            if trimmed.is_empty() {
                continue;
            }
            conn.execute(
                "INSERT INTO contact_email (uid, email_lower, email) VALUES (?1, ?2, ?3)",
                params![&uid, trimmed.to_lowercase(), trimmed],
            )
            .map_err(|e| LocalError::Other(e.to_string()))?;
        }
    }

    if existed {
        Ok(UpsertStatus::Updated(uid))
    } else {
        Ok(UpsertStatus::Added(uid))
    }
}

/// Inserts a new contact or group into `conn`, returning its UID.
pub fn create_in(conn: &Connection, vcard: &str) -> Result<String, LocalError> {
    match upsert_card(conn, vcard, false)? {
        UpsertStatus::Added(uid) | UpsertStatus::Updated(uid) => Ok(uid),
    }
}

/// Modifies an existing contact or group in `conn`, returning its UID.
pub fn modify_in(conn: &Connection, vcard: &str) -> Result<String, LocalError> {
    create_in(conn, vcard)
}

/// Deletes a contact or group by UID from `conn`.
pub fn delete_in(conn: &Connection, uid: &str) -> Result<(), LocalError> {
    conn.execute("DELETE FROM contact WHERE uid = ?1", params![uid])
        .map_err(|e| LocalError::Other(e.to_string()))?;
    Ok(())
}

/// Imports a slice of raw vCard blocks into `conn` in a single SQLite transaction.
pub fn upsert_all_in(conn: &mut Connection, cards: &[String]) -> Result<ImportOutcome, LocalError> {
    let mut outcome = ImportOutcome::default();
    let mut seen: HashSet<String> = HashSet::new();

    let tx = conn
        .transaction()
        .map_err(|e| LocalError::Other(e.to_string()))?;
    for raw_card in cards {
        let decoded = decode_quoted_printable(raw_card);
        if decoded.len() > MAX_VCARD_BYTES {
            outcome.errors += 1;
            continue;
        }
        let Some(details) = parse_vcard_fields(&decoded) else {
            outcome.skipped += 1;
            continue;
        };
        let uid = if details.eds_uid.is_empty() {
            content_uid(&decoded)
        } else {
            details.eds_uid.clone()
        };
        if !seen.insert(uid) {
            outcome.skipped += 1;
            continue;
        }
        match upsert_card(&tx, &decoded, true) {
            Ok(UpsertStatus::Added(_)) => outcome.added += 1,
            Ok(UpsertStatus::Updated(_)) => outcome.updated += 1,
            Err(LocalError::MissingFields) => outcome.skipped += 1,
            Err(_) => outcome.errors += 1,
        }
    }
    tx.commit().map_err(|e| LocalError::Other(e.to_string()))?;
    Ok(outcome)
}

/// Imports a single `.vcf` file into `conn`.
pub fn import_file_in(conn: &mut Connection, path: &Path) -> Result<ImportOutcome, LocalError> {
    let meta = fs::metadata(path).map_err(|e| LocalError::Other(e.to_string()))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(LocalError::FileTooLarge {
            limit_mb: MAX_FILE_BYTES / (1024 * 1024),
        });
    }
    let bytes = fs::read(path).map_err(|e| LocalError::Other(e.to_string()))?;
    let text = decode_text(&bytes)?;
    let (cards, truncated) = split_vcards(&text);
    let mut outcome = upsert_all_in(conn, &cards)?;
    outcome.errors += truncated;
    Ok(outcome)
}

/// Lists all stored vCards in `conn` ordered by `name COLLATE NOCASE, uid`.
pub fn list_vcards_in(conn: &Connection) -> Result<Vec<String>, LocalError> {
    let mut stmt = conn
        .prepare("SELECT vcard FROM contact ORDER BY name COLLATE NOCASE, uid")
        .map_err(|e| LocalError::Other(e.to_string()))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| LocalError::Other(e.to_string()))?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Fetches a single vCard by UID from `conn`.
pub fn vcard_by_uid_in(conn: &Connection, uid: &str) -> Result<Option<String>, LocalError> {
    let mut stmt = conn
        .prepare("SELECT vcard FROM contact WHERE uid = ?1")
        .map_err(|e| LocalError::Other(e.to_string()))?;
    match stmt.query_row(params![uid], |row| row.get::<_, String>(0)) {
        Ok(card) => Ok(Some(card)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(LocalError::Other(e.to_string())),
    }
}

/// Lists all group vCards in `conn`.
pub fn group_vcards_in(conn: &Connection) -> Result<Vec<String>, LocalError> {
    let sql = format!("SELECT vcard FROM contact WHERE {GROUP_WHERE}");
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| LocalError::Other(e.to_string()))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| LocalError::Other(e.to_string()))?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Lists `(name, email)` pairs from the indexed email table of `conn`.
pub fn emails_in(conn: &Connection) -> Result<Vec<(String, String)>, LocalError> {
    let mut stmt = conn
        .prepare(
            "SELECT c.name, e.email
             FROM contact_email e
             JOIN contact c ON c.uid = e.uid
             ORDER BY c.name COLLATE NOCASE, e.email_lower",
        )
        .map_err(|e| LocalError::Other(e.to_string()))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| LocalError::Other(e.to_string()))?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Lists `(email_lower, uid)` pairs for contacts whose stored vCard contains a `PHOTO` line.
pub fn photo_entries_in(conn: &Connection) -> Result<Vec<(String, String)>, LocalError> {
    let mut stmt = conn
        .prepare(
            "SELECT e.email_lower, c.uid
             FROM contact c
             JOIN contact_email e ON c.uid = e.uid
             WHERE c.vcard LIKE '%' || char(10) || 'PHOTO%'",
        )
        .map_err(|e| LocalError::Other(e.to_string()))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| LocalError::Other(e.to_string()))?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Counts non-group people stored in `conn`.
pub fn count_in(conn: &Connection) -> Result<usize, LocalError> {
    let sql = format!("SELECT COUNT(*) FROM contact WHERE NOT ({GROUP_WHERE})");
    let n: i64 = conn
        .query_row(&sql, [], |row| row.get(0))
        .map_err(|e| LocalError::Other(e.to_string()))?;
    Ok(n.max(0) as usize)
}

/// Exports all vCards in `conn` to `path` with `0600` permissions.
pub fn export_to_in(conn: &Connection, path: &Path) -> Result<usize, LocalError> {
    let cards = list_vcards_in(conn)?;
    let mut text = String::new();
    for card in &cards {
        text.push_str(card.trim_end_matches(['\r', '\n']));
        text.push_str("\r\n");
    }
    buzon_config::write_private(path, &text).map_err(|e| LocalError::Other(e.to_string()))?;
    Ok(cards.len())
}

// --- Default-path public functions ---

/// Creates a contact or group in Buzón's default local address book.
pub fn create(vcard: &str) -> Result<String, LocalError> {
    let conn = open_default()?;
    create_in(&conn, vcard)
}

/// Modifies a contact or group in Buzón's default local address book.
pub fn modify(vcard: &str) -> Result<String, LocalError> {
    let conn = open_default()?;
    modify_in(&conn, vcard)
}

/// Deletes a contact or group by UID from Buzón's default local address book.
pub fn delete(uid: &str) -> Result<(), LocalError> {
    let conn = open_default()?;
    delete_in(&conn, uid)
}

/// Removes all contacts and groups from Buzón's default local address book, returning the count removed.
pub fn delete_all() -> Result<usize, LocalError> {
    let Some(path) = db_path() else {
        return Ok(0);
    };
    if !path.exists() {
        return Ok(0);
    }
    let conn = open_at(&path)?;
    let removed = conn
        .execute("DELETE FROM contact", [])
        .map_err(|e| LocalError::Other(e.to_string()))?;
    Ok(removed)
}

/// Lists all vCards stored in Buzón's default local address book.
pub fn list_vcards() -> Vec<String> {
    match open_read_default() {
        Ok(Some(conn)) => list_vcards_in(&conn).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Fetches a single vCard by UID from Buzón's default local address book.
pub fn vcard_by_uid(uid: &str) -> Option<String> {
    match open_read_default() {
        Ok(Some(conn)) => vcard_by_uid_in(&conn, uid).ok().flatten(),
        _ => None,
    }
}

/// Lists all group vCards stored in Buzón's default local address book.
pub fn group_vcards() -> Vec<String> {
    match open_read_default() {
        Ok(Some(conn)) => group_vcards_in(&conn).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Lists `(name, email)` pairs from Buzón's default local address book.
pub fn emails() -> Vec<(String, String)> {
    match open_read_default() {
        Ok(Some(conn)) => emails_in(&conn).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Lists `(email_lower, uid)` photo entries from Buzón's default local address book.
pub fn photo_entries() -> Vec<(String, String)> {
    match open_read_default() {
        Ok(Some(conn)) => photo_entries_in(&conn).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Counts non-group people stored in Buzón's default local address book.
pub fn count() -> usize {
    match open_read_default() {
        Ok(Some(conn)) => count_in(&conn).unwrap_or(0),
        _ => 0,
    }
}

/// Exports Buzón's default local address book to `path` with `0600` permissions.
pub fn export_to(path: &Path) -> Result<usize, LocalError> {
    let Some(conn) = open_read_default()? else {
        buzon_config::write_private(path, "").map_err(|e| LocalError::Other(e.to_string()))?;
        return Ok(0);
    };
    export_to_in(&conn, path)
}

/// Imports multiple `.vcf` files into Buzón's default local address book, continuing past
/// per-file failures and formatting error messages via `format_error`.
pub fn import_files_with<F>(paths: &[PathBuf], mut format_error: F) -> ImportOutcome
where
    F: FnMut(&LocalError) -> String,
{
    let mut total = ImportOutcome::default();
    let mut conn = match open_default() {
        Ok(c) => c,
        Err(err) => {
            for path in paths {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                total
                    .failed_files
                    .push(format!("{name}: {}", format_error(&err)));
            }
            return total;
        }
    };

    for path in paths {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        match import_file_in(&mut conn, path) {
            Ok(part) => {
                total.added += part.added;
                total.updated += part.updated;
                total.skipped += part.skipped;
                total.errors += part.errors;
            }
            Err(err) => {
                total
                    .failed_files
                    .push(format!("{name}: {}", format_error(&err)));
            }
        }
    }
    total
}

/// Imports multiple `.vcf` files using default English error messages.
pub fn import_files(paths: &[PathBuf]) -> ImportOutcome {
    import_files_with(paths, |e| e.to_string())
}
