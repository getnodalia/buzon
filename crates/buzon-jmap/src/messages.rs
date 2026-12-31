// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! JMAP `Email/query` and `Email/get` helpers and JSON-to-`Message` summary mapping.

use std::collections::HashSet;

use buzon_mail_io::ids::{hash_uid, normalize_msgid};
use buzon_mail_io::sync::pgp_preview;
use buzon_models::{Importance, Message};
use chrono::DateTime;
use serde_json::{json, Value};

use crate::wire::{args, jmap_call, JmapSession, CAP_CORE, CAP_MAIL};

/// Newest messages fetched on folder open/sync.
pub const JMAP_FIRST_PAGE: usize = 300;

/// IDs requested per `Email/query` page during background indexing.
pub const JMAP_ID_PAGE: usize = 1000;

/// Exact 20 properties requested from `Email/get`.
pub const EMAIL_PROPS: &[&str] = &[
    "id",
    "blobId",
    "threadId",
    "mailboxIds",
    "keywords",
    "hasAttachment",
    "receivedAt",
    "subject",
    "from",
    "replyTo",
    "to",
    "cc",
    "bcc",
    "messageId",
    "inReplyTo",
    "references",
    "preview",
    "header:X-Priority:asText",
    "header:Importance:asText",
    "header:Priority:asText",
];

/// Standard JMAP system keywords excluded from user `Message::keywords`.
pub const SYSTEM_KEYWORDS: &[&str] = &[
    "$seen",
    "$flagged",
    "$draft",
    "$answered",
    "$forwarded",
    "$recent",
    "$deleted",
];

/// Parsed JMAP email summary paired with `(jmap_email_id, blob_id)`.
pub type ListedEmail = (Message, String, String);

fn join_addrs(val: Option<&Value>) -> String {
    let Some(arr) = val.and_then(|v| v.as_array()) else {
        return String::new();
    };
    arr.iter()
        .filter_map(|e| e.get("email").and_then(|s| s.as_str()).map(str::trim))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Maps one `Email/get` JSON object into `(Message, jmap_id, blob_id)`.
pub fn jmap_message<F>(
    v: &Value,
    account_id: u32,
    folder_id: u32,
    mut format_date: F,
) -> Option<ListedEmail>
where
    F: FnMut(i64) -> String,
{
    let jmap_id = v.get("id")?.as_str()?.to_string();
    let blob_id = v
        .get("blobId")
        .and_then(|b| b.as_str())
        .unwrap_or("")
        .to_string();
    let uid = hash_uid(&jmap_id);

    let timestamp = v
        .get("receivedAt")
        .and_then(|t| t.as_str())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp())
        .unwrap_or(0);
    let date = if timestamp > 0 {
        format_date(timestamp)
    } else {
        String::new()
    };

    let raw_preview = v.get("preview").and_then(|p| p.as_str()).unwrap_or("");
    let collapsed: String = raw_preview
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect();
    let preview = pgp_preview(&collapsed).unwrap_or(collapsed);

    let first_from = v
        .get("from")
        .and_then(|f| f.as_array())
        .and_then(|a| a.first());
    let from_name = first_from
        .and_then(|f| f.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("")
        .to_string();
    let from_addr = first_from
        .and_then(|f| f.get("email"))
        .and_then(|e| e.as_str())
        .unwrap_or("")
        .to_string();

    let mut reply_to = join_addrs(v.get("replyTo"));
    if reply_to.eq_ignore_ascii_case(&from_addr) {
        reply_to.clear();
    }
    let to = join_addrs(v.get("to"));
    let cc = join_addrs(v.get("cc"));
    let bcc = join_addrs(v.get("bcc"));

    let kw_map = v.get("keywords").and_then(|k| k.as_object());
    let has_kw = |name: &str| -> bool {
        kw_map
            .and_then(|m| m.get(name))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    let unread = !has_kw("$seen");
    let starred = has_kw("$flagged");
    let answered = has_kw("$answered");
    let forwarded = has_kw("$forwarded");

    let mut keywords = Vec::new();
    if let Some(map) = kw_map {
        for (k, val) in map {
            if val.as_bool() == Some(true)
                && !SYSTEM_KEYWORDS.contains(&k.to_ascii_lowercase().as_str())
            {
                keywords.push(k.clone());
            }
        }
    }

    let has_attachment = v
        .get("hasAttachment")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let message_id = v
        .get("messageId")
        .and_then(|m| m.as_array())
        .and_then(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str())
                .map(|s| normalize_msgid(s.as_bytes()))
                .find(|s| !s.is_empty())
        })
        .unwrap_or_default();

    let mut refs = Vec::new();
    let mut seen_refs: HashSet<String> = HashSet::new();
    for field in ["inReplyTo", "references"] {
        if let Some(arr) = v.get(field).and_then(|r| r.as_array()) {
            for item in arr {
                if let Some(raw) = item.as_str() {
                    let norm = normalize_msgid(raw.as_bytes());
                    if !norm.is_empty() && seen_refs.insert(norm.clone()) {
                        refs.push(norm);
                    }
                }
            }
        }
    }
    let references = refs.join(" ");

    let importance = Importance::from_headers(|name| {
        v.get(format!("header:{name}:asText"))
            .and_then(|val| val.as_str())
    });

    let subject = v
        .get("subject")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .to_string();

    let msg = Message {
        id: uid,
        uid,
        account_id,
        folder_id,
        from_name,
        from_addr,
        reply_to,
        to,
        cc,
        bcc,
        subject,
        preview,
        date,
        timestamp,
        unread,
        starred,
        answered,
        forwarded,
        has_attachment,
        message_id,
        references,
        body: String::new(),
        labels: Vec::new(),
        keywords,
        importance,
        due: 0,
    };

    Some((msg, jmap_id, blob_id))
}

/// Runs `Email/query` with `filter` sorted newest-first, returning matching email IDs.
pub fn jmap_query_ids(s: &JmapSession, filter: Value, limit: usize) -> Result<Vec<String>, String> {
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![(
            "Email/query",
            json!({
                "accountId": s.account,
                "filter": filter,
                "sort": [{ "property": "receivedAt", "isAscending": false }],
                "limit": limit,
            }),
        )],
    )?;
    let ids = args(&resps, 0)
        .get("ids")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Ok(ids)
}

/// Fetches full summary properties (`EMAIL_PROPS`) for `ids` via `Email/get`.
pub fn jmap_get_messages<F>(
    s: &JmapSession,
    ids: &[String],
    account_id: u32,
    folder_id: u32,
    mut format_date: F,
) -> Result<Vec<ListedEmail>, String>
where
    F: FnMut(i64) -> String,
{
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![(
            "Email/get",
            json!({
                "accountId": s.account,
                "ids": ids,
                "properties": EMAIL_PROPS,
            }),
        )],
    )?;
    let list = args(&resps, 0)
        .get("list")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(list
        .iter()
        .filter_map(|item| jmap_message(item, account_id, folder_id, &mut format_date))
        .collect())
}

/// Runs a single batched `Email/query` (`limit = 300`, `calculateTotal = true`) + `Email/get`
/// (via result reference), returning `(listed_emails, has_more)`.
pub fn jmap_list_newest<F>(
    s: &JmapSession,
    mailbox_id: &str,
    account_id: u32,
    folder_id: u32,
    mut format_date: F,
) -> Result<(Vec<ListedEmail>, bool), String>
where
    F: FnMut(i64) -> String,
{
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![
            (
                "Email/query",
                json!({
                    "accountId": s.account,
                    "filter": { "inMailbox": mailbox_id },
                    "sort": [{ "property": "receivedAt", "isAscending": false }],
                    "limit": JMAP_FIRST_PAGE,
                    "calculateTotal": true,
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
                    "properties": EMAIL_PROPS,
                }),
            ),
        ],
    )?;

    let q_args = args(&resps, 0);
    let got_ids_len = q_args
        .get("ids")
        .and_then(|v| v.as_array())
        .map(Vec::len)
        .unwrap_or(0);
    let more = match q_args.get("total").and_then(Value::as_u64) {
        Some(total) => (total as usize) > got_ids_len,
        None => got_ids_len >= JMAP_FIRST_PAGE,
    };

    let list = args(&resps, 1)
        .get("list")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let parsed = list
        .iter()
        .filter_map(|item| jmap_message(item, account_id, folder_id, &mut format_date))
        .collect();

    Ok((parsed, more))
}

/// Convenience wrapper around [`jmap_list_newest`] discarding `has_more`.
pub fn jmap_list_messages<F>(
    s: &JmapSession,
    mailbox_id: &str,
    account_id: u32,
    folder_id: u32,
    format_date: F,
) -> Result<Vec<ListedEmail>, String>
where
    F: FnMut(i64) -> String,
{
    jmap_list_newest(s, mailbox_id, account_id, folder_id, format_date).map(|(list, _)| list)
}

/// One page of email IDs, optional `queryState`, and optional `total`.
pub type JmapIdPage = (Vec<String>, Option<String>, Option<u64>);

/// Fetches one page of email IDs at `position` (`limit = 1000`, `calculateTotal = true`),
/// returning `(ids, query_state, total)`.
pub fn jmap_id_page(
    s: &JmapSession,
    mailbox_id: &str,
    position: usize,
) -> Result<JmapIdPage, String> {
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![(
            "Email/query",
            json!({
                "accountId": s.account,
                "filter": { "inMailbox": mailbox_id },
                "sort": [{ "property": "receivedAt", "isAscending": false }],
                "position": position,
                "limit": JMAP_ID_PAGE,
                "calculateTotal": true,
            }),
        )],
    )?;
    let arg = args(&resps, 0);
    let ids = arg
        .get("ids")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let query_state = arg
        .get("queryState")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let total = arg.get("total").and_then(Value::as_u64);
    Ok((ids, query_state, total))
}

/// Scans all email IDs in `mailbox_id` matching `extra_filter` in pages of 500 (capped at 50,000).
pub fn jmap_all_ids_in(
    s: &JmapSession,
    mailbox_id: &str,
    extra_filter: Value,
) -> Result<Vec<String>, String> {
    const PAGE: usize = 500;
    const CAP: usize = 50_000;

    let mut filter = match extra_filter {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    filter.insert("inMailbox".into(), json!(mailbox_id));
    let filter_val = Value::Object(filter);

    let mut out = Vec::new();
    loop {
        let resps = jmap_call(
            s,
            &[CAP_CORE, CAP_MAIL],
            vec![(
                "Email/query",
                json!({
                    "accountId": s.account,
                    "filter": filter_val,
                    "sort": [{ "property": "receivedAt", "isAscending": false }],
                    "position": out.len(),
                    "limit": PAGE,
                }),
            )],
        )?;
        let page: Vec<String> = args(&resps, 0)
            .get("ids")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|i| i.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let got = page.len();
        out.extend(page);
        if got < PAGE || out.len() >= CAP {
            break;
        }
    }
    Ok(out)
}
