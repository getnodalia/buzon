// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Microsoft Graph mail folder discovery, well-known role probing, tree flattening,
//! numbering, and folder create/move/rename/delete operations.

use std::collections::{BTreeMap, HashMap};

use buzon_mail_io::sync::{chip_counts_all, folder_order};
use buzon_models::{
    assign_folder_roles, is_snoozed_name, is_templates_name, slashed_leaf, slashed_name, Folder,
    FolderKind,
};
use serde_json::{json, Value};

use crate::http::{graph_delete, graph_get_json, graph_paged, graph_send_json};

/// Maximum folders collected in one mailbox tree walk.
pub const FOLDERS_MAX: usize = 5000;

/// Maximum folder nesting depth walked.
pub const DEPTH_MAX: usize = 64;

/// Well-known Microsoft Graph mail folder names mapped to Buzón [`FolderKind`].
pub const WELL_KNOWN: &[(&str, FolderKind)] = &[
    ("inbox", FolderKind::Inbox),
    ("sentitems", FolderKind::Sent),
    ("drafts", FolderKind::Drafts),
    ("deleteditems", FolderKind::Trash),
    ("junkemail", FolderKind::Junk),
    ("archive", FolderKind::Archive),
];

/// A discovered Microsoft Graph mail folder paired with its server ID and total count.
#[derive(Debug, Clone)]
pub struct GraphFolder {
    pub graph_id: String,
    pub folder: Folder,
    pub total: u32,
}

struct RawFolder {
    graph_id: String,
    name: String,
    path: String,
    kind: FolderKind,
    unread: u32,
    total: u32,
}

/// Lists and flattens the Microsoft Graph folder tree, applying well-known roles,
/// top-level `Templates`/`Snoozed` detection, canonical ordering, ID numbering, manual role
/// overrides, and Drafts total-vs-unread chip counts.
pub fn graph_list_folders(
    base: &str,
    token: &str,
    account_id: u32,
    roles: &BTreeMap<String, String>,
) -> Result<Vec<GraphFolder>, String> {
    let mut well_known_ids: HashMap<String, FolderKind> = HashMap::new();
    for &(wk, kind) in WELL_KNOWN {
        let url = format!("{base}/me/mailFolders/{wk}?$select=id");
        if let Ok(val) = graph_get_json(token, &url) {
            if let Some(id) = val.get("id").and_then(|v| v.as_str()) {
                well_known_ids.insert(id.to_string(), kind);
            }
        }
    }

    let root_url = format!(
        "{base}/me/mailFolders?$top=100&$select=id,displayName,childFolderCount,unreadItemCount,totalItemCount"
    );
    let root_items = graph_paged(token, &root_url, FOLDERS_MAX)?;

    let mut collected: Vec<RawFolder> = Vec::new();
    let mut stack: Vec<(Vec<Value>, String, usize)> = vec![(root_items, String::new(), 0)];

    while let Some((items, prefix, depth)) = stack.pop() {
        for item in items {
            if collected.len() >= FOLDERS_MAX {
                break;
            }
            let Some(graph_id) = item.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let raw_name = item
                .get("displayName")
                .and_then(|v| v.as_str())
                .unwrap_or("?");
            let name = slashed_leaf(raw_name);
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let kind = if let Some(&wk_kind) = well_known_ids.get(graph_id) {
                wk_kind
            } else if prefix.is_empty() && is_templates_name(&name) {
                FolderKind::Templates
            } else if prefix.is_empty() && is_snoozed_name(&name) {
                FolderKind::Snoozed
            } else {
                FolderKind::Custom
            };
            let unread = item
                .get("unreadItemCount")
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
                .max(0) as u32;
            let total = item
                .get("totalItemCount")
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
                .max(0) as u32;
            let child_count = item
                .get("childFolderCount")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);

            collected.push(RawFolder {
                graph_id: graph_id.to_string(),
                name,
                path: path.clone(),
                kind,
                unread,
                total,
            });

            if child_count > 0 && depth < DEPTH_MAX && collected.len() < FOLDERS_MAX {
                let child_url = format!(
                    "{base}/me/mailFolders/{graph_id}/childFolders?$top=100&$select=id,displayName,childFolderCount,unreadItemCount,totalItemCount"
                );
                if let Ok(children) = graph_paged(token, &child_url, FOLDERS_MAX - collected.len())
                {
                    stack.push((children, path, depth + 1));
                }
            }
        }
    }

    collected.sort_by(|a, b| {
        folder_order(a.kind)
            .cmp(&folder_order(b.kind))
            .then_with(|| a.path.to_lowercase().cmp(&b.path.to_lowercase()))
    });

    let mut folders: Vec<Folder> = collected
        .iter()
        .enumerate()
        .map(|(idx, raw)| Folder {
            id: (idx + 1) as u32,
            account_id,
            name: raw.name.clone(),
            path: raw.path.clone(),
            kind: raw.kind,
            unread: raw.unread,
            childless: false,
        })
        .collect();

    assign_folder_roles(roles, &mut folders);

    let out = collected
        .into_iter()
        .zip(folders)
        .map(|(raw, mut folder)| {
            folder.unread = if chip_counts_all(folder.kind) {
                raw.total
            } else {
                raw.unread
            };
            GraphFolder {
                graph_id: raw.graph_id,
                folder,
                total: raw.total,
            }
        })
        .collect();

    Ok(out)
}

/// Creates a top-level or child Microsoft Graph mail folder (converting `∕` stand-in back to `/`).
pub fn graph_create_folder(
    base: &str,
    token: &str,
    parent_graph_id: Option<&str>,
    leaf_name: &str,
) -> Result<Value, String> {
    let url = match parent_graph_id {
        Some(pid) => format!("{base}/me/mailFolders/{pid}/childFolders"),
        None => format!("{base}/me/mailFolders"),
    };
    let display = slashed_name(leaf_name);
    graph_send_json("POST", token, &url, &json!({ "displayName": display }))
}

/// Moves a Graph folder to `destination` (e.g. parent Graph ID or `"msgfolderroot"`) and/or
/// renames it via `PATCH`, using the new ID returned by `/move` when present.
pub fn graph_move_folder(
    base: &str,
    token: &str,
    graph_id: &str,
    destination: Option<&str>,
    new_display_name: Option<&str>,
) -> Result<String, String> {
    let mut current_id = graph_id.to_string();
    if let Some(dest) = destination {
        let move_url = format!("{base}/me/mailFolders/{current_id}/move");
        let moved = graph_send_json("POST", token, &move_url, &json!({ "destinationId": dest }))?;
        if let Some(updated_id) = moved.get("id").and_then(|v| v.as_str()) {
            if !updated_id.is_empty() {
                current_id = updated_id.to_string();
            }
        }
    }
    if let Some(name) = new_display_name {
        let patch_url = format!("{base}/me/mailFolders/{current_id}");
        graph_send_json("PATCH", token, &patch_url, &json!({ "displayName": name }))?;
    }
    Ok(current_id)
}

/// Deletes a Microsoft Graph mail folder by Graph ID.
pub fn graph_delete_folder(base: &str, token: &str, graph_id: &str) -> Result<(), String> {
    let url = format!("{base}/me/mailFolders/{graph_id}");
    graph_delete(token, &url)
}
