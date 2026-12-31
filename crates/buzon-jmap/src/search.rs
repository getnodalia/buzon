// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! JMAP full-text search, MCP assistant search, Message-ID location, Inbox body filter hits,
//! and `List-Unsubscribe` cleanup queries.

use std::collections::{HashMap, HashSet};

use buzon_cache::Cache;
use buzon_mail_io::ids::hash_uid;
use serde_json::{json, Value};

use crate::index::JmapState;
use crate::messages::{jmap_all_ids_in, jmap_get_messages, jmap_query_ids};
use crate::wire::{args, jmap_call, JmapSession, CAP_CORE, CAP_MAIL};

/// Maximum results returned by mailbox-wide JMAP text searches.
pub const TEXT_SEARCH_LIMIT: usize = 1000;

/// Chunk size for fetching uncached summaries during assistant search.
pub const GET_CHUNK: usize = 200;

/// Builds the RFC 8621 AND-of-`text` filter object for full-text queries.
pub fn text_filter(terms: &[String]) -> Value {
    let conditions: Vec<Value> = terms.iter().map(|t| json!({ "text": t })).collect();
    json!({
        "operator": "AND",
        "conditions": conditions,
    })
}

/// Searches mailbox-wide via batched `Email/query` + `Email/get` (`id`, `mailboxIds`),
/// returning `(folder_path, uid)` hits restricted to `paths`.
pub fn jmap_find_text(
    s: &JmapSession,
    terms: &[String],
    paths: &[String],
    state: &JmapState,
) -> Result<Vec<(String, u32)>, String> {
    let wanted: HashSet<&str> = paths.iter().map(String::as_str).collect();
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![
            (
                "Email/query",
                json!({
                    "accountId": s.account,
                    "filter": text_filter(terms),
                    "sort": [{ "property": "receivedAt", "isAscending": false }],
                    "limit": TEXT_SEARCH_LIMIT,
                }),
            ),
            (
                "Email/get",
                json!({
                    "accountId": s.account,
                    "#ids": {
                        "resultOf": "0",
                        "name": "Email/query",
                        "path": "/ids",
                    },
                    "properties": ["id", "mailboxIds"],
                }),
            ),
        ],
    )?;

    let list = args(&resps, 1)
        .get("list")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut hits = Vec::new();
    for item in list {
        let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let uid = hash_uid(id);
        if let Some(mboxes) = item.get("mailboxIds").and_then(Value::as_object) {
            for (mid, active) in mboxes {
                if active.as_bool() == Some(true) {
                    if let Some(path) = state.path_of(mid) {
                        if wanted.contains(path.as_str()) {
                            hits.push((path, uid));
                        }
                    }
                }
            }
        }
    }
    Ok(hits)
}

/// Outcome of a JMAP assistant search (`on_ask_server`).
#[derive(Debug, Clone, Default)]
pub struct JmapServerSearchResult {
    pub hits: Vec<(String, u32)>,
    pub found: usize,
    pub trouble: Option<String>,
}

/// Executes an MCP assistant search across `paths`, truncating each path to `keep`, populating
/// `state.uids`, and fetching/caching any summaries missing from `cache` in chunks of 200.
#[allow(clippy::too_many_arguments)]
pub fn jmap_ask_server<F>(
    s: &JmapSession,
    account_id: u32,
    terms: &[String],
    paths: &[String],
    keep: usize,
    cache: Option<&Cache>,
    state: &mut JmapState,
    mut format_date: F,
) -> Result<JmapServerSearchResult, String>
where
    F: FnMut(i64) -> String,
{
    let wanted: HashSet<&str> = paths.iter().map(String::as_str).collect();
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![
            (
                "Email/query",
                json!({
                    "accountId": s.account,
                    "filter": text_filter(terms),
                    "sort": [{ "property": "receivedAt", "isAscending": false }],
                    "limit": TEXT_SEARCH_LIMIT,
                }),
            ),
            (
                "Email/get",
                json!({
                    "accountId": s.account,
                    "#ids": {
                        "resultOf": "0",
                        "name": "Email/query",
                        "path": "/ids",
                    },
                    "properties": ["id", "blobId", "mailboxIds"],
                }),
            ),
        ],
    )?;

    let list = args(&resps, 1)
        .get("list")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut by_path: HashMap<String, Vec<(u32, String)>> = HashMap::new();
    let mut total_found = 0usize;
    for item in list {
        let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let blob = item
            .get("blobId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let uid = hash_uid(id);
        state.uids.insert(uid, (id.to_string(), blob));
        if let Some(mboxes) = item.get("mailboxIds").and_then(Value::as_object) {
            for (mid, active) in mboxes {
                if active.as_bool() == Some(true) {
                    if let Some(path) = state.path_of(mid) {
                        if wanted.contains(path.as_str()) {
                            total_found += 1;
                            by_path.entry(path).or_default().push((uid, id.to_string()));
                        }
                    }
                }
            }
        }
    }

    let mut hits = Vec::new();
    let mut trouble: Option<String> = None;

    for (path, mut entries) in by_path {
        entries.truncate(keep);
        let uids: Vec<u32> = entries.iter().map(|(u, _)| *u).collect();
        let indexed: HashSet<u32> = cache
            .map(|c| {
                c.indexed_message_ids(account_id, &path, &uids)
                    .into_iter()
                    .map(|(u, _)| u)
                    .collect()
            })
            .unwrap_or_default();
        let missing_ids: Vec<String> = entries
            .iter()
            .filter(|(u, _)| !indexed.contains(u))
            .map(|(_, id)| id.clone())
            .collect();

        if !missing_ids.is_empty() {
            let folder_id = state.folders.get(&path).map(|(fid, _)| *fid).unwrap_or(0);
            for chunk in missing_ids.chunks(GET_CHUNK) {
                match jmap_get_messages(s, chunk, account_id, folder_id, &mut format_date) {
                    Ok(fetched) => {
                        let mut msgs = Vec::with_capacity(fetched.len());
                        for (m, jid, bid) in fetched {
                            state.uids.insert(m.uid, (jid, bid));
                            msgs.push(m);
                        }
                        if let Some(c) = cache {
                            c.upsert_messages(account_id, &path, &msgs);
                        }
                    }
                    Err(_) => {
                        if trouble.is_none() {
                            trouble = Some(format!("could not fetch what it found in {path}"));
                        }
                        break;
                    }
                }
            }
        }

        for (uid, _) in entries {
            hits.push((path.clone(), uid));
        }
    }

    Ok(JmapServerSearchResult {
        hits,
        found: total_found,
        trouble,
    })
}

/// Locates a message by RFC `Message-ID` on the server, returning `(folder_path, uid)`.
pub fn jmap_locate_msgid(
    s: &JmapSession,
    message_id: &str,
    state: &mut JmapState,
) -> Result<Option<(String, u32)>, String> {
    let ids = jmap_query_ids(s, json!({ "header": ["Message-ID", message_id] }), 5)?;
    if ids.is_empty() {
        return Ok(None);
    }
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![(
            "Email/get",
            json!({
                "accountId": s.account,
                "ids": ids,
                "properties": ["id", "blobId", "mailboxIds"],
            }),
        )],
    )?;
    let list = args(&resps, 0)
        .get("list")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for item in list {
        let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let blob = item
            .get("blobId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let uid = hash_uid(id);
        state.uids.insert(uid, (id.to_string(), blob));
        if let Some(mboxes) = item.get("mailboxIds").and_then(Value::as_object) {
            for (mid, active) in mboxes {
                if active.as_bool() == Some(true) {
                    if let Some(path) = state.path_of(mid) {
                        return Ok(Some((path, uid)));
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Queries Inbox for each body-filter needle, intersecting hashed UIDs with `listed_uids`.
pub fn jmap_body_hits(
    s: &JmapSession,
    inbox_mailbox_id: &str,
    needles: &[String],
    listed_uids: &HashSet<u32>,
) -> HashMap<u32, Vec<String>> {
    let mut out: HashMap<u32, Vec<String>> = HashMap::new();
    for needle in needles {
        let filter = json!({
            "inMailbox": inbox_mailbox_id,
            "body": needle,
        });
        if let Ok(ids) = jmap_query_ids(s, filter, 250) {
            for id in ids {
                let uid = hash_uid(&id);
                if listed_uids.contains(&uid) {
                    out.entry(uid).or_default().push(needle.clone());
                }
            }
        }
    }
    out
}

/// Finds unflagged emails in `inbox_mailbox_id` older than `before_iso` carrying a non-blank
/// `List-Unsubscribe` header (in chunks of 500).
pub fn jmap_list_unsubscribe_old(
    s: &JmapSession,
    inbox_mailbox_id: &str,
    before_iso: &str,
) -> Result<Vec<String>, String> {
    let ids = jmap_all_ids_in(
        s,
        inbox_mailbox_id,
        json!({ "before": before_iso, "notKeyword": "$flagged" }),
    )?;
    let mut matched = Vec::new();
    for chunk in ids.chunks(500) {
        let resps = jmap_call(
            s,
            &[CAP_CORE, CAP_MAIL],
            vec![(
                "Email/get",
                json!({
                    "accountId": s.account,
                    "ids": chunk,
                    "properties": ["id", "header:List-Unsubscribe"],
                }),
            )],
        )?;
        let list = args(&resps, 0)
            .get("list")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        for item in list {
            let has_unsub = item
                .get("header:List-Unsubscribe")
                .and_then(|v| v.as_str())
                .is_some_and(|h| !h.trim().is_empty());
            if has_unsub {
                if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                    matched.push(id.to_string());
                }
            }
        }
    }
    Ok(matched)
}
