// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Microsoft Graph message summary parsing, MAPI extended verb properties, follow-up due dates,
//! first-page listing, ID-only paging, and RFC Message-ID lookup.

use buzon_formats::percent::encode as percent_encode;
use buzon_mail_io::ids::{hash_uid, normalize_msgid};
use buzon_mail_io::sync::pgp_preview;
use buzon_models::{Importance, Message};
use chrono::{DateTime, NaiveDateTime};
use serde_json::Value;

use crate::http::{graph_get_json, graph_paged, graph_paged_more};

/// Graph `$select` + `$expand` query fragment for message summary listings.
pub const GRAPH_MSG_SELECT: &str = "$select=id,internetMessageId,conversationId,subject,bodyPreview,from,replyTo,toRecipients,ccRecipients,bccRecipients,receivedDateTime,isRead,flag,hasAttachments,categories,importance&$expand=singleValueExtendedProperties($filter=id%20eq%20'Integer%200x1081')";

/// Number of newest messages fetched on initial folder load/sync.
pub const GRAPH_FIRST_PAGE: usize = 300;

/// MAPI `PR_LAST_VERB_EXECUTED` extended property ID.
pub const MAPI_LAST_VERB: &str = "Integer 0x1081";

/// MAPI `PR_ICON_INDEX` extended property ID.
pub const MAPI_ICON_INDEX: &str = "Integer 0x1080";

/// Extracts the UTC Unix timestamp of a follow-up flag's `dueDateTime`, returning `0` unless
/// `flagStatus == "flagged"` and `dueDateTime.dateTime` parses cleanly.
pub fn graph_due(flag: &Value) -> i64 {
    if flag.get("flagStatus").and_then(|v| v.as_str()) != Some("flagged") {
        return 0;
    }
    let Some(raw) = flag
        .get("dueDateTime")
        .and_then(|d| d.get("dateTime"))
        .and_then(|v| v.as_str())
    else {
        return 0;
    };
    let head = raw.split('.').next().unwrap_or(raw).trim();
    NaiveDateTime::parse_from_str(head, "%Y-%m-%dT%H:%M:%S")
        .map(|dt| dt.and_utc().timestamp())
        .unwrap_or(0)
}

fn join_recipients(arr: Option<&Value>) -> String {
    let Some(items) = arr.and_then(|v| v.as_array()) else {
        return String::new();
    };
    items
        .iter()
        .filter_map(|entry| {
            entry
                .get("emailAddress")
                .and_then(|ea| ea.get("address"))
                .and_then(|a| a.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn last_verb(v: &Value) -> Option<u32> {
    let props = v
        .get("singleValueExtendedProperties")
        .and_then(|p| p.as_array())?;
    for prop in props {
        let Some(id) = prop.get("id").and_then(|i| i.as_str()) else {
            continue;
        };
        if id.eq_ignore_ascii_case(MAPI_LAST_VERB) {
            if let Some(s) = prop.get("value").and_then(|val| val.as_str()) {
                return s.trim().parse::<u32>().ok();
            }
            if let Some(n) = prop.get("value").and_then(|val| val.as_u64()) {
                return u32::try_from(n).ok();
            }
        }
    }
    None
}

/// Converts a Graph message summary JSON object into `(Message, graph_id)`.
pub fn graph_message<F>(
    v: &Value,
    account_id: u32,
    folder_id: u32,
    mut format_date: F,
) -> Option<(Message, String)>
where
    F: FnMut(i64) -> String,
{
    let graph_id = v.get("id")?.as_str()?.to_string();
    let uid = hash_uid(&graph_id);

    let timestamp = v
        .get("receivedDateTime")
        .and_then(|t| t.as_str())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp())
        .unwrap_or(0);
    let date = if timestamp > 0 {
        format_date(timestamp)
    } else {
        String::new()
    };

    let raw_preview = v.get("bodyPreview").and_then(|p| p.as_str()).unwrap_or("");
    let collapsed: String = raw_preview
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect();
    let preview = pgp_preview(&collapsed).unwrap_or(collapsed);

    let from_ea = v.get("from").and_then(|f| f.get("emailAddress"));
    let from_name = from_ea
        .and_then(|ea| ea.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("")
        .to_string();
    let from_addr = from_ea
        .and_then(|ea| ea.get("address"))
        .and_then(|a| a.as_str())
        .unwrap_or("")
        .to_string();

    let mut reply_to = join_recipients(v.get("replyTo"));
    if reply_to.eq_ignore_ascii_case(&from_addr) {
        reply_to.clear();
    }

    let to = join_recipients(v.get("toRecipients"));
    let cc = join_recipients(v.get("ccRecipients"));
    let bcc = join_recipients(v.get("bccRecipients"));

    let subject = v
        .get("subject")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .to_string();
    let unread = !v.get("isRead").and_then(|b| b.as_bool()).unwrap_or(true);
    let flag = v.get("flag").unwrap_or(&Value::Null);
    let starred = flag.get("flagStatus").and_then(|s| s.as_str()) == Some("flagged");
    let due = graph_due(flag);

    let (answered, forwarded) = match last_verb(v) {
        Some(102 | 103) => (true, false),
        Some(104) => (false, true),
        _ => (false, false),
    };

    let keywords = v
        .get("categories")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let has_attachment = v
        .get("hasAttachments")
        .and_then(|b| b.as_bool())
        .unwrap_or(false);

    let message_id = v
        .get("internetMessageId")
        .and_then(|m| m.as_str())
        .map(|s| normalize_msgid(s.as_bytes()))
        .unwrap_or_default();

    let references = v
        .get("conversationId")
        .and_then(|c| c.as_str())
        .filter(|c| !c.is_empty())
        .map(|c| format!("graph-conv:{}", c.to_ascii_lowercase()))
        .unwrap_or_default();

    let importance = match v
        .get("importance")
        .and_then(|i| i.as_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("high") => Importance::High,
        Some("low") => Importance::Low,
        _ => Importance::Normal,
    };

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
        due,
    };

    Some((msg, graph_id))
}

/// Lists the newest summaries in `graph_folder_id` up to `GRAPH_FIRST_PAGE`, returning
/// `(entries, has_more)`.
pub fn graph_list_messages<F>(
    base: &str,
    token: &str,
    graph_folder_id: &str,
    account_id: u32,
    folder_id: u32,
    mut format_date: F,
) -> Result<(Vec<(Message, String)>, bool), String>
where
    F: FnMut(i64) -> String,
{
    let url = format!(
        "{base}/me/mailFolders/{graph_folder_id}/messages?$top=100&$orderby=receivedDateTime%20desc&{GRAPH_MSG_SELECT}"
    );
    let (items, more) = graph_paged_more(token, &url, GRAPH_FIRST_PAGE)?;
    let parsed = items
        .iter()
        .filter_map(|v| graph_message(v, account_id, folder_id, &mut format_date))
        .collect();
    Ok((parsed, more))
}

/// Builds the initial URL for listing `(id, receivedDateTime)` pairs (1,000 per page).
pub fn graph_ids_url(base: &str, graph_folder_id: &str) -> String {
    format!(
        "{base}/me/mailFolders/{graph_folder_id}/messages?$top=1000&$orderby=receivedDateTime%20desc&$select=id,receivedDateTime"
    )
}

/// One page of `(graph_id, receivedDateTime)` entries plus optional `@odata.nextLink`.
pub type IdPage = (Vec<(String, String)>, Option<String>);

/// Fetches one page of `(id, receivedDateTime)` entries plus optional `@odata.nextLink`.
pub fn graph_id_page(token: &str, url: &str) -> Result<IdPage, String> {
    let page = graph_get_json(token, url)?;
    let ids = page
        .get("value")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let id = item.get("id")?.as_str()?.to_string();
                    let dt = item
                        .get("receivedDateTime")
                        .and_then(|d| d.as_str())
                        .unwrap_or("")
                        .to_string();
                    Some((id, dt))
                })
                .collect()
        })
        .unwrap_or_default();
    let next = page
        .get("@odata.nextLink")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    Ok((ids, next))
}

/// Lists all `(id, receivedDateTime)` entries in `graph_folder_id` across all pages.
pub fn graph_list_ids(
    base: &str,
    token: &str,
    graph_folder_id: &str,
) -> Result<Vec<(String, String)>, String> {
    let mut url = graph_ids_url(base, graph_folder_id);
    let mut all = Vec::new();
    loop {
        let (page, next) = graph_id_page(token, &url)?;
        all.extend(page);
        match next {
            Some(next_url) => url = next_url,
            None => return Ok(all),
        }
    }
}

/// Searches `graph_folder_id` for messages matching an exact RFC `internetMessageId`
/// (without surrounding angle brackets, which are added and OData-quote-escaped here).
pub fn graph_find_by_msgid<F>(
    base: &str,
    token: &str,
    graph_folder_id: &str,
    exact_msgid: &str,
    account_id: u32,
    folder_id: u32,
    mut format_date: F,
) -> Result<Vec<(Message, String)>, String>
where
    F: FnMut(i64) -> String,
{
    let escaped = exact_msgid.replace('\'', "''");
    let literal = format!("'<{escaped}>'");
    let url = format!(
        "{base}/me/mailFolders/{graph_folder_id}/messages?$filter=internetMessageId%20eq%20{}&$top=10&{GRAPH_MSG_SELECT}",
        percent_encode(&literal)
    );
    let items = graph_paged(token, &url, 10)?;
    let parsed = items
        .iter()
        .filter_map(|v| graph_message(v, account_id, folder_id, &mut format_date))
        .collect();
    Ok(parsed)
}
