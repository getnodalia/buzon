// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Microsoft Graph KQL `$search` helpers, MCP assistant search filing, category preset colors,
//! Inbox body filter hits, and auto-empty cutoff queries.

use std::collections::{HashMap, HashSet};

use buzon_cache::Cache;
use buzon_formats::percent::encode as percent_encode;
use buzon_mail_io::ids::hash_uid;
use buzon_models::{KeywordFinding, Message};
use serde_json::Value;

use crate::http::{graph_get_json, graph_paged};
use crate::index::GraphState;
use crate::messages::{graph_message, GRAPH_MSG_SELECT};

/// Maximum results requested for mailbox-wide text searches.
pub const TEXT_SEARCH_LIMIT: usize = 1000;

/// Encodes search terms into a Microsoft Graph KQL `$search` query parameter value
/// (`"\"phrase with spaces\" word"`), percent-encoded and stripping `"` / `\`.
pub fn search_param(terms: &[String]) -> String {
    let inner = terms
        .iter()
        .map(|t| t.replace(['"', '\\'], "").trim().to_string())
        .filter(|t| !t.is_empty())
        .map(|t| {
            if t.chars().any(char::is_whitespace) {
                format!("\\\"{t}\\\"")
            } else {
                t
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    percent_encode(&format!("\"{inner}\""))
}

/// Searches across `/me/messages` with KQL `$search`, returning `(folder_path, uid)` pairs
/// restricted to `paths`.
pub fn graph_find_text(
    base: &str,
    token: &str,
    terms: &[String],
    paths: &[String],
    state: &GraphState,
) -> Result<Vec<(String, u32)>, String> {
    let wanted: HashSet<&str> = paths.iter().map(String::as_str).collect();
    let url = format!(
        "{base}/me/messages?$search={}&$select=id,parentFolderId&$top=250",
        search_param(terms)
    );
    let items = graph_paged(token, &url, TEXT_SEARCH_LIMIT)?;
    let mut hits = Vec::new();
    for item in items {
        let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(parent_gid) = item.get("parentFolderId").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(path) = state.path_of(parent_gid) else {
            continue;
        };
        if wanted.contains(path.as_str()) {
            hits.push((path, hash_uid(id)));
        }
    }
    Ok(hits)
}

/// Outcome of filing Graph assistant search results into the local cache.
#[derive(Debug, Clone, Default)]
pub struct FiledSearch {
    pub hits: Vec<(String, u32)>,
    pub found: usize,
}

/// Searches `/me/messages` with full summary properties for the MCP assistant.
pub fn graph_ask_server_raw(
    base: &str,
    token: &str,
    terms: &[String],
) -> Result<Vec<Value>, String> {
    let select = GRAPH_MSG_SELECT
        .strip_prefix("$select=")
        .unwrap_or(GRAPH_MSG_SELECT);
    let url = format!(
        "{base}/me/messages?$search={}&$top=250&$select=parentFolderId,{select}",
        search_param(terms)
    );
    graph_paged(token, &url, TEXT_SEARCH_LIMIT)
}

/// Filters raw Graph assistant search JSON items to `paths`, counts all matching hits and
/// keeps the newest `keep` of each folder. Kept messages the cache lacks are added to it;
/// ones it already holds are left as they are. Kept numbers are recorded in `uids`.
#[allow(clippy::too_many_arguments)]
pub fn file_found<F>(
    items: &[Value],
    account_id: u32,
    paths: &[String],
    keep: usize,
    folders: &HashMap<String, (u32, String)>,
    uids: &mut HashMap<u32, String>,
    cache: Option<&Cache>,
    mut format_date: F,
) -> FiledSearch
where
    F: FnMut(i64) -> String,
{
    let by_gid: HashMap<&str, (&str, u32)> = folders
        .iter()
        .map(|(path, (fid, gid))| (gid.as_str(), (path.as_str(), *fid)))
        .collect();
    let wanted: HashSet<&str> = paths.iter().map(String::as_str).collect();

    let mut matched: Vec<(String, Message, String)> = Vec::new();
    for item in items {
        let Some(parent_gid) = item.get("parentFolderId").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(&(path, folder_id)) = by_gid.get(parent_gid) else {
            continue;
        };
        if !wanted.contains(path) {
            continue;
        }
        if let Some((msg, gid)) = graph_message(item, account_id, folder_id, &mut format_date) {
            matched.push((path.to_string(), msg, gid));
        }
    }

    let total_found = matched.len();
    // The answer comes by relevance.
    matched.sort_by_key(|a| std::cmp::Reverse(a.1.timestamp));

    let mut by_path: HashMap<String, Vec<(Message, String)>> = HashMap::new();
    for (path, msg, gid) in matched {
        let folder = by_path.entry(path).or_default();
        if folder.len() < keep {
            folder.push((msg, gid));
        }
    }

    let mut hits = Vec::new();
    for (path, kept) in by_path {
        let numbers: Vec<u32> = kept.iter().map(|(m, _)| m.uid).collect();
        let known: HashSet<u32> = cache
            .map(|c| c.indexed_message_ids(account_id, &path, &numbers))
            .unwrap_or_default()
            .into_iter()
            .map(|(uid, _)| uid)
            .collect();
        let mut missing = Vec::new();
        for (msg, gid) in kept {
            uids.insert(msg.uid, gid);
            hits.push((path.clone(), msg.uid));
            if !known.contains(&msg.uid) {
                missing.push(msg);
            }
        }
        if let Some(c) = cache {
            c.upsert_messages(account_id, &path, &missing);
        }
    }

    FiledSearch {
        hits,
        found: total_found,
    }
}

/// Queries Inbox for each body-filter needle, intersecting with `listed_uids` and returning
/// a map of `uid -> matching needles`.
pub fn graph_body_hits(
    base: &str,
    token: &str,
    inbox_graph_id: &str,
    needles: &[String],
    listed_uids: &HashSet<u32>,
) -> HashMap<u32, Vec<String>> {
    let mut out: HashMap<u32, Vec<String>> = HashMap::new();
    for needle in needles {
        let clean = needle.replace('"', " ");
        let param = percent_encode(&format!("\"body:{clean}\""));
        let url = format!(
            "{base}/me/mailFolders/{inbox_graph_id}/messages?$search={param}&$select=id&$top=250"
        );
        if let Ok(items) = graph_paged(token, &url, 250) {
            for item in items {
                if let Some(id) = item.get("id").and_then(|i| i.as_str()) {
                    let uid = hash_uid(id);
                    if listed_uids.contains(&uid) {
                        out.entry(uid).or_default().push(needle.clone());
                    }
                }
            }
        }
    }
    out
}

/// Maps Microsoft 365 Outlook master category preset names (`preset0`..`preset24`) to hex colors.
pub fn graph_preset_color(preset: &str) -> Option<&'static str> {
    match preset.trim().to_ascii_lowercase().as_str() {
        "preset0" => Some("#c01c28"),
        "preset1" => Some("#e66100"),
        "preset2" => Some("#865e3c"),
        "preset3" => Some("#f5c211"),
        "preset4" => Some("#2ec27e"),
        "preset5" => Some("#0e9aa7"),
        "preset6" => Some("#6b8e23"),
        "preset7" => Some("#1c71d8"),
        "preset8" => Some("#813d9c"),
        "preset9" => Some("#b5127a"),
        "preset10" => Some("#5d7c99"),
        "preset11" => Some("#3f5567"),
        "preset12" => Some("#77767b"),
        "preset13" => Some("#5e5c64"),
        "preset14" => Some("#241f31"),
        "preset15" => Some("#a51d2d"),
        "preset16" => Some("#c64600"),
        "preset17" => Some("#63452c"),
        "preset18" => Some("#e5a50a"),
        "preset19" => Some("#26a269"),
        "preset20" => Some("#0b7c85"),
        "preset21" => Some("#55701c"),
        "preset22" => Some("#1a5fb4"),
        "preset23" => Some("#613583"),
        "preset24" => Some("#8f0e5d"),
        _ => None,
    }
}

/// Queries `/me/outlook/masterCategories` and maps entries to [`KeywordFinding`]s.
pub fn graph_master_categories(
    base: &str,
    token: &str,
    account_id: u32,
    cache: Option<&Cache>,
) -> Result<Vec<KeywordFinding>, String> {
    let url = format!("{base}/me/outlook/masterCategories");
    let val = graph_get_json(token, &url)?;
    let mut findings = Vec::new();
    if let Some(items) = val.get("value").and_then(|v| v.as_array()) {
        for item in items {
            let Some(name) = item.get("displayName").and_then(|v| v.as_str()) else {
                continue;
            };
            let color = item
                .get("color")
                .and_then(|v| v.as_str())
                .and_then(graph_preset_color)
                .map(str::to_string);
            let count = cache
                .map(|c| c.count_with_keyword(account_id, name))
                .unwrap_or(0);
            findings.push(KeywordFinding {
                keyword: name.to_string(),
                name: Some(name.to_string()),
                color,
                count,
                folders: Vec::new(),
            });
        }
    }
    Ok(findings)
}

/// Lists message IDs older than `before_iso` (`YYYY-MM-DDTHH:MM:SSZ`) inside a well-known folder
/// (`junkemail` or `deleteditems`), capped at 300.
pub fn graph_list_old_ids(
    base: &str,
    token: &str,
    well_known_folder: &str,
    before_iso: &str,
) -> Result<Vec<String>, String> {
    let url = format!(
        "{base}/me/mailFolders/{well_known_folder}/messages?$filter=receivedDateTime%20le%20{before_iso}&$select=id&$top=100"
    );
    let items = graph_paged(token, &url, 300)?;
    Ok(items
        .into_iter()
        .filter_map(|v| v.get("id").and_then(|i| i.as_str()).map(str::to_string))
        .collect())
}
