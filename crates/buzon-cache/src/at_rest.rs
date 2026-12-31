// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! At-rest SQLCipher 4 protection, raw key management, and atomic plaintext/encrypted conversion.

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use rusqlite::{Connection, ErrorCode, OpenFlags};

const PLAIN_MAGIC: &[u8; 16] = b"SQLite format 3\0";
const SIDECARS: [&str; 3] = ["-wal", "-shm", "-journal"];
const REWRITE_SUFFIX: &str = ".rewrite";

const CIPHER_SETTINGS: [(&str, &str); 6] = [
    ("cipher", "aes-256-cbc"),
    ("cipher_page_size", "4096"),
    ("cipher_hmac_algorithm", "HMAC_SHA512"),
    ("cipher_kdf_algorithm", "PBKDF2_HMAC_SHA512"),
    ("cipher_plaintext_header_size", "0"),
    ("cipher_memory_security", "1"),
];

/// Raw 256-bit SQLCipher key encoded as 64 lowercase hexadecimal characters.
#[derive(Clone, PartialEq, Eq)]
pub struct Key(Arc<str>);

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(..)")
    }
}

impl Key {
    /// Generates a fresh 256-bit key using the OS cryptographic RNG.
    pub fn generate() -> Result<Self, String> {
        let mut raw = [0u8; 32];
        if let Err(err) = getrandom::fill(&mut raw) {
            return Err(format!("no random bytes for a key: {err}"));
        }
        let mut hex = String::with_capacity(64);
        for byte in raw {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{byte:02x}");
        }
        for slot in &mut raw {
            // Best-effort scrub of stack key material.
            unsafe { std::ptr::write_volatile(slot, 0) };
        }
        Ok(Self(Arc::from(hex)))
    }

    /// Parses a 64-character hexadecimal key string, trimming surrounding whitespace.
    pub fn from_hex(text: &str) -> Option<Self> {
        let trimmed = text.trim();
        if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(Self(Arc::from(trimmed.to_ascii_lowercase())))
    }

    /// Hexadecimal representation stored in the OS keyring.
    pub fn hex(&self) -> &str {
        &self.0
    }

    fn sql_literal(&self) -> String {
        format!("x'{}'", self.0)
    }
}

/// Active cache storage protection mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Protection {
    Encrypted(Key),
    Plain,
}

/// On-disk state of a cache database file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    Missing,
    Plain,
    Encrypted,
}

/// Abstraction over secret storage (OS keyring in production, in-memory map in tests).
pub trait KeyStore {
    fn read(&self) -> Result<Option<String>, String>;
    fn store(&self, key: &Key) -> Result<(), String>;
}

/// Failure encountered while unlocking or converting the on-disk cache.
#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    KeyringUnavailable(String),
    KeyMissing,
    WrongKey(String),
    Conversion(String),
    Storage(String),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KeyringUnavailable(e) => write!(f, "the keyring is unavailable: {e}"),
            Self::KeyMissing => write!(f, "the keyring holds no key for the encrypted cache"),
            Self::WrongKey(e) => write!(f, "the keyring's key does not open the cache: {e}"),
            Self::Conversion(e) => write!(f, "the cache could not be converted: {e}"),
            Self::Storage(e) => write!(f, "the cache could not be read: {e}"),
        }
    }
}

impl std::error::Error for Problem {}

/// Progress stage reported during cache unlock or conversion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Keyring,
    Copying {
        encrypt: bool,
        staging: PathBuf,
        expected: u64,
    },
    Checking {
        encrypt: bool,
    },
}

static UNLOCKED: OnceLock<Protection> = OnceLock::new();

/// Records the process-wide cache protection mode after startup unlock completes.
pub fn unlock(protection: Protection) {
    let _ = UNLOCKED.set(protection);
}

/// Returns the process-wide unlocked cache protection mode, or an error if still locked.
pub fn unlocked() -> rusqlite::Result<Protection> {
    UNLOCKED.get().cloned().ok_or_else(|| {
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CANTOPEN),
            Some("the mail cache is locked".to_string()),
        )
    })
}

/// Builds a sidecar path by appending `suffix` directly to `db`'s filename.
pub fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(db.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn remove_sidecars(db: &Path) -> io::Result<()> {
    for suffix in SIDECARS {
        remove_if_present(&sidecar(db, suffix))?;
    }
    Ok(())
}

fn remove_staging(db: &Path) {
    let staging = sidecar(db, REWRITE_SUFFIX);
    let _ = remove_if_present(&staging);
    let _ = remove_sidecars(&staging);
}

/// Removes `db`, its WAL/SHM/journal sidecars, and any leftover staging rewrite files.
pub fn remove_cache(db: &Path) -> io::Result<()> {
    remove_if_present(db)?;
    remove_sidecars(db)?;
    let staging = sidecar(db, REWRITE_SUFFIX);
    remove_if_present(&staging)?;
    remove_sidecars(&staging)?;
    Ok(())
}

fn query_pragma_text(conn: &Connection, name: &str) -> rusqlite::Result<String> {
    let sql = format!("PRAGMA {name}");
    conn.query_row(&sql, [], |row| match row.get_ref(0)? {
        rusqlite::types::ValueRef::Text(bytes) => Ok(String::from_utf8_lossy(bytes).into_owned()),
        rusqlite::types::ValueRef::Integer(n) => Ok(n.to_string()),
        rusqlite::types::ValueRef::Real(n) => Ok(n.to_string()),
        rusqlite::types::ValueRef::Null => Ok(String::new()),
        rusqlite::types::ValueRef::Blob(_) => Ok(String::new()),
    })
}

fn misuse(detail: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_MISUSE),
        Some(detail.into()),
    )
}

/// Verifies that `conn` is readable and matches every required SQLCipher 4 cipher pragma.
pub fn check_cipher(conn: &Connection) -> rusqlite::Result<()> {
    let _count: i64 = conn.query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))?;

    let version = query_pragma_text(conn, "cipher_version")?;
    if !version.starts_with("4.") {
        return Err(misuse(format!(
            "unexpected cipher settings: cipher_version={version}"
        )));
    }

    for (pragma, expected) in CIPHER_SETTINGS {
        let actual = query_pragma_text(conn, pragma)?;
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(misuse(format!(
                "unexpected cipher settings: {pragma}={actual} (expected {expected})"
            )));
        }
    }
    Ok(())
}

/// Opens a SQLite/SQLCipher connection at `path` and validates cipher settings when encrypted.
pub fn connect(
    path: &Path,
    flags: OpenFlags,
    protection: &Protection,
) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(path, flags)?;
    if let Protection::Encrypted(key) = protection {
        conn.pragma_update(None, "cipher_memory_security", "ON")?;
        conn.pragma_update(None, "key", key.sql_literal())?;
        check_cipher(&conn)?;
    }
    Ok(conn)
}

/// Inspects `db` on disk to classify it as missing, plaintext SQLite, or encrypted SQLCipher.
pub fn file_state(db: &Path) -> io::Result<FileState> {
    let mut file = match File::open(db) {
        Ok(f) => f,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(FileState::Missing),
        Err(err) => return Err(err),
    };

    let mut header = [0u8; 16];
    let mut read = 0usize;
    while read < header.len() {
        match file.read(&mut header[read..])? {
            0 => break,
            n => read += n,
        }
    }

    if read == header.len() && &header == PLAIN_MAGIC {
        return Ok(FileState::Plain);
    }
    if read > 0 {
        return Ok(FileState::Encrypted);
    }

    let wal_len = fs::metadata(sidecar(db, "-wal"))
        .map(|m| m.len())
        .unwrap_or(0);
    if wal_len == 0 {
        return Ok(FileState::Missing);
    }

    let probe =
        Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE).and_then(|conn| {
            conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
                r.get::<_, i64>(0)
            })
        });
    match probe {
        Ok(_) => Ok(FileState::Plain),
        Err(_) => Ok(FileState::Encrypted),
    }
}

fn existing_key(keys: &dyn KeyStore, report: &dyn Fn(Step)) -> Result<Key, Problem> {
    report(Step::Keyring);
    let stored = keys.read().map_err(Problem::KeyringUnavailable)?;
    let Some(raw) = stored else {
        return Err(Problem::KeyMissing);
    };
    Key::from_hex(&raw)
        .ok_or_else(|| Problem::WrongKey("the stored cache key is not valid hex".to_string()))
}

fn key_or_new(keys: &dyn KeyStore, report: &dyn Fn(Step)) -> Result<Key, Problem> {
    report(Step::Keyring);
    if let Some(raw) = keys.read().map_err(Problem::KeyringUnavailable)? {
        return Key::from_hex(&raw)
            .ok_or_else(|| Problem::WrongKey("the stored cache key is not valid hex".to_string()));
    }
    let fresh = Key::generate().map_err(Problem::KeyringUnavailable)?;
    keys.store(&fresh).map_err(Problem::KeyringUnavailable)?;
    let verified = keys
        .read()
        .map_err(Problem::KeyringUnavailable)?
        .and_then(|raw| Key::from_hex(&raw));
    if verified.as_ref() != Some(&fresh) {
        return Err(Problem::KeyringUnavailable(
            "the keyring did not keep the new cache key".to_string(),
        ));
    }
    Ok(fresh)
}

fn is_not_a_database(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(code, _) if code.code == ErrorCode::NotADatabase
    )
}

/// Ensures `db` matches the requested encryption state without progress reporting.
pub fn prepare(db: &Path, encrypt: bool, keys: &dyn KeyStore) -> Result<Protection, Problem> {
    prepare_reporting(db, encrypt, keys, &|_| {})
}

/// Ensures `db` matches `encrypt`, converting in place via `sqlcipher_export` when needed.
pub fn prepare_reporting(
    db: &Path,
    encrypt: bool,
    keys: &dyn KeyStore,
    report: &dyn Fn(Step),
) -> Result<Protection, Problem> {
    remove_staging(db);
    let state = file_state(db).map_err(|e| Problem::Storage(e.to_string()))?;

    match (state, encrypt) {
        (FileState::Missing | FileState::Plain, false) => Ok(Protection::Plain),
        (FileState::Missing, true) => {
            let _ = remove_sidecars(db);
            let key = key_or_new(keys, report)?;
            Ok(Protection::Encrypted(key))
        }
        (FileState::Plain, true) => {
            let key = key_or_new(keys, report)?;
            let target = Protection::Encrypted(key);
            convert_reporting(db, &Protection::Plain, &target, report)
                .map_err(Problem::Conversion)?;
            tracing::info!("encrypted mail cache at {}", db.display());
            Ok(target)
        }
        (FileState::Encrypted, desired_encrypt) => {
            let key = existing_key(keys, report)?;
            let current = Protection::Encrypted(key);
            if let Err(err) = connect(db, OpenFlags::SQLITE_OPEN_READ_WRITE, &current) {
                return Err(if is_not_a_database(&err) {
                    Problem::WrongKey(err.to_string())
                } else {
                    Problem::Storage(err.to_string())
                });
            }
            if desired_encrypt {
                Ok(current)
            } else {
                convert_reporting(db, &current, &Protection::Plain, report)
                    .map_err(Problem::Conversion)?;
                tracing::info!("decrypted mail cache at {}", db.display());
                Ok(Protection::Plain)
            }
        }
    }
}

fn create_staging_file(staging: &Path) -> Result<(), String> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(staging)
        .map(|_| ())
        .map_err(|e| format!("create staging {}: {e}", staging.display()))
}

fn table_counts(conn: &Connection) -> Result<Vec<(String, i64)>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND rootpage > 0 ORDER BY name",
        )
        .map_err(|e| format!("list tables: {e}"))?;
    let names: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .map_err(|e| format!("read table names: {e}"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| format!("collect table names: {e}"))?;

    let mut counts = Vec::with_capacity(names.len());
    for name in names {
        let escaped = name.replace('"', "\"\"");
        let sql = format!("SELECT count(*) FROM \"{escaped}\"");
        let count: i64 = conn
            .query_row(&sql, [], |row| row.get(0))
            .map_err(|e| format!("count rows in {name}: {e}"))?;
        counts.push((name, count));
    }
    Ok(counts)
}

fn expected_converted_bytes(conn: &Connection, encrypt: bool) -> u64 {
    let page_count: i64 = conn
        .pragma_query_value(None, "page_count", |r| r.get(0))
        .unwrap_or(0);
    let freelist_count: i64 = conn
        .pragma_query_value(None, "freelist_count", |r| r.get(0))
        .unwrap_or(0);
    let page_size: i64 = conn
        .pragma_query_value(None, "page_size", |r| r.get(0))
        .unwrap_or(4096);
    let used = page_count.saturating_sub(freelist_count).max(0) as u64 * page_size.max(0) as u64;
    if encrypt {
        (used / 4016) * 4096
    } else {
        (used / 4096) * 4016
    }
}

fn swap_in(db: &Path, staging: &Path) -> Result<(), String> {
    let wal_len = fs::metadata(sidecar(db, "-wal"))
        .map(|m| m.len())
        .unwrap_or(0);
    if wal_len > 0 {
        return Err(format!("{} is still in use", db.display()));
    }
    remove_sidecars(db).map_err(|e| format!("remove sidecars: {e}"))?;
    File::open(staging)
        .and_then(|f| f.sync_all())
        .map_err(|e| format!("sync staging file: {e}"))?;
    fs::rename(staging, db).map_err(|e| format!("replace {}: {e}", db.display()))?;
    if let Some(parent) = db.parent() {
        let _ = File::open(parent).and_then(|dir| dir.sync_all());
    }
    Ok(())
}

/// Converts `db` atomically between `from` and `to` protection modes.
pub fn convert(db: &Path, from: &Protection, to: &Protection) -> Result<(), String> {
    convert_reporting(db, from, to, &|_| {})
}

fn convert_reporting(
    db: &Path,
    from: &Protection,
    to: &Protection,
    report: &dyn Fn(Step),
) -> Result<(), String> {
    remove_staging(db);
    let staging = sidecar(db, REWRITE_SUFFIX);
    let result = (|| {
        create_staging_file(&staging)?;
        let encrypt = matches!(to, Protection::Encrypted(_));

        let (version, counts) = {
            let src = connect(db, OpenFlags::SQLITE_OPEN_READ_WRITE, from)
                .map_err(|e| format!("open source: {e}"))?;
            let version: i64 = src
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .map_err(|e| format!("read user_version: {e}"))?;
            let expected = expected_converted_bytes(&src, encrypt);
            report(Step::Copying {
                encrypt,
                staging: staging.clone(),
                expected,
            });
            let counts = table_counts(&src)?;

            let staging_str = staging
                .to_str()
                .ok_or_else(|| "staging path is not valid UTF-8".to_string())?;
            let key_arg = match to {
                Protection::Encrypted(key) => key.sql_literal(),
                Protection::Plain => String::new(),
            };
            src.execute(
                "ATTACH DATABASE ?1 AS rewrite KEY ?2",
                rusqlite::params![staging_str, key_arg],
            )
            .map_err(|e| format!("attach rewrite db: {e}"))?;
            src.query_row("SELECT sqlcipher_export('rewrite')", [], |_| Ok(()))
                .map_err(|e| format!("sqlcipher_export: {e}"))?;

            report(Step::Checking { encrypt });
            src.execute_batch(&format!(
                "PRAGMA rewrite.user_version = {version}; DETACH DATABASE rewrite;"
            ))
            .map_err(|e| format!("finish export: {e}"))?;
            (version, counts)
        };

        {
            let copy = connect(&staging, OpenFlags::SQLITE_OPEN_READ_ONLY, to)
                .map_err(|e| format!("verify converted copy: {e}"))?;
            let check: String = copy
                .pragma_query_value(None, "quick_check", |r| r.get(0))
                .map_err(|e| format!("quick_check: {e}"))?;
            if check != "ok" {
                return Err(format!("quick_check failed: {check}"));
            }
            let copy_version: i64 = copy
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .map_err(|e| format!("read converted user_version: {e}"))?;
            if copy_version != version {
                return Err(format!(
                    "user_version mismatch: got {copy_version}, expected {version}"
                ));
            }
            let copy_counts = table_counts(&copy)?;
            if copy_counts != counts {
                return Err("table row counts changed during conversion".to_string());
            }
        }

        let expected_state = match to {
            Protection::Encrypted(_) => FileState::Encrypted,
            Protection::Plain => FileState::Plain,
        };
        let actual_state = file_state(&staging).map_err(|e| format!("check staging state: {e}"))?;
        if actual_state != expected_state {
            return Err(format!(
                "converted file has unexpected state {actual_state:?} (expected {expected_state:?})"
            ));
        }

        swap_in(db, &staging)
    })();

    if result.is_err() {
        remove_staging(db);
    }
    result
}
