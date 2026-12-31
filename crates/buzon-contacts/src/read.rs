// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Read-only Evolution Data Server SQLite address-book access, local-book assembly,
//! book ordering, and the 60-second TTL `SavedAddresses` cache.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};

use crate::details::{
    parse_vcard_fields_with, photo_key, resolve_book_members, ContactDetails, GroupFormat,
};
use crate::keyfile::keyfile_value;
use crate::local::{self, LOCAL_BOOK_UID};
use crate::vcard::{vcard_display_name, vcard_photo_with};
use crate::Contact;

/// Summary of an address book selectable by the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    pub uid: String,
    pub name: String,
    pub groups: Option<GroupFormat>,
}

/// Table/column layout of an Evolution Data Server SQLite database.
#[derive(Debug, Clone, Copy)]
pub struct EdsLayout {
    pub db_file: &'static str,
    pub cards_table: &'static str,
    pub vcard_col: &'static str,
    pub uid_col: &'static str,
    pub emails_table: &'static str,
    pub cached: bool,
}

/// EDS local address-book SQLite layout (`~/.local/share/evolution/addressbook/<folder>/contacts.db`).
pub const LOCAL_BOOKS: EdsLayout = EdsLayout {
    db_file: "contacts.db",
    cards_table: "folder_id",
    vcard_col: "vcard",
    uid_col: "uid",
    emails_table: "folder_id_email_list",
    cached: false,
};

/// EDS cached remote address-book SQLite layout (`~/.cache/evolution/addressbook/<uid>/cache.db`).
pub const CACHED_BOOKS: EdsLayout = EdsLayout {
    db_file: "cache.db",
    cards_table: "ECacheObjects",
    vcard_col: "ECacheOBJ",
    uid_col: "ECacheUID",
    emails_table: "attrlist_email_list",
    cached: true,
};

/// Both EDS SQLite storage layouts searched when reading address books.
pub const EDS_LAYOUTS: &[EdsLayout] = &[LOCAL_BOOKS, CACHED_BOOKS];

/// Returns `true` when `uid` is Buzón's reserved local address-book UID.
pub fn is_local_book(uid: &str) -> bool {
    uid == LOCAL_BOOK_UID
}

/// Constructs the [`Book`] entry for Buzón's local address book with a caller-supplied display name.
pub fn local_book_named(name: &str) -> Book {
    Book {
        uid: LOCAL_BOOK_UID.into(),
        name: name.into(),
        groups: Some(GroupFormat::Evolution),
    }
}

/// Returns `true` when a book's UID or name indicates an auto-collected contacts folder.
pub fn is_auto_collected(uid: &str, name: &str) -> bool {
    const MARKERS: &[&str] = &["collected", "recently contacted", "other contacts"];
    let uid_lower = uid.to_ascii_lowercase();
    let name_lower = name.to_ascii_lowercase();
    MARKERS
        .iter()
        .any(|marker| uid_lower.contains(marker) || name_lower.contains(marker))
}

/// Moves the book matching `uid` to index 0 while preserving the relative order of all other books.
pub fn prefer_book(books: &mut [Book], uid: &str) {
    if uid.is_empty() {
        return;
    }
    if let Some(pos) = books.iter().position(|b| b.uid == uid) {
        books[..=pos].rotate_right(1);
    }
}

/// Resolves the host XDG root directory for EDS `addressbook` storage (handling Flatpak).
pub fn eds_addressbook_dir(cached: bool) -> Option<PathBuf> {
    let is_flatpak = Path::new("/.flatpak-info").exists();
    if is_flatpak {
        let home = dirs::home_dir()?;
        if cached {
            Some(home.join(".cache/evolution/addressbook"))
        } else {
            Some(home.join(".local/share/evolution/addressbook"))
        }
    } else if cached {
        Some(dirs::cache_dir()?.join("evolution/addressbook"))
    } else {
        Some(dirs::data_dir()?.join("evolution/addressbook"))
    }
}

/// Resolves Evolution's `.source` config directory (handling Flatpak).
pub fn eds_sources_dir() -> Option<PathBuf> {
    let is_flatpak = Path::new("/.flatpak-info").exists();
    if is_flatpak {
        Some(dirs::home_dir()?.join(".config/evolution/sources"))
    } else {
        Some(dirs::config_dir()?.join("evolution/sources"))
    }
}

/// Reads `[Data Source] DisplayName` from `<config_dir>/<uid>.source`.
pub fn source_display_name(config_dir: &Path, uid: &str) -> Option<String> {
    let path = config_dir.join(format!("{uid}.source"));
    let data = std::fs::read_to_string(path).ok()?;
    keyfile_value(&data, "Data Source", "DisplayName")
}

/// Opens an EDS SQLite address-book database strictly read-only (`immutable=1` under Flatpak).
pub fn open_book_db(path: &Path) -> Result<Connection, rusqlite::Error> {
    if Path::new("/.flatpak-info").exists() {
        let uri = format!("file:{}?immutable=1", path.to_string_lossy());
        Connection::open_with_flags(
            uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
    } else {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
    }
}

/// Maps an EDS folder name under `layout` to its logical book UID.
pub fn folder_to_uid(folder_name: &str, layout: EdsLayout) -> String {
    if !layout.cached && folder_name == "system" {
        "system-address-book".into()
    } else {
        folder_name.to_string()
    }
}

/// Enumerates `(uid, db_path, layout)` tuples for all existing EDS address-book SQLite files.
pub fn discover_eds_book_dbs() -> Vec<(String, PathBuf, EdsLayout)> {
    let mut out = Vec::new();
    for &layout in EDS_LAYOUTS {
        let Some(base) = eds_addressbook_dir(layout.cached) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        for entry in entries.flatten() {
            let folder_path = entry.path();
            if !folder_path.is_dir() {
                continue;
            }
            let db_path = folder_path.join(layout.db_file);
            if !db_path.is_file() {
                continue;
            }
            let Some(folder_name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let uid = folder_to_uid(&folder_name, layout);
            out.push((uid, db_path, layout));
        }
    }
    out
}

/// Reads deduplicated `(name, email)` contacts from active EDS books and (if enabled) Buzón's
/// local address book. Returns `(contacts, any_book_failed)`.
pub fn read_contacts_in(
    active: Option<&HashMap<String, String>>,
    buzon_enabled: bool,
    saved_only: bool,
) -> (Vec<Contact>, bool) {
    let mut seen: HashSet<String> = HashSet::new();
    let mut contacts = Vec::new();
    let mut any_failed = false;

    for (uid, db_path, layout) in discover_eds_book_dbs() {
        let book_name = match active {
            Some(map) => match map.get(&uid) {
                Some(name) => name.as_str(),
                None => continue,
            },
            None => "",
        };
        if saved_only && is_auto_collected(&uid, book_name) {
            continue;
        }
        let Ok(conn) = open_book_db(&db_path) else {
            any_failed = true;
            continue;
        };
        let sql = format!(
            "SELECT c.{}, e.value FROM {} c JOIN {} e ON c.{} = e.uid",
            layout.vcard_col, layout.cards_table, layout.emails_table, layout.uid_col
        );
        let Ok(mut stmt) = conn.prepare(&sql) else {
            any_failed = true;
            continue;
        };
        let Ok(rows) = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }) else {
            any_failed = true;
            continue;
        };
        for row in rows.flatten() {
            let (vcard, raw_email) = row;
            let email = raw_email.trim();
            if !email.contains('@') {
                continue;
            }
            let key = email.to_lowercase();
            if !seen.insert(key) {
                continue;
            }
            let name = vcard_display_name(&vcard).unwrap_or_default();
            contacts.push(Contact {
                name,
                email: email.to_string(),
            });
        }
    }

    if buzon_enabled {
        for (name, email) in local::emails() {
            let email = email.trim();
            if !email.contains('@') {
                continue;
            }
            let key = email.to_lowercase();
            if seen.insert(key) {
                contacts.push(Contact {
                    name,
                    email: email.to_string(),
                });
            }
        }
    }

    (contacts, any_failed)
}

/// Parses a collection of local vCards into [`ContactDetails`] with `LOCAL_BOOK_UID`,
/// never loading `file://` photo URIs, and resolves UID-based group members.
pub fn details_from_local_vcards<F>(
    vcards: &[String],
    local_book_name: &str,
    mut format_birthday: F,
) -> Vec<ContactDetails>
where
    F: FnMut(&str) -> String,
{
    let mut cards = Vec::new();
    for raw in vcards {
        let Some(mut details) = parse_vcard_fields_with(raw, &mut format_birthday) else {
            continue;
        };
        details.photo = vcard_photo_with(raw, false);
        details.photo_key = details.photo.as_deref().map_or(0, photo_key);
        details.book_uid = LOCAL_BOOK_UID.into();
        details.book_name = local_book_name.into();
        details.raw_vcard = raw.clone();
        cards.push(details);
    }
    resolve_book_members(&mut cards);
    cards
}

/// Reads all groups from active EDS books and (if enabled) Buzón's local book, with UID-based
/// member references resolved against people in the same book.
pub fn read_groups_in<F>(
    active: Option<&HashMap<String, String>>,
    buzon_enabled: bool,
    local_book_name: &str,
    mut format_birthday: F,
) -> Vec<ContactDetails>
where
    F: FnMut(&str) -> String,
{
    let mut groups = Vec::new();

    for (uid, db_path, layout) in discover_eds_book_dbs() {
        let book_name = match active {
            Some(map) => match map.get(&uid) {
                Some(name) => name.clone(),
                None => continue,
            },
            None => uid.clone(),
        };
        let Ok(conn) = open_book_db(&db_path) else {
            continue;
        };
        let mut book_cards = read_book_details_from_conn(
            &conn,
            layout,
            &uid,
            &book_name,
            false,
            &mut format_birthday,
        );
        resolve_book_members(&mut book_cards);
        groups.extend(book_cards.into_iter().filter(|c| c.is_group()));
    }

    if buzon_enabled {
        let local_cards =
            details_from_local_vcards(&local::list_vcards(), local_book_name, &mut format_birthday);
        groups.extend(local_cards.into_iter().filter(|c| c.is_group()));
    }

    groups
}

/// Reads all people and groups across active EDS books and (if enabled) Buzón's local book,
/// deduplicated per `(book_uid, eds_uid)` for non-groups, sorted by `name.to_lowercase()`.
pub fn read_contact_details_in<F>(
    active: Option<&HashMap<String, String>>,
    buzon_enabled: bool,
    local_book_name: &str,
    mut format_birthday: F,
) -> Vec<ContactDetails>
where
    F: FnMut(&str) -> String,
{
    let mut all = Vec::new();
    let mut seen_people: HashSet<String> = HashSet::new();

    for (uid, db_path, layout) in discover_eds_book_dbs() {
        let book_name = match active {
            Some(map) => match map.get(&uid) {
                Some(name) => name.clone(),
                None => continue,
            },
            None => uid.clone(),
        };
        let Ok(conn) = open_book_db(&db_path) else {
            continue;
        };
        let mut book_cards = read_book_details_from_conn(
            &conn,
            layout,
            &uid,
            &book_name,
            true,
            &mut format_birthday,
        );
        resolve_book_members(&mut book_cards);
        push_deduped(&mut all, &mut seen_people, book_cards);
    }

    if buzon_enabled {
        let local_cards =
            details_from_local_vcards(&local::list_vcards(), local_book_name, &mut format_birthday);
        push_deduped(&mut all, &mut seen_people, local_cards);
    }

    all.sort_by_key(|a| a.name.to_lowercase());
    for c in &mut all {
        c.photo_key = c.photo.as_deref().map_or(0, photo_key);
    }
    all
}

fn push_deduped(
    all: &mut Vec<ContactDetails>,
    seen_people: &mut HashSet<String>,
    cards: Vec<ContactDetails>,
) {
    for card in cards {
        if card.is_group()
            || card.eds_uid.is_empty()
            || seen_people.insert(format!("{}\0{}", card.book_uid, card.eds_uid))
        {
            all.push(card);
        }
    }
}

fn read_book_details_from_conn<F>(
    conn: &Connection,
    layout: EdsLayout,
    book_uid: &str,
    book_name: &str,
    load_photos: bool,
    format_birthday: &mut F,
) -> Vec<ContactDetails>
where
    F: FnMut(&str) -> String,
{
    let sql = format!(
        "SELECT {}, {} FROM {}",
        layout.uid_col, layout.vcard_col, layout.cards_table
    );
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }) else {
        return Vec::new();
    };
    let mut cards = Vec::new();
    for (uid, raw) in rows.flatten() {
        let Some(mut details) = parse_vcard_fields_with(&raw, &mut *format_birthday) else {
            continue;
        };
        if details.eds_uid.is_empty() {
            details.eds_uid = uid;
        }
        if load_photos {
            details.photo = vcard_photo_with(&raw, true);
        }
        details.book_uid = book_uid.to_string();
        details.book_name = book_name.to_string();
        details.raw_vcard = raw;
        cards.push(details);
    }
    cards
}

/// 60-second TTL cache of lowercased saved contact email addresses (excluding auto-collected books).
#[derive(Clone, Default)]
pub struct SavedAddresses {
    state: Arc<Mutex<SavedAddressesInner>>,
}

#[derive(Default)]
struct SavedAddressesInner {
    read_at: Option<Instant>,
    set: Option<Arc<HashSet<String>>>,
    refreshing: bool,
}

const FRESH_FOR: Duration = Duration::from_secs(60);

impl SavedAddresses {
    /// Creates an empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the cached set of lowercased saved email addresses.
    ///
    /// On the very first call, invokes `load` synchronously (returning `None` if any book failed
    /// or the resulting set is empty). Subsequent calls past the 60s TTL return the stale snapshot
    /// immediately and spawn a deduplicated background refresh.
    pub fn get_with<F>(&self, load: F) -> Option<Arc<HashSet<String>>>
    where
        F: Fn() -> (Vec<Contact>, bool) + Send + 'static,
    {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if let Some(read_at) = guard.read_at {
            let current = guard.set.clone();
            if now.duration_since(read_at) >= FRESH_FOR && !guard.refreshing {
                guard.refreshing = true;
                let state = Arc::clone(&self.state);
                let _ = std::thread::Builder::new()
                    .name("saved-addresses-refresh".into())
                    .spawn(move || {
                        let loaded = collect_saved_set(&load);
                        let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
                        g.read_at = Some(Instant::now());
                        if loaded.is_some() {
                            g.set = loaded;
                        }
                        g.refreshing = false;
                    });
            }
            return current;
        }
        drop(guard);

        let loaded = collect_saved_set(&load);
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.read_at = Some(Instant::now());
        guard.set = loaded.clone();
        loaded
    }

    /// Triggers an asynchronous refresh using `load`, replacing the cached snapshot once complete.
    pub fn refresh_with<F>(&self, load: F)
    where
        F: Fn() -> (Vec<Contact>, bool) + Send + 'static,
    {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.refreshing {
            return;
        }
        guard.refreshing = true;
        let state = Arc::clone(&self.state);
        let _ = std::thread::Builder::new()
            .name("saved-addresses-refresh".into())
            .spawn(move || {
                let loaded = collect_saved_set(&load);
                let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
                g.read_at = Some(Instant::now());
                g.set = loaded;
                g.refreshing = false;
            });
    }
}

fn collect_saved_set<F>(load: &F) -> Option<Arc<HashSet<String>>>
where
    F: Fn() -> (Vec<Contact>, bool),
{
    let (contacts, any_failed) = load();
    if any_failed {
        return None;
    }
    let set: HashSet<String> = contacts
        .into_iter()
        .map(|c| c.email.trim().to_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    if set.is_empty() {
        None
    } else {
        Some(Arc::new(set))
    }
}
