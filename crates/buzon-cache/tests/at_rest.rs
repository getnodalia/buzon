// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use buzon_cache::at_rest::{self, FileState, Key, KeyStore, Problem, Protection, Step};
use buzon_cache::Cache;
use buzon_models::Message;
use rusqlite::{Connection, OpenFlags};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_db(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "buzon-cache-atrest-test-{}-{n}-{tag}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("cache.db")
}

struct MemKeys {
    value: RefCell<Option<String>>,
    fail_read: Option<String>,
    forgetful: bool,
}

impl MemKeys {
    fn empty() -> Self {
        Self {
            value: RefCell::new(None),
            fail_read: None,
            forgetful: false,
        }
    }
    fn with_key(key: &Key) -> Self {
        Self {
            value: RefCell::new(Some(key.hex().to_string())),
            fail_read: None,
            forgetful: false,
        }
    }
}

impl KeyStore for MemKeys {
    fn read(&self) -> Result<Option<String>, String> {
        if let Some(err) = &self.fail_read {
            return Err(err.clone());
        }
        Ok(self.value.borrow().clone())
    }
    fn store(&self, key: &Key) -> Result<(), String> {
        if !self.forgetful {
            *self.value.borrow_mut() = Some(key.hex().to_string());
        }
        Ok(())
    }
}

#[test]
fn key_hex_validation_and_debug_redaction() {
    let key = Key::generate().unwrap();
    assert_eq!(key.hex().len(), 64);
    assert_eq!(format!("{key:?}"), "Key(..)");
    assert_eq!(
        Key::from_hex(&format!("  {} \n", key.hex().to_uppercase())),
        Some(key.clone())
    );
    assert!(Key::from_hex("short").is_none());
    assert!(Key::from_hex(&"z".repeat(64)).is_none());
}

#[test]
fn a_plaintext_cache_is_encrypted_in_place_and_decrypted_back() {
    let db = temp_db("convert-roundtrip");
    let keys = MemKeys::empty();

    {
        let cache = Cache::open_at(&db, Protection::Plain).unwrap();
        let mut msg = Message::with_ids(1, 1, 10);
        msg.subject = "Quarterly Report".into();
        msg.from_addr = "ada@x".into();
        msg.timestamp = 1_700_000_000;
        cache.save_messages(1, "INBOX", &[msg]);
        cache.save_body(1, "INBOX", 10, "<p>Caf\u{e9} revenue report</p>");
        assert_eq!(cache.find_body_text("cafe", 10).len(), 1);
    }
    assert_eq!(at_rest::file_state(&db).unwrap(), FileState::Plain);

    let steps = RefCell::new(Vec::new());
    let prot = at_rest::prepare_reporting(&db, true, &keys, &|s| steps.borrow_mut().push(s))
        .expect("encrypt in place");
    assert!(matches!(prot, Protection::Encrypted(_)));
    assert!(steps
        .borrow()
        .iter()
        .any(|s| matches!(s, Step::Copying { encrypt: true, .. })));
    assert!(steps
        .borrow()
        .iter()
        .any(|s| matches!(s, Step::Checking { encrypt: true })));
    assert_eq!(at_rest::file_state(&db).unwrap(), FileState::Encrypted);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&db).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    {
        let cache = Cache::open_at(&db, prot.clone()).unwrap();
        assert_eq!(cache.load_messages(1, "INBOX", 1).len(), 1);
        assert_eq!(cache.find_body_text("cafe", 10).len(), 1);
        let reader = cache.read_connection().unwrap();
        assert_eq!(reader.load_messages(1, "INBOX", 1).len(), 1);
        assert!(reader.conn().execute("DELETE FROM messages", []).is_err());
    }

    let plain = at_rest::prepare(&db, false, &keys).expect("decrypt in place");
    assert_eq!(plain, Protection::Plain);
    assert_eq!(at_rest::file_state(&db).unwrap(), FileState::Plain);

    let cache = Cache::open_at(&db, Protection::Plain).unwrap();
    assert_eq!(cache.find_body_text("revenue", 10).len(), 1);

    at_rest::remove_cache(&db).unwrap();
    assert_eq!(at_rest::file_state(&db).unwrap(), FileState::Missing);
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

#[test]
fn fail_closed_on_missing_wrong_locked_or_forgetful_keyring() {
    let db = temp_db("fail-closed");

    let forgetful = MemKeys {
        value: RefCell::new(None),
        fail_read: None,
        forgetful: true,
    };
    assert!(matches!(
        at_rest::prepare(&db, true, &forgetful),
        Err(Problem::KeyringUnavailable(_))
    ));

    let good_key = Key::generate().unwrap();
    let good_keys = MemKeys::with_key(&good_key);
    let prot = at_rest::prepare(&db, true, &good_keys).unwrap();
    {
        let cache = Cache::open_at(&db, prot).unwrap();
        cache.save_body(1, "INBOX", 1, "<p>secret</p>");
    }

    let empty = MemKeys::empty();
    assert_eq!(
        at_rest::prepare(&db, true, &empty),
        Err(Problem::KeyMissing)
    );

    let wrong_key = Key::generate().unwrap();
    let wrong_keys = MemKeys::with_key(&wrong_key);
    assert!(matches!(
        at_rest::prepare(&db, true, &wrong_keys),
        Err(Problem::WrongKey(_))
    ));

    let locked = MemKeys {
        value: RefCell::new(None),
        fail_read: Some("locked".into()),
        forgetful: false,
    };
    assert!(matches!(
        at_rest::prepare(&db, true, &locked),
        Err(Problem::KeyringUnavailable(_))
    ));

    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

#[test]
fn check_cipher_rejects_non_default_page_size() {
    let db = temp_db("bad-page-size");
    let key = Key::generate().unwrap();
    {
        let conn = Connection::open_with_flags(&db, OpenFlags::default()).unwrap();
        conn.pragma_update(None, "key", format!("x'{}'", key.hex()))
            .unwrap();
        conn.pragma_update(None, "cipher_page_size", 1024).unwrap();
        conn.execute("CREATE TABLE t (x INTEGER)", []).unwrap();
    }
    assert!(at_rest::connect(
        &db,
        OpenFlags::SQLITE_OPEN_READ_WRITE,
        &Protection::Encrypted(key)
    )
    .is_err());
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}
