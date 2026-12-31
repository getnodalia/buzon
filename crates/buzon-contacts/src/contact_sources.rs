// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! `contacts.toml` switch/naming persistence, address-book grouping, brand icon classification,
//! and contact-source list assembly.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::carddav;
use crate::directory;
use crate::keyfile::{keyfile_value, KeyFile};
use crate::local::LOCAL_BOOK_UID;

/// Reserved source ID representing Evolution's local "On This Computer" address books.
pub const EDS_LOCAL_ID: &str = "eds-local";

/// Serialized schema of `~/.config/buzon/contacts.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchFile {
    #[serde(default)]
    pub off: Vec<String>,
    #[serde(default)]
    pub names: BTreeMap<String, String>,
}

/// Kind of contact source displayed in Settings → Contacts.
#[derive(Debug, Clone)]
pub enum Kind {
    Buzon,
    ThisComputer,
    Online,
    CardDav(carddav::Account),
    Ldap(directory::Directory),
    Other,
}

/// Where a contact source was configured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Buzon,
    Online,
    Evolution,
}

/// Individual address book shown under a [`Source`].
#[derive(Debug, Clone)]
pub struct Book {
    pub uid: String,
    pub name: String,
    pub given: Option<String>,
    pub on: bool,
}

impl Book {
    /// Returns the custom Buzón name if set, otherwise the book's original name, otherwise its UID.
    pub fn shown(&self) -> &str {
        if let Some(given) = self.given.as_deref() {
            if !given.is_empty() {
                return given;
            }
        }
        if !self.name.is_empty() {
            &self.name
        } else {
            &self.uid
        }
    }
}

/// Contact source row displayed in Settings → Contacts.
#[derive(Debug, Clone)]
pub struct Source {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub own_title: String,
    pub detail: String,
    pub mark: &'static str,
    pub origin: Origin,
    pub books: Vec<Book>,
    pub on: bool,
    pub paused: Option<String>,
    pub status: Option<carddav::Status>,
}

/// Pure snapshot of a GNOME Online Accounts entry used to label [`Kind::Online`] sources.
#[derive(Debug, Clone, Default)]
pub struct OnlineAccountInfo {
    pub provider_type: String,
    pub provider_name: String,
    pub identity: String,
    pub contacts_disabled: bool,
}

/// Localized strings injected by the UI adapter when assembling the contact source list.
#[derive(Debug, Clone)]
pub struct SourceStrings {
    pub buzon_title: String,
    pub buzon_detail: String,
    pub this_computer_title: String,
    pub this_computer_detail: String,
    pub online_account_fallback: String,
    pub goa_contacts_off: String,
    pub looking_for_books: String,
    pub book_off_in_evolution: String,
    pub carddav_fallback_title: String,
}

/// Path to `~/.config/buzon/contacts.toml`.
pub fn switches_path() -> Option<PathBuf> {
    buzon_config::config_file("contacts.toml")
}

/// Parses `contacts.toml` contents into a [`SwitchFile`].
pub fn parse_switches(text: &str) -> SwitchFile {
    toml::from_str(text).unwrap_or_default()
}

/// Serializes `file` into the canonical `contacts.toml` layout (sorted `off`, BTreeMap `names`).
pub fn serialize_switches(file: &SwitchFile) -> Result<String, String> {
    let mut normalized = file.clone();
    normalized.off.sort();
    normalized.off.dedup();
    toml::to_string_pretty(&normalized).map_err(|e| e.to_string())
}

/// Reads `SwitchFile` from `path`, defaulting to empty when missing or unreadable.
pub fn load_switches_at(path: &Path) -> SwitchFile {
    std::fs::read_to_string(path)
        .map(|text| parse_switches(&text))
        .unwrap_or_default()
}

/// Writes `file` atomically to `path` with `0600` permissions.
pub fn save_switches_at(path: &Path, file: &SwitchFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        buzon_config::private_dir(parent).map_err(|e| e.to_string())?;
    }
    let text = serialize_switches(file)?;
    buzon_config::replace_file(path, |tmp| buzon_config::write_private_file(tmp, &text))
        .map_err(|e| e.to_string())
}

/// Loads the set of switched-off IDs from default `contacts.toml`.
pub fn off() -> HashSet<String> {
    switches_path()
        .map(|p| load_switches_at(&p).off.into_iter().collect())
        .unwrap_or_default()
}

/// Toggles whether `id` is switched off in default `contacts.toml`.
pub fn set_off(id: &str, is_off: bool) -> Result<(), String> {
    let path = switches_path().ok_or_else(|| "no config directory".to_string())?;
    let mut file = load_switches_at(&path);
    file.off.retain(|existing| existing != id);
    if is_off {
        file.off.push(id.to_string());
    }
    save_switches_at(&path, &file)
}

/// Loads custom Buzón display names (`uid -> name`) from default `contacts.toml`.
pub fn names() -> HashMap<String, String> {
    switches_path()
        .map(|p| load_switches_at(&p).names.into_iter().collect())
        .unwrap_or_default()
}

/// Sets or clears a custom Buzón display name for `uid` in default `contacts.toml`.
pub fn set_name(uid: &str, name: Option<&str>) -> Result<(), String> {
    let path = switches_path().ok_or_else(|| "no config directory".to_string())?;
    let mut file = load_switches_at(&path);
    match name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(trimmed) => {
            file.names.insert(uid.to_string(), trimmed.to_string());
        }
        None => {
            file.names.remove(uid);
        }
    }
    save_switches_at(&path, &file)
}

/// Returns `true` when Buzón's own local address book is not switched off.
pub fn buzon_used() -> bool {
    !off().contains(LOCAL_BOOK_UID)
}

/// Maps an EDS address-book UID to its parent source group ID:
/// - first ancestor (up to 4 hops) containing a `[Collection]` group,
/// - else `"eds-local"` when `[Address Book] BackendName == "local"`,
/// - else `uid` itself.
pub fn group_of(uid: &str, sources: &HashMap<String, String>) -> String {
    let Some(data) = sources.get(uid) else {
        return uid.to_string();
    };
    let kf = KeyFile::parse_lossy(data);
    let mut parent = kf.non_empty("Data Source", "Parent");
    for _ in 0..4 {
        let Some(p_uid) = parent else {
            break;
        };
        let Some(p_data) = sources.get(&p_uid) else {
            break;
        };
        let pkf = KeyFile::parse_lossy(p_data);
        if pkf.has_group("Collection") {
            return p_uid;
        }
        parent = pkf.non_empty("Data Source", "Parent");
    }
    if kf.non_empty("Address Book", "BackendName").as_deref() == Some("local") {
        return EDS_LOCAL_ID.to_string();
    }
    uid.to_string()
}

/// Returns `true` when neither `uid` nor its owning source group is switched off.
pub fn book_used(uid: &str, sources: &HashMap<String, String>, off: &HashSet<String>) -> bool {
    !off.contains(uid) && !off.contains(&group_of(uid, sources))
}

/// Maps a GNOME Online Account provider type / host to its symbolic brand mark.
pub fn online_mark(provider_type: &str, host: Option<&str>) -> &'static str {
    match provider_type.to_ascii_lowercase().as_str() {
        "google" => "gmail",
        "ms_graph" | "exchange" | "windows_live" => "outlook",
        "owncloud" => "nextcloud",
        _ => {
            if let Some(h) = host {
                let lower = h.to_ascii_lowercase();
                if lower.ends_with("googleapis.com") {
                    return "gmail";
                }
                if lower.contains("icloud.com") {
                    return "icloud";
                }
            }
            "x-office-address-book-symbolic"
        }
    }
}

/// Maps a CardDAV server URL to its symbolic brand mark.
pub fn carddav_mark(url: &str) -> &'static str {
    let host = carddav::parse_url(url)
        .map(|s| s.host.to_ascii_lowercase())
        .unwrap_or_default();
    if host.ends_with("icloud.com") {
        "icloud"
    } else if host.ends_with("fastmail.com") {
        "fastmail"
    } else if host.ends_with("yahoo.com") {
        "yahoo"
    } else {
        "folder-remote-symbolic"
    }
}

/// Determines whether a CardDAV EDS source was created by Buzón (`CalendarEnabled == false`
/// and `MailEnabled == false`) or externally in Evolution.
pub fn carddav_origin(data: &str) -> Origin {
    let kf = KeyFile::parse_lossy(data);
    let cal = kf.boolean("Collection", "CalendarEnabled").unwrap_or(false);
    let mail = kf.boolean("Collection", "MailEnabled").unwrap_or(false);
    if !cal && !mail {
        Origin::Buzon
    } else {
        Origin::Evolution
    }
}

/// Assembles and sorts the complete Settings → Contacts source list from pure inputs.
#[allow(clippy::too_many_arguments)]
pub fn assemble_sources<FCardStatus, FLdapOrigin, FBookCount>(
    eds_sources: &[(String, String, String)],
    goa_accounts: &HashMap<String, OnlineAccountInfo>,
    off: &HashSet<String>,
    names: &HashMap<String, String>,
    strings: &SourceStrings,
    mut carddav_status: FCardStatus,
    mut ldap_is_buzon: FLdapOrigin,
    mut format_book_count: FBookCount,
) -> Vec<Source>
where
    FCardStatus: FnMut(&carddav::Account) -> carddav::Status,
    FLdapOrigin: FnMut(&str) -> bool,
    FBookCount: FnMut(usize) -> String,
{
    let by_uid: HashMap<String, String> = eds_sources
        .iter()
        .map(|(uid, _, data)| (uid.clone(), data.clone()))
        .collect();

    // Collect address books grouped by their owning source ID.
    let mut grouped_books: HashMap<String, Vec<Book>> = HashMap::new();
    for (uid, _, data) in eds_sources {
        let kf = KeyFile::parse_lossy(data);
        if !kf.has_group("Address Book") {
            continue;
        }
        // Skip LDAP directories here; they are represented as their own top-level Ldap sources.
        if kf.non_empty("Address Book", "BackendName").as_deref() == Some("ldap") {
            continue;
        }
        let group_id = group_of(uid, &by_uid);
        let name = kf
            .non_empty("Data Source", "DisplayName")
            .unwrap_or_else(|| uid.clone());
        let eds_enabled = kf.boolean("Data Source", "Enabled").unwrap_or(true);
        let on = eds_enabled && !off.contains(uid);
        grouped_books.entry(group_id).or_default().push(Book {
            uid: uid.clone(),
            name,
            given: names.get(uid).cloned(),
            on,
        });
    }

    for books in grouped_books.values_mut() {
        books.sort_by_key(|a| a.name.to_lowercase());
    }

    let mut result = Vec::new();

    // 1. Buzón's own local address book (always first).
    result.push(Source {
        id: LOCAL_BOOK_UID.into(),
        kind: Kind::Buzon,
        title: strings.buzon_title.clone(),
        own_title: strings.buzon_title.clone(),
        detail: strings.buzon_detail.clone(),
        mark: "x-office-address-book-symbolic",
        origin: Origin::Buzon,
        books: Vec::new(),
        on: !off.contains(LOCAL_BOOK_UID),
        paused: None,
        status: None,
    });

    // 2. Evolution "On This Computer" local books (second if present).
    if let Some(local_books) = grouped_books.remove(EDS_LOCAL_ID) {
        let on = !off.contains(EDS_LOCAL_ID);
        result.push(Source {
            id: EDS_LOCAL_ID.into(),
            kind: Kind::ThisComputer,
            title: strings.this_computer_title.clone(),
            own_title: strings.this_computer_title.clone(),
            detail: strings.this_computer_detail.clone(),
            mark: "computer-symbolic",
            origin: Origin::Evolution,
            books: local_books,
            on,
            paused: None,
            status: None,
        });
    }

    // 3. Remaining sources (Online, CardDAV, LDAP, Other), sorted by title then id.
    let mut others = Vec::new();

    for (uid, path, data) in eds_sources {
        let kf = KeyFile::parse_lossy(data);

        // LDAP directory
        if let Some(dir) = directory::Directory::from_source(uid, path, data) {
            let title = dir.title();
            let detail = dir.host.clone();
            let origin = if ldap_is_buzon(uid) {
                Origin::Buzon
            } else {
                Origin::Evolution
            };
            let on = dir.enabled && !off.contains(uid);
            others.push(Source {
                id: uid.clone(),
                kind: Kind::Ldap(dir),
                title: title.clone(),
                own_title: title,
                detail,
                mark: "system-search-symbolic",
                origin,
                books: Vec::new(),
                on,
                paused: None,
                status: None,
            });
            continue;
        }

        // GNOME Online Account collection
        if kf.has_group("GNOME Online Accounts") && kf.has_group("Collection") {
            let account_id = kf.non_empty("GNOME Online Accounts", "AccountId");
            let goa = account_id.as_deref().and_then(|id| goa_accounts.get(id));
            let books = grouped_books.remove(uid).unwrap_or_default();
            let host = kf.non_empty("Authentication", "Host");
            let provider_type = goa.map(|g| g.provider_type.as_str()).unwrap_or_default();
            let mark = online_mark(provider_type, host.as_deref());
            let provider_label = if mark == "icloud" {
                "iCloud".to_string()
            } else {
                goa.map(|g| g.provider_name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| strings.online_account_fallback.clone())
            };
            let title = goa
                .map(|g| g.identity.clone())
                .filter(|s| !s.is_empty())
                .or_else(|| kf.non_empty("Collection", "Identity"))
                .or_else(|| kf.non_empty("Data Source", "DisplayName"))
                .unwrap_or_else(|| uid.clone());
            let paused = if goa.is_some_and(|g| g.contacts_disabled) {
                Some(strings.goa_contacts_off.clone())
            } else {
                None
            };
            let detail = if books.is_empty() {
                provider_label
            } else {
                format!("{provider_label} · {}", format_book_count(books.len()))
            };
            let eds_enabled = kf.boolean("Data Source", "Enabled").unwrap_or(true);
            let on = eds_enabled && paused.is_none() && !off.contains(uid);
            others.push(Source {
                id: uid.clone(),
                kind: Kind::Online,
                title: title.clone(),
                own_title: title,
                detail,
                mark,
                origin: Origin::Online,
                books,
                on,
                paused,
                status: None,
            });
            continue;
        }

        // CardDAV WebDAV collection (non-GOA)
        let book_uids: Vec<String> = grouped_books
            .get(uid)
            .map(|bs| bs.iter().map(|b| b.uid.clone()).collect())
            .unwrap_or_default();
        if let Some(account) = carddav::Account::from_source(uid, path, data, book_uids) {
            let books = grouped_books.remove(uid).unwrap_or_default();
            let title = account.title();
            let mark = carddav_mark(&account.url);
            let origin = carddav_origin(data);
            let status = carddav_status(&account);
            let detail = if books.is_empty() {
                status
                    .problem_or_looking(&strings.looking_for_books)
                    .unwrap_or_else(|| account.url.clone())
            } else {
                format_book_count(books.len())
            };
            let on = account.enabled && !off.contains(uid);
            others.push(Source {
                id: uid.clone(),
                kind: Kind::CardDav(account),
                title: title.clone(),
                own_title: title,
                detail,
                mark,
                origin,
                books,
                on,
                paused: None,
                status: Some(status),
            });
        }
    }

    // Any leftover standalone address books that did not belong to a collection above.
    for (uid, books) in grouped_books {
        let data = by_uid.get(&uid).map(String::as_str).unwrap_or("");
        let title =
            keyfile_value(data, "Data Source", "DisplayName").unwrap_or_else(|| uid.clone());
        let eds_enabled = KeyFile::parse_lossy(data)
            .boolean("Data Source", "Enabled")
            .unwrap_or(true);
        let paused = if !eds_enabled {
            Some(strings.book_off_in_evolution.clone())
        } else {
            None
        };
        let on = eds_enabled && !off.contains(&uid);
        let detail = if books.len() == 1 && books[0].uid == uid {
            String::new()
        } else {
            format_book_count(books.len())
        };
        others.push(Source {
            id: uid,
            kind: Kind::Other,
            title: title.clone(),
            own_title: title,
            detail,
            mark: "x-office-address-book-symbolic",
            origin: Origin::Evolution,
            books,
            on,
            paused,
            status: None,
        });
    }

    others.sort_by(|a, b| {
        a.title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    result.extend(others);

    // Apply custom Buzón names last (preserving `own_title`).
    for source in &mut result {
        if let Some(custom) = names.get(&source.id) {
            if !custom.trim().is_empty() {
                source.title = custom.clone();
            }
        }
        for book in &mut source.books {
            book.given = names.get(&book.uid).cloned();
        }
    }

    result
}
