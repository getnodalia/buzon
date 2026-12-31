// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! JMAP `Mailbox/get` and `Mailbox/set` operations: role mapping, parent-chain flattening
//! with cycle guard, `childless` detection, canonical ordering, and folder CRUD.

use std::collections::{BTreeMap, HashMap};

use buzon_mail_io::sync::{chip_counts_all, folder_order};
use buzon_models::{
    assign_folder_roles, is_snoozed_name, is_templates_name, slashed_leaf, slashed_name, Folder,
    FolderKind,
};
use serde_json::{json, Map, Value};

use crate::wire::{args, jmap_call, JmapSession, CAP_CORE, CAP_MAIL};

/// A JMAP mailbox paired with its flattened Buzón [`Folder`] and total email count.
#[derive(Debug, Clone)]
pub struct JmapFolder {
    pub mailbox_id: String,
    pub folder: Folder,
    pub total: u32,
}

/// Maps an RFC 8621 lowercase mailbox role string to [`FolderKind`].
pub fn role_kind(role: &str) -> FolderKind {
    match role {
        "inbox" => FolderKind::Inbox,
        "sent" => FolderKind::Sent,
        "drafts" => FolderKind::Drafts,
        "trash" => FolderKind::Trash,
        "junk" => FolderKind::Junk,
        "archive" => FolderKind::Archive,
        "snoozed" => FolderKind::Snoozed,
        _ => FolderKind::Custom,
    }
}

struct RawMailbox {
    mailbox_id: String,
    name: String,
    path: String,
    kind: FolderKind,
    unread: u32,
    total: u32,
    childless: bool,
}

/// Lists and flattens all JMAP mailboxes into ordered, numbered [`JmapFolder`] entries.
pub fn jmap_list_folders(
    s: &JmapSession,
    account_id: u32,
    roles: &BTreeMap<String, String>,
) -> Result<Vec<JmapFolder>, String> {
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![(
            "Mailbox/get",
            json!({ "accountId": s.account, "ids": null }),
        )],
    )?;
    let list = args(&resps, 0)
        .get("list")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let by_id: HashMap<&str, &Value> = list
        .iter()
        .filter_map(|m| Some((m.get("id")?.as_str()?, m)))
        .collect();

    let mut raw_list = Vec::with_capacity(list.len());
    for m in &list {
        let Some(mailbox_id) = m.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let mut chain = vec![slashed_leaf(
            m.get("name").and_then(|v| v.as_str()).unwrap_or("?"),
        )];
        let mut parent = m.get("parentId").and_then(|v| v.as_str());
        while let Some(pid) = parent {
            if chain.len() > list.len() {
                break;
            }
            let Some(p_val) = by_id.get(pid) else {
                break;
            };
            chain.push(slashed_leaf(
                p_val.get("name").and_then(|v| v.as_str()).unwrap_or("?"),
            ));
            parent = p_val.get("parentId").and_then(|v| v.as_str());
        }
        chain.reverse();
        let depth = chain.len();
        let name = chain.last().cloned().unwrap_or_else(|| "?".into());
        let path = chain.join("/");

        let kind = if let Some(role) = m.get("role").and_then(|v| v.as_str()) {
            role_kind(role)
        } else if depth == 1 && is_templates_name(&name) {
            FolderKind::Templates
        } else if depth == 1 && is_snoozed_name(&name) {
            FolderKind::Snoozed
        } else {
            FolderKind::Custom
        };

        let total = m
            .get("totalEmails")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0) as u32;
        let unread = m
            .get("unreadEmails")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0) as u32;
        let may_create_child = m
            .get("myRights")
            .and_then(|r| r.get("mayCreateChild"))
            .and_then(Value::as_bool);
        let childless =
            may_create_child == Some(false) || s.max_depth.is_some_and(|max| depth >= max);

        raw_list.push(RawMailbox {
            mailbox_id: mailbox_id.to_string(),
            name,
            path,
            kind,
            unread,
            total,
            childless,
        });
    }

    raw_list.sort_by(|a, b| {
        folder_order(a.kind)
            .cmp(&folder_order(b.kind))
            .then_with(|| a.path.to_lowercase().cmp(&b.path.to_lowercase()))
    });

    let mut folders: Vec<Folder> = raw_list
        .iter()
        .enumerate()
        .map(|(idx, raw)| Folder {
            id: (idx + 1) as u32,
            account_id,
            name: raw.name.clone(),
            path: raw.path.clone(),
            kind: raw.kind,
            unread: raw.unread,
            childless: raw.childless,
        })
        .collect();

    assign_folder_roles(roles, &mut folders);

    let out = raw_list
        .into_iter()
        .zip(folders)
        .map(|(raw, mut folder)| {
            folder.unread = if chip_counts_all(folder.kind) {
                raw.total
            } else {
                raw.unread
            };
            JmapFolder {
                mailbox_id: raw.mailbox_id,
                folder,
                total: raw.total,
            }
        })
        .collect();

    Ok(out)
}

/// Creates a JMAP mailbox (`parent_id = None` for top-level), returning its server ID.
pub fn jmap_create_mailbox(
    s: &JmapSession,
    name: &str,
    parent_id: Option<&str>,
) -> Result<String, String> {
    let real_name = slashed_name(name);
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![(
            "Mailbox/set",
            json!({
                "accountId": s.account,
                "create": {
                    "c": {
                        "name": real_name,
                        "parentId": parent_id,
                    }
                }
            }),
        )],
    )?;
    let arg = args(&resps, 0);
    if let Some(created) = arg.get("created").and_then(|c| c.get("c")) {
        if created.is_object() {
            return Ok(created
                .get("id")
                .and_then(|i| i.as_str())
                .unwrap_or("")
                .to_string());
        }
    }
    let why = arg
        .get("notCreated")
        .and_then(|nc| nc.get("c"))
        .and_then(|e| e.get("description").and_then(|d| d.as_str()))
        .unwrap_or("the server refused");
    Err(why.to_string())
}

/// Renames and/or reparents a JMAP mailbox in a single `Mailbox/set` update call.
pub fn jmap_rename_mailbox(
    s: &JmapSession,
    mailbox_id: &str,
    new_leaf: Option<&str>,
    new_parent_id: Option<Option<&str>>,
) -> Result<(), String> {
    let mut patch = Map::new();
    if let Some(leaf) = new_leaf {
        patch.insert("name".into(), json!(slashed_name(leaf)));
    }
    if let Some(parent) = new_parent_id {
        patch.insert("parentId".into(), json!(parent));
    }
    if patch.is_empty() {
        return Ok(());
    }
    let mut update = Map::new();
    update.insert(mailbox_id.to_string(), Value::Object(patch));

    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![(
            "Mailbox/set",
            json!({
                "accountId": s.account,
                "update": Value::Object(update),
            }),
        )],
    )?;
    let arg = args(&resps, 0);
    if arg
        .get("updated")
        .and_then(|u| u.as_object())
        .is_some_and(|m| m.contains_key(mailbox_id))
    {
        return Ok(());
    }
    let why = arg
        .get("notUpdated")
        .and_then(|nu| nu.get(mailbox_id))
        .and_then(|e| e.get("description").and_then(|d| d.as_str()))
        .unwrap_or("the server refused");
    Err(why.to_string())
}

/// Destroys a JMAP mailbox via `Mailbox/set` with `onDestroyRemoveEmails: true`.
pub fn jmap_delete_mailbox(s: &JmapSession, mailbox_id: &str) -> Result<(), String> {
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_MAIL],
        vec![(
            "Mailbox/set",
            json!({
                "accountId": s.account,
                "destroy": [mailbox_id],
                "onDestroyRemoveEmails": true,
            }),
        )],
    )?;
    let arg = args(&resps, 0);
    let ok = arg
        .get("destroyed")
        .and_then(|d| d.as_array())
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(mailbox_id)));
    if ok {
        return Ok(());
    }
    let why = arg
        .get("notDestroyed")
        .and_then(|nd| nd.get(mailbox_id))
        .and_then(|e| e.get("description").and_then(|d| d.as_str()))
        .unwrap_or("the server refused");
    Err(why.to_string())
}
