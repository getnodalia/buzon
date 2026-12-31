// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! JMAP `Identity/get` and `EmailSubmission/set` with rollback and reply-beside fallback.

use buzon_config::accounts::AccountConfig;
use serde_json::{json, Value};

use crate::index::JmapState;
use crate::ops::{jmap_destroy_all, IMPORT_REFUSED};
use crate::wire::{args, jmap_call, jmap_upload, JmapSession, CAP_CORE, CAP_MAIL, CAP_SUBMISSION};

/// Standard prefix for `EmailSubmission/set` refusals.
pub const SUBMISSION_REFUSED: &str = "the server refused to send it";

/// Fetches raw JMAP identity objects via `Identity/get`.
pub fn jmap_identities(s: &JmapSession) -> Result<Vec<Value>, String> {
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_SUBMISSION],
        vec![(
            "Identity/get",
            json!({ "accountId": s.account, "ids": null }),
        )],
    )?;
    let list = args(&resps, 0)
        .get("list")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(list)
}

/// Extracts `(name, email)` pairs from an `Identity/get` list for non-empty emails.
pub fn identity_pairs(list: &[Value]) -> Vec<(String, String)> {
    list.iter()
        .filter_map(|item| {
            let email = item.get("email")?.as_str()?.trim();
            if email.is_empty() {
                return None;
            }
            let name = item
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .trim();
            Some((name.to_string(), email.to_string()))
        })
        .collect()
}

/// Picks the best JMAP identity ID for `from`:
/// 1. Exact email match (ASCII case-insensitive)
/// 2. Wildcard `*@domain` match (ASCII case-insensitive)
/// 3. First identity in `list`
pub fn pick_identity<'a>(list: &'a [Value], from: &str) -> Option<&'a str> {
    let from_trimmed = from.trim();
    if let Some(id) = list.iter().find_map(|item| {
        let email = item.get("email")?.as_str()?.trim();
        email
            .eq_ignore_ascii_case(from_trimmed)
            .then(|| item.get("id")?.as_str())
            .flatten()
    }) {
        return Some(id);
    }

    if let Some((_, domain)) = from_trimmed.rsplit_once('@') {
        if !domain.is_empty() {
            if let Some(id) = list.iter().find_map(|item| {
                let email = item.get("email")?.as_str()?.trim();
                let suffix = email.strip_prefix("*@")?;
                suffix
                    .eq_ignore_ascii_case(domain)
                    .then(|| item.get("id")?.as_str())
                    .flatten()
            }) {
                return Some(id);
            }
        }
    }

    list.first()
        .and_then(|item| item.get("id"))
        .and_then(|id| id.as_str())
}

/// Looks up the JMAP sending identity ID for `from`.
pub fn jmap_identity_for(s: &JmapSession, from: &str) -> Result<String, String> {
    let list = jmap_identities(s)?;
    pick_identity(&list, from)
        .map(str::to_string)
        .ok_or_else(|| "the server offers no sending identity for this account".to_string())
}

/// Uploads `raw`, imports it into `sent_mailbox_id`, and submits it via `EmailSubmission/set`.
/// Rolls back (destroys) the imported email if submission fails.
pub fn jmap_submit(
    s: &JmapSession,
    raw: &[u8],
    from: &str,
    rcpts: &[String],
    sent_mailbox_id: &str,
) -> Result<String, String> {
    let blob = jmap_upload(s, raw, "message/rfc822")?;
    let identity = jmap_identity_for(s, from)?;

    let import_resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![(
            "Email/import",
            json!({
                "accountId": s.account,
                "emails": {
                    "m": {
                        "blobId": blob,
                        "mailboxIds": { sent_mailbox_id: true },
                        "keywords": { "$seen": true },
                    }
                }
            }),
        )],
    )?;
    let import_arg = args(&import_resps, 0);
    let Some(email_id) = import_arg
        .get("created")
        .and_then(|c| c.get("m"))
        .and_then(|m| m.get("id"))
        .and_then(|i| i.as_str())
        .map(str::to_string)
    else {
        let reason = import_arg
            .get("notCreated")
            .and_then(|nc| nc.get("m"))
            .and_then(|e| {
                e.get("description")
                    .and_then(|d| d.as_str())
                    .or_else(|| e.get("type").and_then(|t| t.as_str()))
            })
            .unwrap_or("unknown reason");
        return Err(format!("{IMPORT_REFUSED}: {reason}"));
    };

    let rcpt_to: Vec<Value> = rcpts.iter().map(|r| json!({ "email": r })).collect();
    let sub_result = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL, CAP_SUBMISSION],
        vec![(
            "EmailSubmission/set",
            json!({
                "accountId": s.account,
                "create": {
                    "s": {
                        "emailId": email_id,
                        "identityId": identity,
                        "envelope": {
                            "mailFrom": { "email": from },
                            "rcptTo": rcpt_to,
                        }
                    }
                }
            }),
        )],
    );

    match sub_result {
        Ok(resps) => {
            let sub_arg = args(&resps, 0);
            if sub_arg
                .get("created")
                .and_then(|c| c.get("s"))
                .is_some_and(Value::is_object)
            {
                Ok(email_id)
            } else {
                let reason = sub_arg
                    .get("notCreated")
                    .and_then(|nc| nc.get("s"))
                    .and_then(|e| {
                        e.get("description")
                            .and_then(|d| d.as_str())
                            .or_else(|| e.get("type").and_then(|t| t.as_str()))
                    })
                    .unwrap_or("unknown reason");
                let _ = jmap_destroy_all(s, &[email_id]);
                Err(format!("{SUBMISSION_REFUSED}: {reason}"))
            }
        }
        Err(err) => {
            let _ = jmap_destroy_all(s, &[email_id]);
            Err(err)
        }
    }
}

/// Resolves the Sent copy destination `(folder_id, path, mailbox_id)`.
pub fn jmap_sent_target(
    account: &AccountConfig,
    sent_path: Option<&str>,
    state: &JmapState,
) -> Result<(u32, String, String), String> {
    if let Some(ref copy_path) = account.sent_copy_path {
        if !copy_path.is_empty() {
            if let Some((fid, mid)) = state.folders.get(copy_path) {
                return Ok((*fid, copy_path.clone(), mid.clone()));
            }
        }
    }
    if let Some(path) = sent_path {
        if let Some((fid, mid)) = state.folders.get(path) {
            return Ok((*fid, path.to_string(), mid.clone()));
        }
    }
    if let Some((fid, path)) = &state.sent {
        if let Some((_, mid)) = state.folders.get(path) {
            return Ok((*fid, path.clone(), mid.clone()));
        }
    }
    Err("the account has no Sent folder to file the copy in".into())
}

/// Submits `raw`, trying optional `reply_target` first and falling back to `sent_target` ONLY
/// when `reply_target` fails with `IMPORT_REFUSED`.
/// Returns `(email_id, filed_folder_id, filed_path)`.
#[allow(clippy::too_many_arguments)]
pub fn jmap_submit_filed(
    s: &JmapSession,
    raw: &[u8],
    from: &str,
    rcpts: &[String],
    sent_target: &(u32, String, String),
    reply_target: Option<&(u32, String, String)>,
) -> Result<(String, u32, String), String> {
    if let Some((rfid, rpath, rmid)) = reply_target {
        match jmap_submit(s, raw, from, rcpts, rmid) {
            Ok(email_id) => return Ok((email_id, *rfid, rpath.clone())),
            Err(err) if err.starts_with(IMPORT_REFUSED) => {
                tracing::warn!(
                    target: "buzon::jmap",
                    "reply-beside filing refused ({err}); falling back to Sent"
                );
            }
            Err(err) => return Err(err),
        }
    }
    let email_id = jmap_submit(s, raw, from, rcpts, &sent_target.2)?;
    Ok((email_id, sent_target.0, sent_target.1.clone()))
}
