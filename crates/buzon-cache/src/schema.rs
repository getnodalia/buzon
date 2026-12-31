// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! SQLite cache schema, version gates, table groups, and additive column migrations.

/// Current database `PRAGMA user_version`.
pub const SCHEMA_VERSION: i64 = 24;

/// Minimum `user_version` whose rendered bodies and sender checks remain valid.
pub const RENDER_VERSION: i64 = 22;

/// Minimum `user_version` whose core table layout matches the current schema.
pub const LAYOUT_VERSION: i64 = 6;

/// All tables keyed by `account_id` that must be migrated when account IDs shift.
pub const ACCOUNT_TABLES: [&str; 14] = [
    "folders",
    "imap_hierarchy",
    "refs_repair",
    "messages",
    "local_tags",
    "bodies",
    "sender_checks",
    "attachments",
    "outbox",
    "attachments_checked",
    "attachment_meta",
    "attachment_scan",
    "local_copies",
    "draft_copies",
];

/// All tables keyed by `(account_id, folder_path)` pruned when a folder disappears.
pub const FOLDER_TABLES: [&str; 9] = [
    "messages",
    "bodies",
    "sender_checks",
    "attachments",
    "attachments_checked",
    "attachment_meta",
    "attachment_scan",
    "refs_repair",
    "label_fill",
];

/// Tables holding downloaded payload caches that can be evicted and re-fetched.
pub const DOWNLOADED_TABLES: [&str; 3] = ["bodies", "attachments", "attachments_checked"];

/// Complete SQLite DDL for a new or migrated cache database.
/// Formatting is pinned against `src/cache/testdata/schema-new.txt`.
pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS folders (
    account_id INTEGER NOT NULL,
    path       TEXT    NOT NULL,
    name       TEXT    NOT NULL,
    kind       INTEGER NOT NULL,
    unread     INTEGER NOT NULL,
    ord        INTEGER NOT NULL,
    childless  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, path)
);

CREATE TABLE IF NOT EXISTS imap_hierarchy (
    account_id INTEGER NOT NULL PRIMARY KEY,
    delimiter  TEXT,
    prefix     TEXT,
    said       INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS msgid_case (
    lower TEXT NOT NULL PRIMARY KEY,
    exact TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS refs_repair (
    account_id  INTEGER NOT NULL,
    folder_path TEXT    NOT NULL,
    next_uid    INTEGER NOT NULL,
    done        INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, folder_path)
);

CREATE TABLE IF NOT EXISTS label_fill (
    account_id  INTEGER NOT NULL,
    folder_path TEXT    NOT NULL,
    next_uid    INTEGER NOT NULL,
    done        INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, folder_path)
);

CREATE TABLE IF NOT EXISTS messages (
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
    preview        TEXT    NOT NULL DEFAULT '',
    reply_to       TEXT    NOT NULL DEFAULT '',
    keywords       TEXT    NOT NULL DEFAULT '',
    importance     INTEGER NOT NULL DEFAULT 0,
    due            INTEGER NOT NULL DEFAULT 0,
    gmail_labels   TEXT    NOT NULL DEFAULT '',
    answered       INTEGER NOT NULL DEFAULT 0,
    forwarded      INTEGER NOT NULL DEFAULT 0,
    bcc            TEXT    NOT NULL DEFAULT '',
    PRIMARY KEY (account_id, folder_path, uid)
);

CREATE INDEX IF NOT EXISTS messages_by_message_id ON messages (message_id);
CREATE INDEX IF NOT EXISTS messages_starred ON messages (account_id, ts) WHERE starred = 1;
CREATE INDEX IF NOT EXISTS messages_by_folder_ts ON messages (account_id, folder_path, ts);

CREATE TABLE IF NOT EXISTS local_tags (
    account_id  INTEGER NOT NULL,
    message_id  TEXT    NOT NULL,
    keyword     TEXT    NOT NULL,
    PRIMARY KEY (account_id, message_id, keyword)
);

CREATE TABLE IF NOT EXISTS bodies (
    account_id  INTEGER NOT NULL,
    folder_path TEXT NOT NULL,
    uid         INTEGER NOT NULL,
    body        TEXT NOT NULL,
    PRIMARY KEY (account_id, folder_path, uid)
);

CREATE TABLE IF NOT EXISTS sender_checks (
    account_id  INTEGER NOT NULL,
    folder_path TEXT NOT NULL,
    uid         INTEGER NOT NULL,
    trust       TEXT NOT NULL,
    summary     TEXT NOT NULL,
    findings    TEXT NOT NULL,
    pgp         TEXT NOT NULL DEFAULT '',
    unsubscribe TEXT NOT NULL DEFAULT '',
    invite      TEXT NOT NULL DEFAULT '',
    label       TEXT NOT NULL DEFAULT '',
    receipt     TEXT NOT NULL DEFAULT '',
    authority   TEXT,
    from_domain TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (account_id, folder_path, uid)
);

CREATE TABLE IF NOT EXISTS attachments (
    account_id  INTEGER NOT NULL,
    folder_path TEXT NOT NULL,
    uid         INTEGER NOT NULL,
    idx         INTEGER NOT NULL,
    name        TEXT NOT NULL,
    data        BLOB NOT NULL,
    PRIMARY KEY (account_id, folder_path, uid, idx)
);

CREATE TABLE IF NOT EXISTS addresses (
    email TEXT PRIMARY KEY,
    name  TEXT NOT NULL DEFAULT '',
    count INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS outbox (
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
    last_error  TEXT    NOT NULL DEFAULT '',
    send_at     INTEGER,
    forwards    TEXT    NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS attachments_checked (
    account_id  INTEGER NOT NULL,
    folder_path TEXT NOT NULL,
    uid         INTEGER NOT NULL,
    PRIMARY KEY (account_id, folder_path, uid)
);

CREATE TABLE IF NOT EXISTS attachment_meta (
    account_id  INTEGER NOT NULL,
    folder_path TEXT NOT NULL,
    uid         INTEGER NOT NULL,
    idx         INTEGER NOT NULL,
    name        TEXT    NOT NULL,
    mime        TEXT    NOT NULL DEFAULT '',
    size        INTEGER NOT NULL DEFAULT 0,
    section     TEXT    NOT NULL DEFAULT '',
    ext         TEXT    NOT NULL DEFAULT '',
    bucket      INTEGER NOT NULL DEFAULT 6,
    keywords    TEXT    NOT NULL DEFAULT '',
    PRIMARY KEY (account_id, folder_path, uid, idx)
);

CREATE INDEX IF NOT EXISTS attachment_meta_by_folder
    ON attachment_meta (account_id, folder_path);

CREATE TABLE IF NOT EXISTS attachment_scan (
    account_id  INTEGER NOT NULL,
    folder_path TEXT NOT NULL,
    uid         INTEGER NOT NULL,
    PRIMARY KEY (account_id, folder_path, uid)
);

CREATE TABLE IF NOT EXISTS account_owner (
    account_id INTEGER PRIMARY KEY,
    email      TEXT    NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS body_text USING fts5(
    text, content='', contentless_delete=1, tokenize='unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS body_text_gone AFTER DELETE ON bodies BEGIN
    DELETE FROM body_text WHERE rowid = old.rowid;
END;

CREATE TABLE IF NOT EXISTS local_copies (
    account_id  INTEGER NOT NULL,
    message_id  TEXT    NOT NULL,
    folder_path TEXT    NOT NULL,
    uid         INTEGER NOT NULL,
    PRIMARY KEY (account_id, message_id, folder_path, uid)
);

CREATE TABLE IF NOT EXISTS draft_copies (
    account_id  INTEGER NOT NULL,
    folder_path TEXT    NOT NULL,
    uid         INTEGER NOT NULL,
    message_id  TEXT    NOT NULL,
    ts          INTEGER NOT NULL,
    raw         BLOB    NOT NULL,
    PRIMARY KEY (account_id, folder_path, uid)
);
";

/// Additive column migrations applied in order for upgraded v6+ databases.
/// Order is pinned against `src/cache/testdata/schema-upgraded.txt`.
pub const ADDED_COLUMNS: [&str; 18] = [
    "ALTER TABLE messages ADD COLUMN preview TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE outbox ADD COLUMN send_at INTEGER",
    "ALTER TABLE outbox ADD COLUMN forwards TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE messages ADD COLUMN reply_to TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE messages ADD COLUMN keywords TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE messages ADD COLUMN importance INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE messages ADD COLUMN due INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE messages ADD COLUMN gmail_labels TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE messages ADD COLUMN answered INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE messages ADD COLUMN forwarded INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE messages ADD COLUMN bcc TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE sender_checks ADD COLUMN pgp TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE sender_checks ADD COLUMN invite TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE sender_checks ADD COLUMN label TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE sender_checks ADD COLUMN receipt TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE sender_checks ADD COLUMN authority TEXT",
    "ALTER TABLE sender_checks ADD COLUMN from_domain TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE folders ADD COLUMN childless INTEGER NOT NULL DEFAULT 0",
];
