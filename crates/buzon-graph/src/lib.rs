// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure-Rust Microsoft Graph Mail v1.0 protocol client, folder/message parsers,
//! incremental backfill planner, and search helpers.

pub mod folders;
pub mod http;
pub mod index;
pub mod messages;
pub mod ops;
pub mod search;

pub use folders::{
    graph_create_folder, graph_delete_folder, graph_list_folders, graph_move_folder, GraphFolder,
    DEPTH_MAX, FOLDERS_MAX, WELL_KNOWN,
};
pub use http::{
    bearer, build_agent, graph_agent, graph_delete, graph_err, graph_get_bytes, graph_get_json,
    graph_get_json_opt, graph_paged, graph_paged_more, graph_post_mime, graph_send_json,
    graph_throttle_wait, GRAPH_BASE, GRAPH_CONNECT_TIMEOUT, GRAPH_IO_TIMEOUT, GRAPH_THROTTLE_TRIES,
    MAX_MIME_BYTES,
};
pub use index::{
    graph_backfill_step_with, graph_fetch_run, graph_index_plan, graph_load_folder,
    graph_sync_folder, BackfillUpdate, GraphBackfill, GraphBackfillPhase, GraphRun, GraphState,
    GRAPH_BACKFILL_BACKOFF, GRAPH_BACKFILL_CHUNK, GRAPH_RANGE_MIN, GRAPH_RELIST_AFTER,
};
pub use messages::{
    graph_due, graph_find_by_msgid, graph_id_page, graph_ids_url, graph_list_ids,
    graph_list_messages, graph_message, GRAPH_FIRST_PAGE, GRAPH_MSG_SELECT, MAPI_ICON_INDEX,
    MAPI_LAST_VERB,
};
pub use ops::{
    graph_delete_attachment, graph_fetch_raw, graph_mark_answered_payload, graph_move_uids,
    graph_patch_message, graph_post_draft, graph_purge_uids, graph_resolve, graph_send_mime,
    graph_undo_move,
};
pub use search::{
    file_found, graph_ask_server_raw, graph_body_hits, graph_find_text, graph_list_old_ids,
    graph_master_categories, graph_preset_color, search_param, FiledSearch, TEXT_SEARCH_LIMIT,
};
