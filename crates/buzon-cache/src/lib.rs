// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure-Rust SQLite/SQLCipher local mail cache, migrations, FTS5 search, and queries.

pub mod addresses;
pub mod assistant;
pub mod at_rest;
pub mod bodies;
pub mod draft_copies;
pub mod flags;
pub mod gallery;
pub mod local_copies;
pub mod messages;
pub mod offline;
pub mod open;
pub mod outbox;
pub mod schema;
pub mod smart;
pub mod text_index;
pub mod thread_members;
pub mod threads;

pub use assistant::{MailScope, ScopedFolder, SearchQuery};
pub use gallery::GalleryQuery;
pub use local_copies::CopyKey;
pub use messages::{
    folders_equal, join_labels, kind_from_i64, kind_to_i64, message_columns, message_from_row,
    note_msgid_case, split_keywords, split_labels, KEYWORDS_COL, LABEL_SEP,
};
pub use open::Cache;
pub use text_index::{body_text, index_text, BodyHit};
