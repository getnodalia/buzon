// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! JMAP `Email/set` and `Email/import` operations: UID resolution, patching, batch destroy,
//! moves, undo-move/unsnooze, drafts/templates/raw import, and attachment stripping.

use std::collections::HashSet;
use std::time::Instant;

use buzon_cache::Cache;
use buzon_mail_io::ids::hash_uid;
use serde_json::{json, Map, Value};

use crate::index::{jmap_load_folder, JmapState, JMAP_RELIST_AFTER};
use crate::messages::{jmap_all_ids_in, jmap_get_messages, jmap_list_messages, jmap_query_ids};
use crate::wire::{args, jmap_call, jmap_download, jmap_upload, JmapSession, CAP_CORE, CAP_MAIL};

/// Standard prefix for `Email/import` server refusals.
pub const IMPORT_REFUSED: &str = "the server would not take the message";

/// Chunk size for `Email/set` update/destroy batches.
pub const SET_BATCH_SIZE: usize = 200;

/// Calls `Email/set` with optional `update` map and `destroy` list, logging warnings for
/// `notUpdated`/`notDestroyed` entries without failing the overall call.
pub fn jmap_set_emails(
    s: &JmapSession,
    update: Map<String, Value>,
    destroy: &[String],
) -> Result<(), String> {
    if update.is_empty() && destroy.is_empty() {
        return Ok(());
    }
    let mut body = Map::new();
    body.insert("accountId".into(), json!(s.account));
    if !update.is_empty() {
        body.insert("update".into(), Value::Object(update));
    }
    if !destroy.is_empty() {
        body.insert("destroy".into(), json!(destroy));
    }
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![("Email/set", Value::Object(body))],
    )?;
    let arg = args(&resps, 0);
    if let Some(nu) = arg.get("notUpdated").and_then(Value::as_object) {
        for (id, err) in nu {
            tracing::warn!(target: "buzon::jmap", "Email/set notUpdated {id}: {err}");
        }
    }
    if let Some(nd) = arg.get("notDestroyed").and_then(Value::as_object) {
        for (id, err) in nd {
            tracing::warn!(target: "buzon::jmap", "Email/set notDestroyed {id}: {err}");
        }
    }
    Ok(())
}

/// Applies `patch` to all `ids` in chunks of 200 via `Email/set`.
pub fn jmap_patch_all(s: &JmapSession, ids: &[String], patch: Value) -> Result<(), String> {
    for chunk in ids.chunks(SET_BATCH_SIZE) {
        let mut update = Map::new();
        for id in chunk {
            update.insert(id.clone(), patch.clone());
        }
        jmap_set_emails(s, update, &[])?;
    }
    Ok(())
}

/// Destroys all `ids` in chunks of 200 via `Email/set`.
pub fn jmap_destroy_all(s: &JmapSession, ids: &[String]) -> Result<(), String> {
    for chunk in ids.chunks(SET_BATCH_SIZE) {
        jmap_set_emails(s, Map::new(), chunk)?;
    }
    Ok(())
}

/// 3-tier resolution of a hashed 31-bit `uid` in `path` to `(jmap_id, blob_id)`.
pub fn jmap_resolve<F>(
    s: &JmapSession,
    state: &mut JmapState,
    path: &str,
    uid: u32,
    now_unix: i64,
    mut format_date: F,
) -> Option<(String, String)>
where
    F: FnMut(i64) -> String,
{
    if let Some(pair) = state.uids.get(&uid) {
        return Some(pair.clone());
    }
    let _ = jmap_load_folder(s, 0, 0, path, None, state, now_unix, &mut format_date);
    if let Some(pair) = state.uids.get(&uid) {
        return Some(pair.clone());
    }

    if !state.listed_ids.contains_key(&uid) {
        let fresh = state
            .looked_up
            .get(path)
            .is_some_and(|at| at.elapsed() < JMAP_RELIST_AFTER);
        if !fresh {
            if let Some((_, mailbox_id)) = state.folders.get(path).cloned() {
                state.looked_up.insert(path.to_string(), Instant::now());
                if let Ok(ids) = jmap_all_ids_in(s, &mailbox_id, json!({})) {
                    for id in ids {
                        state.listed_ids.insert(hash_uid(&id), id);
                    }
                }
            }
        }
    }

    let id = state.listed_ids.get(&uid)?.clone();
    if let Ok(fetched) = jmap_get_messages(s, &[id], 0, 0, &mut format_date) {
        for (m, jid, bid) in fetched {
            state.uids.insert(m.uid, (jid, bid));
        }
    }
    state.uids.get(&uid).cloned()
}

/// Downloads raw RFC 5322 bytes for a resolved `blob_id`.
pub fn jmap_fetch_raw(s: &JmapSession, blob_id: &str) -> Result<Vec<u8>, String> {
    jmap_download(s, blob_id)
}

/// Patches a single JMAP email ID via `Email/set`.
pub fn jmap_patch_message(s: &JmapSession, jmap_id: &str, patch: Value) -> Result<(), String> {
    let mut update = Map::new();
    update.insert(jmap_id.to_string(), patch);
    jmap_set_emails(s, update, &[])
}

/// Moves `uids` from `from_path` to `dest_path`, merging `extra` patch keys (such as `$junk`/`$seen`)
/// into each `Email/set` update, and deletes moved UIDs from `from_path` in `cache`.
#[allow(clippy::too_many_arguments)]
pub fn jmap_move_uids<F>(
    s: &JmapSession,
    account_id: u32,
    from_path: &str,
    uids: &[u32],
    dest_path: &str,
    extra: &Map<String, Value>,
    cache: Option<&Cache>,
    state: &mut JmapState,
    now_unix: i64,
    mut format_date: F,
) -> Result<usize, String>
where
    F: FnMut(i64) -> String,
{
    let Some((_, dest_mid)) = state.folders.get(dest_path).cloned() else {
        return Err(format!("unknown folder {dest_path}"));
    };
    let mut resolved = Vec::new();
    for &uid in uids {
        if let Some((jid, _)) = jmap_resolve(s, state, from_path, uid, now_unix, &mut format_date) {
            resolved.push((uid, jid));
        }
    }
    if resolved.is_empty() {
        return Ok(0);
    }

    let mut patch_map = Map::new();
    let mut mbox_obj = Map::new();
    mbox_obj.insert(dest_mid, Value::Bool(true));
    patch_map.insert("mailboxIds".into(), Value::Object(mbox_obj));
    for (k, v) in extra {
        patch_map.insert(k.clone(), v.clone());
    }
    let patch_val = Value::Object(patch_map);

    let jids: Vec<String> = resolved.iter().map(|(_, jid)| jid.clone()).collect();
    jmap_patch_all(s, &jids, patch_val)?;

    if let Some(c) = cache {
        for &(uid, _) in &resolved {
            c.delete_message(account_id, from_path, uid);
        }
    }
    Ok(resolved.len())
}

/// Locates messages in `from_path` matching `message_ids` (newest page, falling back to
/// `header: ["Message-ID", "<id>"]` query) and moves them to `dest_path` with `extra` patch keys.
#[allow(clippy::too_many_arguments)]
pub fn jmap_undo_move<F>(
    s: &JmapSession,
    account_id: u32,
    from_path: &str,
    dest_path: &str,
    message_ids: &[String],
    extra: &Map<String, Value>,
    cache: Option<&Cache>,
    state: &mut JmapState,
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
    let Some((_, from_mid)) = state.folders.get(from_path).cloned() else {
        return Err(format!("unknown folder {from_path}"));
    };

    let listed = jmap_list_messages(s, &from_mid, account_id, 0, &mut format_date)?;
    let mut found_uids = Vec::new();
    let mut matched = HashSet::new();
    for (m, jid, bid) in listed {
        state.uids.insert(m.uid, (jid, bid));
        if !m.message_id.is_empty() && wanted.contains(&m.message_id) {
            found_uids.push(m.uid);
            matched.insert(m.message_id);
        }
    }

    for mid in &wanted {
        if matched.contains(mid) {
            continue;
        }
        let exact = cache
            .map(|c| c.exact_msgids(mid))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| mid.clone());
        let filter = json!({
            "inMailbox": from_mid,
            "header": ["Message-ID", format!("<{exact}>")],
        });
        if let Ok(ids) = jmap_query_ids(s, filter, 5) {
            if let Ok(fetched) = jmap_get_messages(s, &ids, account_id, 0, &mut format_date) {
                for (m, jid, bid) in fetched {
                    state.uids.insert(m.uid, (jid, bid));
                    if wanted.contains(&m.message_id) && !found_uids.contains(&m.uid) {
                        found_uids.push(m.uid);
                    }
                }
            }
        }
    }

    jmap_move_uids(
        s,
        account_id,
        from_path,
        &found_uids,
        dest_path,
        extra,
        cache,
        state,
        now_unix,
        format_date,
    )
}

/// Permanently destroys `uids` in `path`, removing them from `state.uids` and `cache`.
#[allow(clippy::too_many_arguments)]
pub fn jmap_purge_uids<F>(
    s: &JmapSession,
    account_id: u32,
    path: &str,
    uids: &[u32],
    cache: Option<&Cache>,
    state: &mut JmapState,
    now_unix: i64,
    mut format_date: F,
) -> Result<(), String>
where
    F: FnMut(i64) -> String,
{
    let mut resolved = Vec::new();
    for &uid in uids {
        if let Some((jid, _)) = jmap_resolve(s, state, path, uid, now_unix, &mut format_date) {
            resolved.push((uid, jid));
        }
    }
    let jids: Vec<String> = resolved.iter().map(|(_, jid)| jid.clone()).collect();
    jmap_destroy_all(s, &jids)?;
    for (uid, _) in resolved {
        state.uids.remove(&uid);
        if let Some(c) = cache {
            c.delete_message(account_id, path, uid);
        }
    }
    Ok(())
}

/// Uploads `raw` (with CRLF normalization) and imports it via `Email/import` merging `email_meta`.
pub fn jmap_import_email(
    s: &JmapSession,
    raw: &[u8],
    mut email_meta: Map<String, Value>,
) -> Result<String, String> {
    let blob_id = jmap_upload(s, raw, "message/rfc822")?;
    email_meta.insert("blobId".into(), json!(blob_id));
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![(
            "Email/import",
            json!({
                "accountId": s.account,
                "emails": { "d": Value::Object(email_meta) },
            }),
        )],
    )?;
    let arg = args(&resps, 0);
    if let Some(id) = arg
        .get("created")
        .and_then(|c| c.get("d"))
        .and_then(|d| d.get("id"))
        .and_then(|i| i.as_str())
    {
        return Ok(id.to_string());
    }
    let why = arg
        .get("notCreated")
        .and_then(|nc| nc.get("d"))
        .and_then(|e| {
            e.get("description")
                .and_then(|d| d.as_str())
                .or_else(|| e.get("type").and_then(|t| t.as_str()))
        })
        .unwrap_or(IMPORT_REFUSED);
    Err(why.to_string())
}

/// Imports a raw RFC 5322 message into `mailbox_id` with explicit keyword flags.
pub fn jmap_import(
    s: &JmapSession,
    mailbox_id: &str,
    raw: &[u8],
    keywords: Map<String, Value>,
) -> Result<String, String> {
    let mut mbox = Map::new();
    mbox.insert(mailbox_id.to_string(), Value::Bool(true));
    let mut meta = Map::new();
    meta.insert("mailboxIds".into(), Value::Object(mbox));
    meta.insert("keywords".into(), Value::Object(keywords));
    jmap_import_email(s, raw, meta)
}

/// Imports a draft into `drafts_mailbox_id` with `{"$draft": true, "$seen": true}`.
pub fn jmap_import_draft(
    s: &JmapSession,
    drafts_mailbox_id: &str,
    raw: &[u8],
) -> Result<String, String> {
    let mut kw = Map::new();
    kw.insert("$draft".into(), Value::Bool(true));
    kw.insert("$seen".into(), Value::Bool(true));
    jmap_import(s, drafts_mailbox_id, raw, kw)
}

/// Imports a template into `templates_mailbox_id` with `{"$seen": true}` (no `$draft`).
pub fn jmap_import_template(
    s: &JmapSession,
    templates_mailbox_id: &str,
    raw: &[u8],
) -> Result<String, String> {
    let mut kw = Map::new();
    kw.insert("$seen".into(), Value::Bool(true));
    jmap_import(s, templates_mailbox_id, raw, kw)
}

/// Replaces `jmap_id` with a stripped MIME copy produced by `strip_fn(&raw)`, preserving
/// `mailboxIds`, `keywords`, and `receivedAt`, then destroys the original.
/// Returns `(new_jmap_id, stripped_bytes)`.
pub fn jmap_strip_attachment_with<FStrip>(
    s: &JmapSession,
    jmap_id: &str,
    blob_id: &str,
    mut strip_fn: FStrip,
) -> Result<(String, Vec<u8>), String>
where
    FStrip: FnMut(&[u8]) -> Result<Vec<u8>, String>,
{
    let raw = jmap_download(s, blob_id)?;
    let stripped = strip_fn(&raw)?;

    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![(
            "Email/get",
            json!({
                "accountId": s.account,
                "ids": [jmap_id],
                "properties": ["mailboxIds", "keywords", "receivedAt"],
            }),
        )],
    )?;
    let first = args(&resps, 0)
        .get("list")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .cloned()
        .unwrap_or(Value::Null);
    if !first.is_object() {
        return Err("The attachment is no longer in the message on the server".into());
    }

    let mut meta = Map::new();
    for key in ["mailboxIds", "keywords", "receivedAt"] {
        if let Some(val) = first.get(key) {
            if !val.is_null() {
                meta.insert(key.into(), val.clone());
            }
        }
    }

    let new_id = jmap_import_email(s, &stripped, meta)?;
    let _ = jmap_destroy_all(s, &[jmap_id.to_string()]);
    Ok((new_id, stripped))
}
