// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure-Rust JMAP (RFC 8620 / RFC 8621 / RFC 9425) mail protocol crate for Buzón.

pub mod folders;
pub mod index;
pub mod messages;
pub mod ops;
pub mod push;
pub mod search;
pub mod send;
pub mod wire;

pub use folders::{
    jmap_create_mailbox, jmap_delete_mailbox, jmap_list_folders, jmap_rename_mailbox, role_kind,
    JmapFolder,
};
pub use index::{
    jmap_backfill_step_with, jmap_index_plan, jmap_load_folder, jmap_sync_folder, JmapBackfill,
    JmapBackfillPhase, JmapBackfillUpdate, JmapState, JMAP_BACKFILL_BACKOFF, JMAP_BACKFILL_CHUNK,
    JMAP_RELIST_AFTER, JMAP_UNSTEADY,
};
pub use messages::{
    jmap_all_ids_in, jmap_get_messages, jmap_id_page, jmap_list_messages, jmap_list_newest,
    jmap_message, jmap_query_ids, ListedEmail, EMAIL_PROPS, JMAP_FIRST_PAGE, JMAP_ID_PAGE,
    SYSTEM_KEYWORDS,
};
pub use ops::{
    jmap_destroy_all, jmap_fetch_raw, jmap_import, jmap_import_draft, jmap_import_email,
    jmap_import_template, jmap_move_uids, jmap_patch_all, jmap_patch_message, jmap_purge_uids,
    jmap_resolve, jmap_set_emails, jmap_strip_attachment_with, jmap_undo_move, IMPORT_REFUSED,
    SET_BATCH_SIZE,
};
pub use push::{parse_sse_stream, spawn_jmap_push_with};
pub use search::{
    jmap_ask_server, jmap_body_hits, jmap_find_text, jmap_list_unsubscribe_old, jmap_locate_msgid,
    text_filter, JmapServerSearchResult, GET_CHUNK, TEXT_SEARCH_LIMIT,
};
pub use send::{
    identity_pairs, jmap_identities, jmap_identity_for, jmap_sent_target, jmap_submit,
    jmap_submit_filed, pick_identity, SUBMISSION_REFUSED,
};
pub use wire::{
    args, crlf_line_endings, fetch_session, fill_template, jmap_auth, jmap_base_url, jmap_call,
    jmap_connect_with, jmap_download, jmap_err, jmap_query_quota, jmap_storage_quota, jmap_upload,
    origin_of, test_jmap_with, JmapSession, CAP_CORE, CAP_MAIL, CAP_QUOTA, CAP_SUBMISSION,
    MAX_BLOB_BYTES,
};
