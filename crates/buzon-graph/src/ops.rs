// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Microsoft Graph message operations: multi-tier UID resolution, raw MIME download,
//! PATCH, move, purge, attachment deletion, undo-move, draft creation, and MIME sending.

use std::collections::HashSet;
use std::time::Instant;

use buzon_cache::Cache;
use buzon_mail_io::ids::hash_uid;
use serde_json::{json, Value};

use crate::http::{
    graph_delete, graph_get_bytes, graph_get_json, graph_post_mime, graph_send_json,
};
use crate::index::{graph_load_folder, GraphState, GRAPH_RELIST_AFTER};
use crate::messages::{graph_find_by_msgid, graph_list_ids, MAPI_ICON_INDEX, MAPI_LAST_VERB};

/// Resolves a hashed 31-bit `uid` in `path` to its Microsoft Graph message ID using:
/// 1. In-memory `state.uids`
/// 2. Reloading the newest page of `path`
/// 3. Full folder ID listing (throttled by `GRAPH_RELIST_AFTER` = 15 min)
pub fn graph_resolve<F>(
    token: &str,
    path: &str,
    uid: u32,
    state: &mut GraphState,
    now_unix: i64,
    mut format_date: F,
) -> Option<String>
where
    F: FnMut(i64) -> String,
{
    if let Some(gid) = state.uids.get(&uid) {
        return Some(gid.clone());
    }
    let _ = graph_load_folder(token, 0, 0, path, None, state, now_unix, &mut format_date);
    if let Some(gid) = state.uids.get(&uid) {
        return Some(gid.clone());
    }

    let fresh_listed = state
        .listed
        .get(path)
        .is_some_and(|at| at.elapsed() < GRAPH_RELIST_AFTER);
    let fresh_lookup = state
        .looked_up
        .get(path)
        .is_some_and(|at| at.elapsed() < GRAPH_RELIST_AFTER);
    if !fresh_listed && !fresh_lookup {
        if let Some((_, gfid)) = state.folders.get(path).cloned() {
            state.looked_up.insert(path.to_string(), Instant::now());
            if let Ok(ids) = graph_list_ids(&state.base, token, &gfid) {
                for (gid, _) in ids {
                    state.uids.insert(hash_uid(&gid), gid);
                }
            }
        }
    }
    state.uids.get(&uid).cloned()
}

/// Downloads the raw RFC 822 MIME payload of `graph_id` (`GET /me/messages/{id}/$value`).
pub fn graph_fetch_raw(base: &str, token: &str, graph_id: &str) -> Result<Vec<u8>, String> {
    let url = format!("{base}/me/messages/{graph_id}/$value");
    graph_get_bytes(token, &url)
}

/// Sends a JSON `PATCH /me/messages/{graph_id}` update.
pub fn graph_patch_message(
    base: &str,
    token: &str,
    graph_id: &str,
    patch: &Value,
) -> Result<(), String> {
    let url = format!("{base}/me/messages/{graph_id}");
    graph_send_json("PATCH", token, &url, patch).map(|_| ())
}

/// Builds the MAPI extended-property JSON patch marking a message as replied (`forwarded = false`)
/// or forwarded (`forwarded = true`).
pub fn graph_mark_answered_payload(forwarded: bool) -> Value {
    let (verb, icon) = if forwarded {
        ("104", "262")
    } else {
        ("102", "261")
    };
    json!({
        "singleValueExtendedProperties": [
            { "id": MAPI_LAST_VERB, "value": verb },
            { "id": MAPI_ICON_INDEX, "value": icon }
        ]
    })
}

/// Moves `uids` from `from_path` to `dest_path`, removing moved UIDs from `state.uids` and `cache`.
pub fn graph_move_uids(
    token: &str,
    account_id: u32,
    from_path: &str,
    uids: &[u32],
    dest_path: &str,
    cache: Option<&Cache>,
    state: &mut GraphState,
) -> Result<usize, String> {
    let Some((_, dest_gid)) = state.folders.get(dest_path).cloned() else {
        return Err(format!("unknown folder {dest_path}"));
    };
    let mut moved = 0usize;
    for &uid in uids {
        let Some(gid) = state.uids.get(&uid).cloned() else {
            continue;
        };
        let url = format!("{}/me/messages/{gid}/move", state.base);
        graph_send_json("POST", token, &url, &json!({ "destinationId": dest_gid }))?;
        state.uids.remove(&uid);
        if let Some(c) = cache {
            c.delete_message(account_id, from_path, uid);
        }
        moved += 1;
    }
    Ok(moved)
}

/// Permanently deletes `uids` in `path`, removing them from `state.uids` and `cache`.
#[allow(clippy::too_many_arguments)]
pub fn graph_purge_uids<F>(
    token: &str,
    account_id: u32,
    path: &str,
    uids: &[u32],
    cache: Option<&Cache>,
    state: &mut GraphState,
    now_unix: i64,
    mut format_date: F,
) -> Result<(), String>
where
    F: FnMut(i64) -> String,
{
    for &uid in uids {
        let Some(gid) = graph_resolve(token, path, uid, state, now_unix, &mut format_date) else {
            continue;
        };
        let url = format!("{}/me/messages/{gid}", state.base);
        graph_delete(token, &url)?;
        state.uids.remove(&uid);
        if let Some(c) = cache {
            c.delete_message(account_id, path, uid);
        }
    }
    Ok(())
}

/// Deletes an attachment in place from `graph_id`, matching `name` exactly and choosing the
/// attachment whose byte size is closest to `size`.
pub fn graph_delete_attachment(
    base: &str,
    token: &str,
    graph_id: &str,
    name: &str,
    size: usize,
) -> Result<(), String> {
    let url = format!("{base}/me/messages/{graph_id}/attachments?$select=id,name,size");
    let val = graph_get_json(token, &url)?;
    let best_id = val
        .get("value")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .filter(|a| a.get("name").and_then(|n| n.as_str()) == Some(name))
                .filter_map(|a| {
                    let id = a.get("id")?.as_str()?;
                    let sz = a.get("size").and_then(|s| s.as_u64()).unwrap_or(0) as usize;
                    Some((sz.abs_diff(size), id.to_string()))
                })
                .min_by_key(|(diff, _)| *diff)
                .map(|(_, id)| id)
        })
        .ok_or_else(|| "attachment not found on server".to_string())?;
    let del_url = format!("{base}/me/messages/{graph_id}/attachments/{best_id}");
    graph_delete(token, &del_url)
}

/// Sends a raw RFC 5322 MIME message (with `Bcc` already injected) via `POST /me/sendMail`.
pub fn graph_send_mime(base: &str, token: &str, raw_mime: &[u8]) -> Result<(), String> {
    let url = format!("{base}/me/sendMail");
    graph_post_mime(token, &url, raw_mime).map(|_| ())
}

/// Uploads a draft/template RFC 5322 MIME message via `POST /me/messages`, optionally moving
/// the created message into `move_to_folder_gid` (used for Templates).
pub fn graph_post_draft(
    base: &str,
    token: &str,
    raw_mime: &[u8],
    move_to_folder_gid: Option<&str>,
) -> Result<Option<String>, String> {
    let url = format!("{base}/me/messages");
    let created = graph_post_mime(token, &url, raw_mime)?;
    let id = created
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    if let Some(dest_gid) = move_to_folder_gid {
        let Some(ref msg_id) = id else {
            return Err("the new message has no id".into());
        };
        let move_url = format!("{base}/me/messages/{msg_id}/move");
        graph_send_json(
            "POST",
            token,
            &move_url,
            &json!({ "destinationId": dest_gid }),
        )?;
    }
    Ok(id)
}

/// Locates messages in `from_path` matching normalized `message_ids` (first page, falling back
/// to `$filter=internetMessageId eq '...'`), optionally applies `patch`, and moves them to `dest_path`.
#[allow(clippy::too_many_arguments)]
pub fn graph_undo_move<F>(
    token: &str,
    account_id: u32,
    from_path: &str,
    dest_path: &str,
    message_ids: &[String],
    patch: Option<&Value>,
    cache: Option<&Cache>,
    state: &mut GraphState,
    now_unix: i64,
    mut format_date: F,
) -> Result<usize, String>
where
    F: FnMut(i64) -> String,
{
    let wanted: HashSet<String> = message_ids.iter().map(|s| s.to_ascii_lowercase()).collect();
    if wanted.is_empty() {
        return Ok(0);
    }

    let msgs = graph_load_folder(
        token,
        account_id,
        0,
        from_path,
        None,
        state,
        now_unix,
        &mut format_date,
    )?;
    let mut found_uids: Vec<u32> = Vec::new();
    let mut matched_mids: HashSet<String> = HashSet::new();
    for m in &msgs {
        if !m.message_id.is_empty() && wanted.contains(&m.message_id) {
            found_uids.push(m.uid);
            matched_mids.insert(m.message_id.clone());
        }
    }

    if let Some((_, from_gid)) = state.folders.get(from_path).cloned() {
        for mid in &wanted {
            if matched_mids.contains(mid) {
                continue;
            }
            let exact = cache
                .map(|c| c.exact_msgids(mid))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| mid.clone());
            if let Ok(hits) = graph_find_by_msgid(
                &state.base,
                token,
                &from_gid,
                &exact,
                account_id,
                0,
                &mut format_date,
            ) {
                for (m, gid) in hits {
                    if wanted.contains(&m.message_id) {
                        state.uids.insert(m.uid, gid);
                        if !found_uids.contains(&m.uid) {
                            found_uids.push(m.uid);
                        }
                    }
                }
            }
        }
    }

    if let Some(patch_body) = patch {
        for &uid in &found_uids {
            if let Some(gid) = state.uids.get(&uid).cloned() {
                let _ = graph_patch_message(&state.base, token, &gid, patch_body);
            }
        }
    }

    graph_move_uids(
        token,
        account_id,
        from_path,
        &found_uids,
        dest_path,
        cache,
        state,
    )
}
