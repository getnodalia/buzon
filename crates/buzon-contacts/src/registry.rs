// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure EDS `.source` keyfile inspection: display naming, parent-chain resolution,
//! group-format classification, and active-book filtering.

use std::collections::{HashMap, HashSet};

use crate::contact_sources::{book_used, group_of};
use crate::details::GroupFormat;
use crate::keyfile::{keyfile_value, KeyFile};

/// Localized labels passed into [`book_display_name`].
#[derive(Debug, Clone, Copy)]
pub struct BookLabels<'a> {
    pub on_this_computer: &'a str,
    pub carddav_address_book: &'a str,
}

impl Default for BookLabels<'static> {
    fn default() -> Self {
        Self {
            on_this_computer: "On This Computer",
            carddav_address_book: "CardDAV Address Book",
        }
    }
}

/// Classifies the group representation supported by an EDS address-book backend.
pub fn group_format_for(backend: Option<&str>) -> Option<GroupFormat> {
    match backend {
        None | Some("local") => Some(GroupFormat::Evolution),
        Some("google" | "microsoft365" | "ldap") => None,
        Some(_) => Some(GroupFormat::Apple),
    }
}

/// Returns `true` when `[Data Source] Enabled` is explicitly `false`.
pub fn data_source_disabled(data: &str) -> bool {
    KeyFile::parse(data)
        .ok()
        .and_then(|kf| kf.boolean("Data Source", "Enabled"))
        == Some(false)
}

/// Walks up the `[Data Source] Parent` chain (up to 4 hops) and returns `true` when `uid`
/// exists as an `[Address Book]` source and neither it nor any ancestor is disabled.
pub fn book_uid_active(uid: &str, sources: &HashMap<String, String>) -> bool {
    let Some(data) = sources.get(uid) else {
        return false;
    };
    let Ok(kf) = KeyFile::parse(data) else {
        return false;
    };
    if !kf.has_group("Address Book") {
        return false;
    }
    if kf.boolean("Data Source", "Enabled") == Some(false) {
        return false;
    }
    let mut parent = kf.non_empty("Data Source", "Parent");
    for _ in 0..4 {
        let Some(p_uid) = parent else {
            break;
        };
        let Some(p_data) = sources.get(&p_uid) else {
            break;
        };
        if data_source_disabled(p_data) {
            return false;
        }
        parent = keyfile_value(p_data, "Data Source", "Parent");
    }
    true
}

/// Computes the display name for an EDS address book source by walking up to 4 parent hops.
pub fn book_display_name(
    book_data: &str,
    sources: &HashMap<String, String>,
    labels: BookLabels<'_>,
) -> String {
    let own_kf = KeyFile::parse_lossy(book_data);
    let own = own_kf.non_empty("Data Source", "DisplayName");
    let mut backend = own_kf.non_empty("Address Book", "BackendName");
    let mut identity: Option<String> = None;
    let mut top_display: Option<String> = None;

    let mut parent = own_kf.non_empty("Data Source", "Parent");
    for _ in 0..4 {
        let Some(p_uid) = parent else {
            break;
        };
        let Some(p_data) = sources.get(&p_uid) else {
            break;
        };
        let pkf = KeyFile::parse_lossy(p_data);
        if let Some(col_backend) = pkf.non_empty("Collection", "BackendName") {
            backend = Some(col_backend);
        }
        if identity.is_none() {
            identity = pkf.non_empty("Collection", "Identity");
        }
        if let Some(disp) = pkf.non_empty("Data Source", "DisplayName") {
            top_display = Some(disp);
        }
        parent = pkf.non_empty("Data Source", "Parent");
    }

    let account = identity.or(top_display).or_else(|| own.clone());
    let mut label = match (backend.as_deref(), account.as_deref()) {
        (Some("local"), _) | (None, None) => labels.on_this_computer.to_string(),
        (Some("google"), Some(a)) => format!("Google — {a}"),
        (Some("google"), None) => "Google".to_string(),
        (Some("microsoft365"), Some(a)) => format!("Microsoft 365 — {a}"),
        (Some("microsoft365"), None) => "Microsoft 365".to_string(),
        (Some("ldap"), Some(a)) => format!("LDAP — {a}"),
        (Some("ldap"), None) => "LDAP".to_string(),
        (_, Some(a)) => format!("CardDAV — {a}"),
        (_, None) => labels.carddav_address_book.to_string(),
    };

    if let Some(own_name) = own {
        if Some(&own_name) != account.as_ref() {
            label.push_str(" · ");
            label.push_str(&own_name);
        }
    }
    label
}

/// Applies an account-level custom name (from `contacts.toml`) to a book's display name.
pub fn with_account_name(name: String, account: Option<&String>) -> String {
    let Some(acc) = account else {
        return name;
    };
    if let Some((_, own)) = name.split_once(" · ") {
        format!("{acc} · {own}")
    } else if let Some((_, own)) = name.split_once(" — ") {
        format!("{acc} · {own}")
    } else {
        acc.clone()
    }
}

/// Applies a book-level custom name (from `contacts.toml`) to a book's display name.
pub fn with_given_name(name: String, given: Option<&String>) -> String {
    let Some(g) = given else {
        return name;
    };
    if let Some((account, _)) = name.split_once(" · ") {
        format!("{account} · {g}")
    } else if name.contains(" — ") {
        format!("{name} · {g}")
    } else {
        g.clone()
    }
}

/// Resolves the final display name for `uid` using `sources` plus optional Buzón custom `names`.
pub fn book_uid_name(
    uid: &str,
    sources: &HashMap<String, String>,
    names: &HashMap<String, String>,
    labels: BookLabels<'_>,
) -> String {
    let Some(data) = sources.get(uid) else {
        return uid.to_string();
    };
    let base = book_display_name(data, sources, labels);
    let group_id = group_of(uid, sources);
    let account_name = if group_id != uid {
        names.get(&group_id)
    } else {
        None
    };
    let with_acc = with_account_name(base, account_name);
    with_given_name(with_acc, names.get(uid))
}

/// Builds the active-books map (`uid -> display_name`) from registry sources, excluding
/// disabled EDS sources and entries switched off in `contacts.toml`.
pub fn active_books_from_sources(
    sources: &HashMap<String, String>,
    off: &HashSet<String>,
    names: &HashMap<String, String>,
    labels: BookLabels<'_>,
) -> HashMap<String, String> {
    let mut active = HashMap::new();
    for uid in sources.keys() {
        if book_uid_active(uid, sources) && book_used(uid, sources, off) {
            active.insert(uid.clone(), book_uid_name(uid, sources, names, labels));
        }
    }
    active
}
