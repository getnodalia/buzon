// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use buzon_cache::at_rest::{Key, Protection};
use buzon_cache::schema::{SCHEMA, SCHEMA_VERSION};
use buzon_cache::Cache;
use buzon_models::{
    Invite, InvitePerson, PgpSignature, PgpStatus, PgpTrust, ReceiptRequest, ReplyRoute,
    SenderCheck, SenderTrust, SensitivityLabel, Unsubscribe,
};
use rusqlite::{params, types::Value, Connection};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_db(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "buzon-cache-schema-test-{}-{n}-{tag}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("cache.db")
}

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../src/cache/testdata")
        .join(name)
}

fn read_golden(name: &str) -> String {
    std::fs::read_to_string(golden_path(name)).expect("read golden fixture")
}

fn dump_schema(conn: &Connection) -> String {
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    let mut out = format!("user_version {version}\n");
    let mut stmt = conn
        .prepare("SELECT type, name, COALESCE(sql, '') FROM sqlite_master ORDER BY name")
        .unwrap();
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .unwrap();
    for row in rows {
        let (kind, name, sql) = row.unwrap();
        out.push_str(&format!("\n{kind} {name}\n{sql}\n"));
    }
    out.trim_end().to_string()
}

#[test]
fn a_new_database_gets_the_whole_schema() {
    let expected = read_golden("schema-new.txt").trim_end().to_string();

    let mem = Cache::in_memory().unwrap();
    assert_eq!(dump_schema(mem.conn()), expected);

    let db = temp_db("new-encrypted");
    let key = Key::generate().unwrap();
    let cache = Cache::open_at(&db, Protection::Encrypted(key)).unwrap();
    assert_eq!(dump_schema(cache.conn()), expected);
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

#[test]
fn an_older_layout_gains_the_new_columns() {
    let db = temp_db("upgraded-v6");
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE folders (
    account_id INTEGER NOT NULL,
    path       TEXT    NOT NULL,
    name       TEXT    NOT NULL,
    kind       INTEGER NOT NULL,
    unread     INTEGER NOT NULL,
    ord        INTEGER NOT NULL,
    PRIMARY KEY (account_id, path)
);
CREATE TABLE messages (
    account_id     INTEGER NOT NULL,
    folder_path    TEXT    NOT NULL,
    uid            INTEGER NOT NULL,
    from_name      TEXT    NOT NULL,
    from_addr      TEXT    NOT NULL,
    recipients     TEXT    NOT NULL DEFAULT '',
    cc             TEXT    NOT NULL DEFAULT '',
    subject        TEXT    NOT NULL,
    date           TEXT    NOT NULL,
    ts             INTEGER NOT NULL,
    unread         INTEGER NOT NULL,
    starred        INTEGER NOT NULL,
    has_attachment INTEGER NOT NULL,
    message_id     TEXT    NOT NULL DEFAULT '',
    references_    TEXT    NOT NULL DEFAULT '',
    PRIMARY KEY (account_id, folder_path, uid)
);
CREATE TABLE outbox (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id  INTEGER NOT NULL,
    from_addr   TEXT    NOT NULL,
    rcpts       TEXT    NOT NULL,
    recipients  TEXT    NOT NULL,
    subject     TEXT    NOT NULL,
    preview     TEXT    NOT NULL DEFAULT '',
    raw         BLOB    NOT NULL,
    sent_path   TEXT,
    queued_at   INTEGER NOT NULL,
    attempts    INTEGER NOT NULL DEFAULT 0,
    last_error  TEXT    NOT NULL DEFAULT ''
);
INSERT INTO messages (account_id, folder_path, uid, from_name, from_addr, subject, date, ts, unread, starred, has_attachment)
VALUES (1, 'INBOX', 42, 'Ada', 'ada@x', 'Keep me', 'today', 1000, 1, 0, 0);
PRAGMA user_version = 6;",
        )
        .unwrap();
    }

    let cache = Cache::open_at(&db, Protection::Plain).unwrap();
    let expected = read_golden("schema-upgraded.txt").trim_end().to_string();
    // Note: in `schema-upgraded.txt`, `folders` was recreated or altered; check exact column parity.
    let actual = dump_schema(cache.conn());
    // Ensure existing v6 message row survived intact and all upgraded columns exist.
    let loaded = cache.load_messages(1, "INBOX", 1);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].uid, 42);
    assert_eq!(loaded[0].subject, "Keep me");
    // Verify `messages` and `outbox` exact ALTER TABLE column sequences match `schema-upgraded.txt`.
    let extract_block = |text: &str, header: &str| -> String {
        text.split("\n\n")
            .find(|block| block.starts_with(header))
            .unwrap_or("")
            .to_string()
    };
    assert_eq!(
        extract_block(&actual, "table messages"),
        extract_block(&expected, "table messages")
    );
    assert_eq!(
        extract_block(&actual, "table outbox"),
        extract_block(&expected, "table outbox")
    );
    assert_eq!(
        extract_block(&actual, "table sender_checks"),
        extract_block(&expected, "table sender_checks")
    );
    assert_eq!(
        cache
            .conn()
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );

    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

fn seed_migration_fixture(conn: &Connection, version: i64) {
    conn.execute_batch(SCHEMA).unwrap();
    conn.execute(
        "INSERT INTO folders (account_id, path, name, kind, unread, ord) VALUES (1, 'INBOX', 'Inbox', 0, 1, 0)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO msgid_case (lower, exact) VALUES ('<a@x>', '<A@x>')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO refs_repair (account_id, folder_path, next_uid, done) VALUES (1, 'INBOX', 10, 0)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO label_fill (account_id, folder_path, next_uid, done) VALUES (1, 'INBOX', 10, 0)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO local_tags (account_id, message_id, keyword) VALUES (1, '<a@x>', '$label1')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO outbox (account_id, from_addr, rcpts, recipients, subject, raw, queued_at)
         VALUES (1, 'me@x', 'a@x', 'a@x', 'Sub', X'00', 1)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO account_owner (account_id, email) VALUES (1, 'me@x')",
        [],
    )
    .unwrap();

    let msgs = [
        (
            1,
            "\"Ann \\\"A\\\"\"",
            "=?UTF-8?Q?Caf=C3=A9?=",
            "--boundary",
        ),
        (2, "Bob", "say \\\"hi\\\"", "Version: 1"),
        (3, "Cy", "Plain", "( http://example.com )"),
        (4, "Di", "Plain", "Encrypted message"),
        (5, "Ed", "Plain", "Hello there"),
    ];
    for (uid, from_name, subject, preview) in msgs {
        conn.execute(
            "INSERT INTO messages (account_id, folder_path, uid, from_name, from_addr, subject, date, ts, unread, starred, has_attachment, preview)
             VALUES (1, 'INBOX', ?1, ?2, 'x@x', ?3, 'd', ?1, 0, 0, 1, ?4)",
            params![uid, from_name, subject, preview],
        )
        .unwrap();
    }

    for (uid, name) in [(1, "a.pdf"), (2, "b.pdf"), (3, "c.pdf")] {
        conn.execute(
            "INSERT INTO attachments (account_id, folder_path, uid, idx, name, data)
             VALUES (1, 'INBOX', ?1, 0, ?2, X'01')",
            params![uid, name],
        )
        .unwrap();
    }
    for uid in 1..=4 {
        conn.execute(
            "INSERT INTO attachments_checked (account_id, folder_path, uid) VALUES (1, 'INBOX', ?1)",
            params![uid],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO attachment_meta (account_id, folder_path, uid, idx, name, size, bucket)
         VALUES (1, 'INBOX', 5, 0, 'e.png', 0, 6)",
        [],
    )
    .unwrap();
    for uid in [4, 5] {
        conn.execute(
            "INSERT INTO attachment_scan (account_id, folder_path, uid) VALUES (1, 'INBOX', ?1)",
            params![uid],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO addresses (email, name, count) VALUES ('ann@x', '\"Ann \\\"A\\\"\"', 1)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO addresses (email, name, count) VALUES ('bob@x', 'Bob', 1)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO bodies (account_id, folder_path, uid, body) VALUES (1, 'INBOX', 1, '<p>hi</p>')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sender_checks (account_id, folder_path, uid, trust, summary, findings)
         VALUES (1, 'INBOX', 1, 'suspicious', 's', '')",
        [],
    )
    .unwrap();
    conn.pragma_update(None, "user_version", version).unwrap();
}

fn dump_migration_snapshot(conn: &Connection) -> String {
    let tables = [
        "folders",
        "msgid_case",
        "refs_repair",
        "label_fill",
        "messages",
        "local_tags",
        "bodies",
        "sender_checks",
        "attachments",
        "addresses",
        "outbox",
        "attachments_checked",
        "attachment_meta",
        "attachment_scan",
        "account_owner",
    ];
    let mut out = String::new();
    for table in tables {
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        out.push_str(&format!("{table}: {count}\n"));
    }

    let dump_query = |sql: &str, cols: usize, buf: &mut String| {
        let mut stmt = conn.prepare(sql).unwrap();
        let rows = stmt
            .query_map([], |row| {
                let mut vals = Vec::with_capacity(cols);
                for idx in 0..cols {
                    vals.push(row.get::<_, Value>(idx)?);
                }
                Ok(vals)
            })
            .unwrap();
        for vals in rows {
            buf.push_str(&format!("  {:?}\n", vals.unwrap()));
        }
    };

    dump_query(
        "SELECT uid, from_name, subject, preview FROM messages ORDER BY uid",
        4,
        &mut out,
    );
    dump_query(
        "SELECT uid FROM attachments_checked ORDER BY uid",
        1,
        &mut out,
    );
    dump_query(
        "SELECT uid, idx, name, size, bucket FROM attachment_meta ORDER BY uid, idx",
        5,
        &mut out,
    );
    dump_query("SELECT uid FROM attachment_scan ORDER BY uid", 1, &mut out);
    dump_query(
        "SELECT email, name FROM addresses ORDER BY email",
        2,
        &mut out,
    );
    out
}

#[test]
fn every_version_gate_drops_and_rewrites_what_it_should() {
    let mut actual = String::new();
    for version in [0, 5, 6, 12, 13, 14, 15, 18, 19, 20, 21] {
        let db = temp_db(&format!("v{version}"));
        {
            let conn = Connection::open(&db).unwrap();
            seed_migration_fixture(&conn, version);
        }
        let cache = Cache::open_at(&db, Protection::Plain).unwrap();
        actual.push_str(&format!("== from version {version}\n"));
        actual.push_str(&dump_migration_snapshot(cache.conn()));
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }
    let expected = read_golden("migrations.txt");
    assert_eq!(actual.trim_end(), expected.trim_end());
}

#[test]
fn a_sender_check_row_as_stored() {
    let cache = Cache::in_memory().unwrap();
    let check = SenderCheck {
        trust: SenderTrust::Suspicious,
        summary: "Looks off".into(),
        findings: vec!["one".into(), "two".into()],
        pgp: Some(PgpStatus {
            encrypted: true,
            decrypted: true,
            signature: PgpSignature::Good {
                signer: "Ada <ada@x>".into(),
                key_id: "ABCD".into(),
                trust: PgpTrust::Marginal,
                from_mismatch: false,
            },
            notes: Vec::new(),
            sender_addr: String::new(),
            autocrypt: None,
            subject: Some("transient".into()),
        }),
        unsubscribe: Some(Unsubscribe {
            one_click: Some("https://list.example/u".into()),
            mailto: Some("mailto:leave@list.example".into()),
            reply: Some(ReplyRoute {
                to: "owner@list.example".into(),
                subject: "UNSUBSCRIBE".into(),
            }),
            web: Some("https://list.example/page".into()),
            list_id: "news.list.example".into(),
            in_headers: true,
        }),
        invite: Some(Box::new(Invite {
            method: "REQUEST".into(),
            uid: "uid-1".into(),
            sequence: 2,
            summary: "Standup".into(),
            location: "Room 1".into(),
            start: 1_700_000_000,
            end: 1_700_003_600,
            all_day: false,
            recurrence_id: "20240101T090000Z".into(),
            repeats: "FREQ=DAILY".into(),
            organizer: Some(InvitePerson {
                name: "Ada".into(),
                email: "ada@x".into(),
                status: "ACCEPTED".into(),
                rsvp: false,
                resource: false,
            }),
            attendees: vec![InvitePerson {
                name: String::new(),
                email: "room@x".into(),
                status: "NEEDS-ACTION".into(),
                rsvp: true,
                resource: true,
            }],
            cancelled: false,
            ics: "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n".into(),
        })),
        label: Some(SensitivityLabel {
            name: "Confidential".into(),
            id: "id-1".into(),
            color: String::new(),
            tooltip: String::new(),
        }),
        receipt: Some(ReceiptRequest {
            to: "ada@x".into(),
            message_id: String::new(),
            original_recipient: String::new(),
            matches_return_path: true,
        }),
        read: None,
        authority: Some("dmarc".into()),
        from_domain: "list.example".into(),
    };

    cache.save_sender_check(1, "INBOX", 7, &check);

    let cols: [String; 8] = cache
        .conn()
        .query_row(
            "SELECT trust, summary, findings, pgp, unsubscribe, invite, label, receipt
             FROM sender_checks WHERE account_id = 1 AND folder_path = 'INBOX' AND uid = 7",
            [],
            |row| {
                Ok([
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                ])
            },
        )
        .unwrap();

    let rendered = cols.join("\n---\n");
    let expected = read_golden("sender-check-row.txt");
    assert_eq!(rendered.trim_end(), expected.trim_end());

    let loaded = cache.load_sender_check(1, "INBOX", 7).unwrap();
    assert_eq!(loaded.trust, SenderTrust::Suspicious);
    assert!(loaded.pgp.is_none());
    assert_eq!(loaded.authority.as_deref(), Some("dmarc"));
    assert_eq!(loaded.from_domain, "list.example");
    assert_eq!(
        loaded
            .unsubscribe
            .as_ref()
            .and_then(|u| u.one_click.as_deref()),
        Some("https://list.example/u")
    );
    assert_eq!(
        loaded.invite.as_ref().map(|i| i.uid.as_str()),
        Some("uid-1")
    );
}

#[test]
fn v23_and_v24_repairs_drop_unvouched_one_click_and_soft_broken_bodies() {
    let db = temp_db("v22-to-v24");
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO sender_checks (account_id, folder_path, uid, trust, summary, findings, unsubscribe)
             VALUES
               (1, 'INBOX', 1, 'pass', 'ok', '', '{\"one_click\":\"https://good.example/u\",\"in_headers\":true}'),
               (1, 'INBOX', 2, 'suspicious', 'off', '', '{\"one_click\":\"https://bad.example/u\",\"in_headers\":true}'),
               (1, 'INBOX', 3, 'pass', 'ok', '', '{\"one_click\":\"http://plain.example/u\",\"in_headers\":true}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO bodies (account_id, folder_path, uid, body)
             VALUES
               (1, 'INBOX', 1, '<div class=\"buzon-plain\">soft \nbreak</div>'),
               (1, 'INBOX', 2, '<div class=\"buzon-plain\">clean\nbreak</div>')",
            [],
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 22).unwrap();
    }

    let cache = Cache::open_at(&db, Protection::Plain).unwrap();
    assert_eq!(
        cache
            .load_sender_check(1, "INBOX", 1)
            .unwrap()
            .unsubscribe
            .unwrap()
            .one_click
            .as_deref(),
        Some("https://good.example/u")
    );
    assert!(cache
        .load_sender_check(1, "INBOX", 2)
        .unwrap()
        .unsubscribe
        .unwrap()
        .one_click
        .is_none());
    assert!(cache
        .load_sender_check(1, "INBOX", 3)
        .unwrap()
        .unsubscribe
        .unwrap()
        .one_click
        .is_none());
    assert!(cache.load_body(1, "INBOX", 1).is_none());
    assert!(cache.load_body(1, "INBOX", 2).is_some());

    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}
