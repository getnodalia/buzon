// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Thin GTK / GIO / EDS D-Bus / keyring / i18n adapter over `buzon-contacts`.

#![allow(dead_code, unused_imports)]

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use crate::config::AccountConfig;
use crate::i18n::{i18n, ni18n_f};

mod eds;

pub(crate) use buzon_contacts::{
    birthday_parts, birthday_value, contact_name, contact_names_generation, is_local_book,
    merge_found, moved_vcard, new_group_vcard, new_vcard, patched_vcard, photo_key, rank,
    set_contact_names, shown_name, shown_name_or_addr, split_vcard_line, unescape_vcard_text,
    unfold_vcard, vcard_photo_with, AddOutcome, Book, Contact, ContactDetails, ContactEdit,
    GroupEdit, GroupFormat, Labeled, Member, PhotoEdit, Postal, SuggestedGroup, Suggestion,
};
pub(crate) use eds::{
    calendar_factory_dest, factory_dest, open_book, registry_sources, sources_dest, BOOK_IFACE,
};

static PHOTO_PROVIDER_INIT: OnceLock<()> = OnceLock::new();

fn ensure_photo_provider() {
    PHOTO_PROVIDER_INIT.get_or_init(|| {
        buzon_contacts::set_books_provider(|| (active_books_map(), contact_sources::buzon_used()));
    });
}

fn localized_book_labels() -> (String, String) {
    (i18n("On This Computer"), i18n("CardDAV Address Book"))
}

fn active_books_map() -> Option<HashMap<String, String>> {
    let sources: HashMap<String, String> = registry_sources()?
        .into_iter()
        .map(|(uid, _, data)| (uid, data))
        .collect();
    let off = contact_sources::off();
    let names = contact_sources::names();
    let (on_this_computer, carddav_address_book) = localized_book_labels();
    let labels = buzon_contacts::BookLabels {
        on_this_computer: &on_this_computer,
        carddav_address_book: &carddav_address_book,
    };
    Some(buzon_contacts::active_books_from_sources(
        &sources, &off, &names, labels,
    ))
}

/// Formats a vCard `BDAY` value using the system's localized date format.
pub(crate) fn pretty_birthday(raw: &str) -> String {
    let Some((year, month, day)) = birthday_parts(raw) else {
        return raw.to_string();
    };
    if !buzon_contacts::is_valid_calendar_date(year, month, day) {
        return raw.to_string();
    }
    let y = year.unwrap_or(2000);
    let Ok(dt) = gtk::glib::DateTime::from_local(y, month as i32, day as i32, 12, 0, 0.0) else {
        return raw.to_string();
    };
    if year.is_some() {
        crate::datefmt::day_month_year(dt.to_unix())
    } else {
        crate::datefmt::day_month(dt.to_unix())
    }
}

/// Parses a vCard into [`ContactDetails`] with localized birthday formatting.
pub(crate) fn parse_vcard_fields(vcard: &str) -> Option<ContactDetails> {
    buzon_contacts::parse_vcard_fields_with(vcard, pretty_birthday)
}

/// Localized label describing a contact group's member count and Bcc visibility.
pub(crate) fn group_reach(people: usize, hide_addresses: bool) -> String {
    let n = people.to_string();
    if hide_addresses {
        ni18n_f(
            "{n} person, in Bcc",
            "{n} people, in Bcc",
            people as u32,
            &[("n", &n)],
        )
    } else {
        ni18n_f("{n} person", "{n} people", people as u32, &[("n", &n)])
    }
}

/// Buzón's local address book entry with its localized display name.
pub(crate) fn local_book() -> Book {
    buzon_contacts::local_book_named(&i18n("Buzón Address Book"))
}

/// Offline demonstration address books.
pub(crate) fn demo_books() -> Vec<Book> {
    buzon_contacts::demo::demo_books(&i18n("Buzón Address Book"), &i18n("On This Computer"))
}

/// Offline demonstration contacts and groups.
pub(crate) fn demo_contacts() -> Vec<ContactDetails> {
    buzon_contacts::demo::demo_contacts(&i18n("Buzón Address Book"), &i18n("On This Computer"))
}

fn read_contacts_raw(saved_only: bool) -> (Vec<Contact>, bool) {
    let active = active_books_map();
    buzon_contacts::read_contacts_in(active.as_ref(), contact_sources::buzon_used(), saved_only)
}

/// Reads deduplicated `(name, email)` contacts across all active address books.
pub(crate) fn read_contacts() -> Vec<Contact> {
    read_contacts_raw(false).0
}

/// Reads saved contact display names (excluding auto-collected books).
pub(crate) fn read_saved_names() -> HashMap<String, String> {
    buzon_contacts::build_saved_names(read_contacts_raw(true).0)
}

/// Reads full contact details across all active EDS books and Buzón's local book.
pub(crate) fn read_contact_details() -> Vec<ContactDetails> {
    let active = active_books_map();
    buzon_contacts::read_contact_details_in(
        active.as_ref(),
        contact_sources::buzon_used(),
        &i18n("Buzón Address Book"),
        pretty_birthday,
    )
}

/// Returns all writable address books, placing the user's preferred book first.
pub(crate) fn writable_books() -> Vec<Book> {
    let mut books = Vec::new();
    if let Some(raw_sources) = registry_sources() {
        let sources: HashMap<String, String> = raw_sources
            .into_iter()
            .map(|(uid, _, data)| (uid, data))
            .collect();
        let off = contact_sources::off();
        let names = contact_sources::names();
        let (on_this_computer, carddav_address_book) = localized_book_labels();
        let labels = buzon_contacts::BookLabels {
            on_this_computer: &on_this_computer,
            carddav_address_book: &carddav_address_book,
        };
        let active = buzon_contacts::active_books_from_sources(&sources, &off, &names, labels);
        if let Ok(conn) = eds::bus() {
            for (uid, name) in active {
                if !eds::book_writable(conn, &uid) {
                    continue;
                }
                let backend = sources.get(&uid).and_then(|d| {
                    buzon_contacts::keyfile::keyfile_value(d, "Address Book", "BackendName")
                });
                books.push(Book {
                    uid,
                    name,
                    groups: buzon_contacts::group_format_for(backend.as_deref()),
                });
            }
        }
        books.sort_by_key(|b| b.name.to_lowercase());
    }
    if contact_sources::buzon_used() {
        books.push(local_book());
    }
    buzon_contacts::prefer_book(&mut books, &crate::config::load_contact_book());
    books
}

/// Builds autocomplete suggestions from contacts, mail cache history, own accounts, and groups.
pub(crate) fn suggestions(own: &[(String, String)]) -> Vec<Suggestion> {
    let active = active_books_map();
    let buzon_on = contact_sources::buzon_used();
    let (contacts, _) = buzon_contacts::read_contacts_in(active.as_ref(), buzon_on, false);
    let history = crate::cache::Cache::open()
        .map(|cache| cache.address_history())
        .unwrap_or_default();
    let groups = buzon_contacts::read_groups_in(
        active.as_ref(),
        buzon_on,
        &i18n("Buzón Address Book"),
        pretty_birthday,
    );
    buzon_contacts::build_suggestions(contacts, history, own, groups)
}

/// Queries Microsoft Graph and LDAP directories concurrently.
pub(crate) fn search_directories(
    typed: &str,
    graph: &[AccountConfig],
    ldap: bool,
) -> (Vec<Suggestion>, Vec<directory::DirectoryFailure>) {
    std::thread::scope(|scope| {
        let graph_handle = scope.spawn(|| graph_directory::search(typed, graph));
        let ldap_handle = scope.spawn(|| {
            if ldap {
                directory::search(typed)
            } else {
                (Vec::new(), Vec::new())
            }
        });
        let mut found = graph_handle.join().unwrap_or_default();
        let (ldap_found, failed) = ldap_handle.join().unwrap_or_default();
        found.extend(ldap_found);
        (found, failed)
    })
}

/// Looks up matching contacts, history, groups, and optionally remote directories.
pub(crate) fn lookup(
    typed: &str,
    own: &[(String, String)],
    directories: bool,
) -> (Vec<Suggestion>, Vec<directory::DirectoryFailure>) {
    let typed = typed.trim();
    let known: Vec<Suggestion> = suggestions(own)
        .into_iter()
        .filter(|s| s.matches(typed))
        .collect();
    if directories && typed.chars().count() >= directory::MIN_QUERY {
        let (dir_found, failed) = search_directories(typed, &graph_directory::accounts(), true);
        (merge_found(known, &dir_found, typed), failed)
    } else {
        (merge_found(known, &[], typed), Vec::new())
    }
}

/// 60-second TTL cache of saved contact email addresses (excluding auto-collected books).
#[derive(Clone, Default)]
pub(crate) struct SavedAddresses(buzon_contacts::SavedAddresses);

impl SavedAddresses {
    pub(crate) fn get(&self) -> Option<Arc<HashSet<String>>> {
        self.0.get_with(|| read_contacts_raw(true))
    }

    pub(crate) fn refresh(&self) {
        self.0.refresh_with(|| read_contacts_raw(true));
    }
}

/// Registers a callback fired when the contact-photo index updates.
pub(crate) fn watch_photo_changes<F: Fn() + Send + Sync + 'static>(callback: F) {
    ensure_photo_provider();
    buzon_contacts::watch_photo_changes(callback);
}

/// Current contact-photo index generation counter.
pub(crate) fn photo_generation() -> u64 {
    ensure_photo_provider();
    buzon_contacts::photo_generation()
}

/// Returns `true` once the initial contact-photo scan has finished.
pub(crate) fn photos_ready() -> bool {
    ensure_photo_provider();
    buzon_contacts::photos_ready()
}

/// Loads all decoded contact photos matching `email`.
pub(crate) fn contact_photos(email: &str) -> Vec<Arc<[u8]>> {
    ensure_photo_provider();
    buzon_contacts::contact_photos(email)
}

/// Triggers an immediate photo-index refresh after local address-book edits.
pub(crate) fn local_changed() {
    ensure_photo_provider();
    buzon_contacts::local_changed();
}

// --- Contact & Group Write Operations (Local SQLite + EDS D-Bus) ---

fn create_contact_uid(book_uid: &str, vcard: &str) -> Result<String, String> {
    if is_local_book(book_uid) {
        let uid = local::create(vcard)?;
        local_changed();
        return Ok(uid);
    }
    let conn = eds::bus()?;
    let (path, bus_name) = eds::open_book(conn, book_uid)?;
    let res = eds::book_create_contacts(conn, &path, &bus_name, vec![vcard.to_string()]);
    eds::close_book(conn, &path, &bus_name);
    let uids = res?;
    uids.into_iter()
        .next()
        .ok_or_else(|| "The address book made no contact".to_string())
}

/// Creates a new contact vCard in `book_uid`.
pub(crate) fn create_contact(book_uid: &str, vcard: &str) -> Result<(), String> {
    create_contact_uid(book_uid, vcard).map(|_| ())
}

/// Updates an existing contact vCard in `book_uid`.
pub(crate) fn modify_contact(book_uid: &str, vcard: &str) -> Result<(), String> {
    if is_local_book(book_uid) {
        local::modify(vcard)?;
        local_changed();
        return Ok(());
    }
    let conn = eds::bus()?;
    let (path, bus_name) = eds::open_book(conn, book_uid)?;
    let res = eds::book_modify_contacts(conn, &path, &bus_name, vec![vcard.to_string()]);
    eds::close_book(conn, &path, &bus_name);
    res
}

/// Deletes one or more contacts by UID from `book_uid`.
pub(crate) fn delete_contacts(book_uid: &str, uids: &[String]) -> Result<(), String> {
    if uids.is_empty() {
        return Ok(());
    }
    if is_local_book(book_uid) {
        for uid in uids {
            local::delete(uid)?;
        }
        local_changed();
        return Ok(());
    }
    let conn = eds::bus()?;
    let (path, bus_name) = eds::open_book(conn, book_uid)?;
    let res = eds::book_remove_contacts(conn, &path, &bus_name, uids.to_vec());
    eds::close_book(conn, &path, &bus_name);
    res
}

/// Moves a contact from `from_book` into `to_book`, creating in destination before deleting source.
pub(crate) fn move_contact(
    from_book: &str,
    uid: &str,
    vcard: &str,
    to_book: &str,
) -> Result<(), String> {
    if from_book == to_book {
        return Ok(());
    }
    create_contact(to_book, vcard)?;
    delete_contacts(from_book, &[uid.to_string()])
}

/// Ensures every Apple-group member has a card UID inside `book_uid`.
fn ensure_apple_member_cards(book_uid: &str, edit: &mut GroupEdit) -> Result<(), String> {
    let existing: Vec<ContactDetails> = if is_local_book(book_uid) {
        buzon_contacts::local::list_vcards()
            .iter()
            .filter_map(|v| parse_vcard_fields(v))
            .filter(|c| !c.is_group())
            .collect()
    } else {
        let conn = eds::bus()?;
        let (path, bus_name) = eds::open_book(conn, book_uid)?;
        let res = eds::book_get_list(
            conn,
            &path,
            &bus_name,
            "(contains \"x-evolution-any-field\" \"\")",
        );
        eds::close_book(conn, &path, &bus_name);
        res.unwrap_or_default()
            .iter()
            .filter_map(|v| parse_vcard_fields(v))
            .filter(|c| !c.is_group())
            .collect()
    };

    for member in &mut edit.members {
        if !member.uid.is_empty()
            || !member.line.is_empty()
            || (member.email.is_empty() && member.card.is_empty())
        {
            continue;
        }
        let email = member.email.trim();
        let name = member.name.trim();
        let matched = if !email.is_empty() {
            existing
                .iter()
                .find(|c| c.emails.iter().any(|e| e.value.eq_ignore_ascii_case(email)))
        } else if !name.is_empty() {
            existing
                .iter()
                .find(|c| c.emails.is_empty() && c.name.trim().eq_ignore_ascii_case(name))
        } else {
            None
        };

        if let Some(found) = matched {
            member.uid = found.eds_uid.clone();
            continue;
        }

        let card_to_create = if !member.card.is_empty() {
            member.card.clone()
        } else {
            let contact_edit = ContactEdit {
                name: member.name.clone(),
                emails: if email.is_empty() {
                    Vec::new()
                } else {
                    vec![Labeled {
                        label: String::new(),
                        value: email.to_string(),
                    }]
                },
                ..ContactEdit::default()
            };
            new_vcard(&contact_edit)
        };

        let created_uid = if is_local_book(book_uid) {
            let uid = buzon_contacts::local::random_uid();
            let with_uid =
                buzon_contacts::insert_after_version(&card_to_create, &format!("UID:{uid}"));
            local::create(&with_uid)?;
            local_changed();
            uid
        } else {
            create_contact_uid(book_uid, &card_to_create)?
        };
        member.uid = created_uid;
    }
    Ok(())
}

/// Saves a new or edited contact group in `book_uid`.
pub(crate) fn save_group(
    book_uid: &str,
    format: GroupFormat,
    original: Option<&str>,
    mut edit: GroupEdit,
) -> Result<(), String> {
    let vcard = match format {
        GroupFormat::Evolution => match original {
            Some(orig) => buzon_contacts::patched_group_vcard(orig, &edit),
            None => new_group_vcard(&edit),
        },
        GroupFormat::Apple => {
            ensure_apple_member_cards(book_uid, &mut edit)?;
            let base = original.unwrap_or(buzon_contacts::EMPTY_VCARD);
            buzon_contacts::patched_apple_group(base, &edit)
        }
        GroupFormat::Kind => return Err(i18n("Buzón cannot change this kind of group")),
    };

    if original.is_some() {
        modify_contact(book_uid, &vcard)
    } else {
        create_contact(book_uid, &vcard)
    }
}

/// Moves a contact group from `from_book` into `to_book`, converting to `format`.
pub(crate) fn move_group(
    from_book: &str,
    uid: &str,
    to_book: &str,
    format: GroupFormat,
    mut edit: GroupEdit,
) -> Result<(), String> {
    if from_book == to_book {
        return Ok(());
    }
    for member in &mut edit.members {
        member.line.clear();
        member.uid.clear();
    }
    edit.kept.clear();
    save_group(to_book, format, None, edit)?;
    delete_contacts(from_book, &[uid.to_string()])
}

/// Adds `(name, email)` to `book_uid`, merging into an existing same-name contact when possible.
pub(crate) fn add_or_merge(book_uid: &str, name: &str, email: &str) -> Result<AddOutcome, String> {
    let email_trimmed = email.trim();
    if let Some(existing) = read_contacts()
        .into_iter()
        .find(|c| c.email.eq_ignore_ascii_case(email_trimmed))
    {
        return Ok(AddOutcome::AlreadyPresent(existing.name));
    }

    let name_trimmed = name.trim();
    if !name_trimmed.is_empty() {
        let book_vcards = if is_local_book(book_uid) {
            buzon_contacts::local::list_vcards()
        } else {
            let conn = eds::bus()?;
            let (path, bus_name) = eds::open_book(conn, book_uid)?;
            let query = format!(
                "(is \"full_name\" \"{}\")",
                buzon_contacts::sexpr_escape(name_trimmed)
            );
            let res = eds::book_get_list(conn, &path, &bus_name, &query);
            eds::close_book(conn, &path, &bus_name);
            res.unwrap_or_default()
        };
        if let Some(target) = buzon_contacts::merge_target(&book_vcards, name_trimmed) {
            let updated = buzon_contacts::add_email_to_vcard(target, email_trimmed);
            modify_contact(book_uid, &updated)?;
            return Ok(AddOutcome::Merged(name_trimmed.to_string()));
        }
    }

    let card = buzon_contacts::vcard_for(name_trimmed, email_trimmed);
    create_contact(book_uid, &card)?;
    Ok(AddOutcome::Created)
}

/// Imports one or more `.vcf` files into Buzón's local address book.
pub(crate) fn import_vcf_files(paths: &[PathBuf]) -> Result<local::ImportOutcome, String> {
    let outcome = local::import_files(paths);
    local_changed();
    Ok(outcome)
}

// --- Submodules ---

pub(crate) mod local {
    use std::path::{Path, PathBuf};

    use buzon_contacts::local::LocalError;

    use crate::i18n::{i18n, i18n_f};

    pub(crate) use buzon_contacts::local::{
        count, db_paths, emails, exists, group_vcards, list_vcards, photo_entries, vcard_by_uid,
        ImportOutcome, LOCAL_BOOK_UID,
    };

    fn localize_error(err: &LocalError) -> String {
        match err {
            LocalError::MissingFields => {
                i18n("A contact needs a name, an email address or a phone number")
            }
            LocalError::ContactTooLarge => i18n("The contact is too large"),
            LocalError::Utf16Unsupported => i18n("UTF-16 files are not supported"),
            LocalError::NotTextFile => i18n("The file is not a text file"),
            LocalError::FileTooLarge { limit_mb } => i18n_f(
                "The file is larger than {size} MB",
                &[("size", &limit_mb.to_string())],
            ),
            other => other.to_string(),
        }
    }

    pub(crate) fn create(vcard: &str) -> Result<String, String> {
        buzon_contacts::local::create(vcard).map_err(|e| localize_error(&e))
    }

    pub(crate) fn modify(vcard: &str) -> Result<String, String> {
        buzon_contacts::local::modify(vcard).map_err(|e| localize_error(&e))
    }

    pub(crate) fn delete(uid: &str) -> Result<(), String> {
        buzon_contacts::local::delete(uid).map_err(|e| localize_error(&e))
    }

    pub(crate) fn delete_all() -> Result<usize, String> {
        buzon_contacts::local::delete_all().map_err(|e| localize_error(&e))
    }

    pub(crate) fn export_to(path: &Path) -> Result<usize, String> {
        buzon_contacts::local::export_to(path).map_err(|e| localize_error(&e))
    }

    pub(crate) fn import_files(paths: &[PathBuf]) -> ImportOutcome {
        buzon_contacts::local::import_files_with(paths, localize_error)
    }
}

pub(crate) mod carddav {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use buzon_contacts::carddav::{StatusStrings, UrlError, SIGN_IN_GRACE, SYNC_AFTER};

    use crate::i18n::{i18n, i18n_f};

    use super::{contact_sources, eds};

    pub(crate) use buzon_contacts::carddav::{Account, ServerUrl, Status};

    static LAST_SYNC: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

    fn localized_status_strings() -> (String, String, String, String, String) {
        (
            i18n("Enter the password to sign in."),
            i18n("The server did not accept the user name or password."),
            i18n("The server's certificate could not be verified."),
            i18n("The server's certificate could not be verified: {error}"),
            i18n("Could not connect to the server."),
        )
    }

    pub(crate) fn parse_url(text: &str) -> Result<ServerUrl, String> {
        buzon_contacts::carddav::parse_url(text).map_err(|err| match err {
            UrlError::Empty => i18n("Enter the server's address."),
            UrlError::NotAServer(raw) => {
                i18n_f("“{text}” is not a server address.", &[("text", &raw)])
            }
            UrlError::BadScheme => i18n("The address starts with https:// or http://."),
        })
    }

    pub(crate) fn list() -> Result<Vec<Account>, String> {
        let sources = eds::registry_sources().ok_or_else(eds::not_available)?;
        let by_uid: HashMap<String, String> = sources
            .iter()
            .map(|(uid, _, data)| (uid.clone(), data.clone()))
            .collect();
        let mut books_by_parent: HashMap<String, Vec<String>> = HashMap::new();
        for (uid, _, data) in &sources {
            if buzon_contacts::keyfile::KeyFile::parse_lossy(data).has_group("Address Book") {
                let parent = contact_sources::group_of(uid, &by_uid);
                books_by_parent.entry(parent).or_default().push(uid.clone());
            }
        }
        let mut out = Vec::new();
        for (uid, path, data) in sources {
            let books = books_by_parent.remove(&uid).unwrap_or_default();
            if let Some(account) = Account::from_source(&uid, &path, &data, books) {
                out.push(account);
            }
        }
        Ok(out)
    }

    pub(crate) fn save(account: &Account, password: Option<&str>) -> Result<String, String> {
        let server = parse_url(&account.url)?;
        let data = account.to_source(&server);
        if account.uid.is_empty() {
            let uid = eds::new_source_uid();
            if let Some(pw) = password.filter(|p| !p.is_empty()) {
                let _ = crate::config::store_eds_password(&uid, &account.title(), pw);
            }
            eds::create_source(&uid, data)?;
            Ok(uid)
        } else {
            eds::write_source(&account.path, data)?;
            if let Some(pw) = password.filter(|p| !p.is_empty()) {
                let _ = crate::config::store_eds_password(&account.uid, &account.title(), pw);
                let _ = eds::invoke_authenticate(&account.path, &account.user, pw);
            }
            Ok(account.uid.clone())
        }
    }

    pub(crate) fn set_enabled(account: &Account, enabled: bool) -> Result<(), String> {
        let mut updated = account.clone();
        updated.enabled = enabled;
        save(&updated, None).map(|_| ())
    }

    pub(crate) fn remove(account: &Account) -> Result<(), String> {
        eds::remove_source(&account.path)?;
        crate::config::delete_eds_password(&account.uid);
        Ok(())
    }

    pub(crate) fn has_password(account: &Account) -> bool {
        !account.uid.is_empty() && crate::config::has_eds_password(&account.uid)
    }

    pub(crate) fn status(account: &Account) -> Status {
        let (reason, _, _, _, message) =
            eds::last_credentials_args(&account.path).unwrap_or_default();
        let conn_status = eds::connection_status(&account.path);
        let has_pw = has_password(account);
        let (s1, s2, s3, s4, s5) = localized_status_strings();
        let strings = StatusStrings {
            needs_password: &s1,
            rejected: &s2,
            ssl_failed: &s3,
            ssl_failed_detail: &s4,
            connect_failed: &s5,
        };
        buzon_contacts::carddav::classify_status(
            &reason,
            &message,
            &conn_status,
            has_pw,
            !account.books.is_empty(),
            strings,
        )
    }

    pub(crate) fn sync_books(force: bool) -> bool {
        let Some(raw) = eds::registry_sources() else {
            return false;
        };
        let sources: HashMap<String, String> =
            raw.into_iter().map(|(uid, _, data)| (uid, data)).collect();
        let off = contact_sources::off();
        let uids = buzon_contacts::carddav::server_books(&sources, &off);
        let Ok(conn) = eds::bus() else {
            return false;
        };
        let tracker = LAST_SYNC.get_or_init(|| Mutex::new(HashMap::new()));
        let mut synced_any = false;
        for uid in uids {
            if !force {
                let fresh = tracker
                    .lock()
                    .ok()
                    .and_then(|g| g.get(&uid).copied())
                    .is_some_and(|at| at.elapsed() < SYNC_AFTER);
                if fresh {
                    continue;
                }
            }
            if let Ok((path, bus_name)) = eds::open_book(conn, &uid) {
                if eds::book_refresh(conn, &path, &bus_name).is_ok() {
                    synced_any = true;
                    if let Ok(mut g) = tracker.lock() {
                        g.insert(uid.clone(), Instant::now());
                    }
                }
                eds::close_book(conn, &path, &bus_name);
            }
        }
        synced_any
    }

    pub(crate) fn await_books(uid: &str, limit: Duration, signing_in: bool) -> Option<Account> {
        let start = Instant::now();
        let mut latest: Option<Account> = None;
        loop {
            if let Ok(accounts) = list() {
                if let Some(acc) = accounts.into_iter().find(|a| a.uid == uid) {
                    let st = status(&acc);
                    let has_books = !acc.books.is_empty();
                    let grace_over = start.elapsed() >= SIGN_IN_GRACE;
                    latest = Some(acc);
                    if buzon_contacts::carddav::is_settled(&st, has_books, signing_in, grace_over) {
                        if has_books {
                            sync_books(true);
                        }
                        return latest;
                    }
                }
            }
            if start.elapsed() >= limit {
                if latest.as_ref().is_some_and(|a| !a.books.is_empty()) {
                    sync_books(true);
                }
                return latest;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

pub(crate) mod directory {
    use std::time::{Duration, Instant};

    use buzon_contacts::directory::{
        connect_error, contacts_from_vcards, is_stale_book_error, search_sexp, state,
        suggestions_from_vcard, ErrorStrings, EDS_SIGN_IN, MAX_QUERY_BYTES,
    };

    use crate::i18n::i18n;

    use super::{contact_sources, eds, pretty_birthday, ContactDetails, Suggestion};

    pub(crate) use buzon_contacts::directory::{
        parse_server, Directory, DirectoryFailure, Security, MIN_QUERY,
    };

    pub(crate) mod eds_source {
        pub(crate) use crate::contacts::eds::{
            bus, create_source, invoke_authenticate, new_source_uid, not_available, remove_source,
            write_source,
        };
    }

    pub(crate) use eds::bus;

    fn localized_error_strings() -> (
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
    ) {
        (
            i18n("The directory cannot be searched without signing in. Add a sign-in to it in Settings → Contacts."),
            i18n("The directory needs a password. Add it in Settings → Contacts."),
            i18n("The directory did not accept the password."),
            i18n("The directory's certificate could not be verified."),
            i18n("The directory's certificate could not be verified: {error}"),
            i18n("Could not connect to {server} over TLS. Check the server, the port and that it takes LDAPS."),
            i18n("Could not connect to {server}. Check the server and the port."),
            i18n("Could not start StartTLS with {server}: the server does not offer it, or its certificate is not trusted."),
            i18n("Could not reach {server}. Check the server's name and the network."),
            i18n("{name} did not answer: {error}"),
        )
    }

    fn format_connect_error(dir: &Directory, reason: &str, detail: &str, fallback: &str) -> String {
        let (s1, s2, s3, s4, s5, s6, s7, s8, s9, s10) = localized_error_strings();
        let strings = ErrorStrings {
            needs_sign_in: &s1,
            needs_password: &s2,
            rejected: &s3,
            ssl_failed: &s4,
            ssl_failed_detail: &s5,
            offline_ldaps: &s6,
            offline_plain: &s7,
            starttls_failed: &s8,
            unreachable: &s9,
            did_not_answer: &s10,
        };
        connect_error(dir, reason, detail, fallback, strings)
    }

    pub(crate) fn list_changed() {
        state().list_changed();
    }

    pub(crate) fn last_error(uid: &str) -> Option<String> {
        state().last_error(uid)
    }

    pub(crate) fn has_password(dir: &Directory) -> bool {
        !dir.uid.is_empty()
            && crate::config::load_cloud_password(&format!("ldap:{}", dir.uid)).is_some()
    }

    pub(crate) fn list() -> Result<Vec<Directory>, String> {
        let sources = eds::registry_sources().ok_or_else(eds::not_available)?;
        let mut dirs = Vec::new();
        for (uid, path, data) in sources {
            if let Some(dir) = Directory::from_source(&uid, &path, &data) {
                if dir.wants_security_moved() {
                    let _ = eds::write_source(&dir.path, dir.to_source());
                }
                dirs.push(dir);
            }
        }
        Ok(dirs)
    }

    pub(crate) fn save(dir: &Directory, password: Option<&str>) -> Result<String, String> {
        let data = dir.to_source();
        let uid = if dir.uid.is_empty() {
            let new_uid = eds::new_source_uid();
            eds::create_source(&new_uid, data)?;
            new_uid
        } else {
            eds::write_source(&dir.path, data)?;
            dir.uid.clone()
        };
        if let Some(pw) = password {
            let key = format!("ldap:{uid}");
            if pw.is_empty() {
                crate::config::delete_cloud_password(&key);
            } else {
                let _ = crate::config::store_cloud_password(&key, pw);
                if !dir.path.is_empty() {
                    let _ = eds::invoke_authenticate(&dir.path, &dir.bind_dn, pw);
                }
            }
        }
        state().clear_failure(&uid);
        list_changed();
        Ok(uid)
    }

    pub(crate) fn set_enabled(dir: &Directory, enabled: bool) -> Result<(), String> {
        let mut updated = dir.clone();
        updated.enabled = enabled;
        save(&updated, None).map(|_| ())
    }

    pub(crate) fn remove(dir: &Directory) -> Result<(), String> {
        eds::remove_source(&dir.path)?;
        crate::config::delete_cloud_password(&format!("ldap:{}", dir.uid));
        state().clear_failure(&dir.uid);
        list_changed();
        Ok(())
    }

    fn enabled() -> Vec<Directory> {
        state().enabled_with(|| {
            let off = contact_sources::off();
            list()
                .unwrap_or_default()
                .into_iter()
                .filter(|d| d.enabled && !off.contains(&d.uid))
                .collect()
        })
    }

    pub(crate) fn enabled_names() -> Vec<(String, String)> {
        enabled()
            .into_iter()
            .map(|d| (d.uid.clone(), d.title()))
            .collect()
    }

    fn query_directory(dir: &Directory, sexpr: &str) -> Result<Vec<String>, String> {
        let lock = state().dir_lock(&dir.uid);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let conn = eds::bus()?;
        let (mut path, mut bus_name) = eds::open_book(conn, &dir.uid).map_err(|err| {
            let (reason, _, _, _, detail) =
                eds::last_credentials_args(&dir.path).unwrap_or_default();
            format_connect_error(dir, &reason, &detail, &err)
        })?;

        let first = match eds::book_get_list(conn, &path, &bus_name, sexpr) {
            Ok(cards) => {
                eds::close_book(conn, &path, &bus_name);
                return Ok(cards);
            }
            Err(err) if is_stale_book_error(&err) => {
                eds::close_book(conn, &path, &bus_name);
                let reopened = eds::open_book(conn, &dir.uid)?;
                path = reopened.0;
                bus_name = reopened.1;
                eds::book_get_list(conn, &path, &bus_name, sexpr)
            }
            Err(err) => Err(err),
        };

        let err = match first {
            Ok(cards) => {
                eds::close_book(conn, &path, &bus_name);
                return Ok(cards);
            }
            Err(e) => e,
        };

        let initial_creds = eds::last_credentials_args(&dir.path).unwrap_or_default();
        let own_pw = crate::config::load_cloud_password(&format!("ldap:{}", dir.uid));
        if let Some(pw) = own_pw.as_deref() {
            if matches!(
                initial_creds.0.as_str(),
                "required" | "rejected" | "ssl_failed" | "error"
            ) {
                let _ = eds::invoke_authenticate(&dir.path, &dir.bind_dn, pw);
            }
        } else if matches!(
            initial_creds.0.as_str(),
            "rejected" | "ssl_failed" | "error"
        ) {
            eds::close_book(conn, &path, &bus_name);
            return Err(format_connect_error(
                dir,
                &initial_creds.0,
                &initial_creds.4,
                &err,
            ));
        }

        let start = Instant::now();
        let wait_limit = Duration::from_secs(12);
        while start.elapsed() < wait_limit {
            std::thread::sleep(Duration::from_millis(250));
            if let Ok(cards) = eds::book_get_list(conn, &path, &bus_name, sexpr) {
                eds::close_book(conn, &path, &bus_name);
                return Ok(cards);
            }
            let cur = eds::last_credentials_args(&dir.path).unwrap_or_default();
            if matches!(cur.0.as_str(), "rejected" | "ssl_failed" | "error") && cur != initial_creds
            {
                eds::close_book(conn, &path, &bus_name);
                return Err(format_connect_error(dir, &cur.0, &cur.4, &err));
            }
            if cur.0 == "required" && start.elapsed() >= EDS_SIGN_IN {
                eds::close_book(conn, &path, &bus_name);
                return Err(format_connect_error(dir, &cur.0, &cur.4, &err));
            }
        }

        let final_creds = eds::last_credentials_args(&dir.path).unwrap_or_default();
        eds::close_book(conn, &path, &bus_name);
        Err(format_connect_error(
            dir,
            &final_creds.0,
            &final_creds.4,
            &err,
        ))
    }

    pub(crate) fn check(dir: &Directory) -> Result<(), String> {
        match query_directory(dir, "(is \"email\" \"buzon-check@invalid\")") {
            Ok(_) => {
                state().clear_failure(&dir.uid);
                Ok(())
            }
            Err(msg) => {
                state().record_failure(&dir.uid, msg.clone());
                Err(msg)
            }
        }
    }

    fn run_across_enabled(typed: &str) -> Vec<(Directory, Result<Vec<String>, DirectoryFailure>)> {
        let query = typed.trim();
        if query.chars().count() < MIN_QUERY || query.len() > MAX_QUERY_BYTES {
            return Vec::new();
        }
        let sexpr = search_sexp(query);
        let dirs = enabled();
        std::thread::scope(|scope| {
            let handles: Vec<_> = dirs
                .into_iter()
                .map(|dir| {
                    let s = sexpr.clone();
                    scope.spawn(move || {
                        if let Some(msg) = state().resting(&dir.uid) {
                            let failure = DirectoryFailure {
                                uid: dir.uid.clone(),
                                name: dir.title(),
                                message: msg,
                            };
                            return (dir, Err(failure));
                        }
                        match query_directory(&dir, &s) {
                            Ok(cards) => {
                                state().clear_failure(&dir.uid);
                                (dir, Ok(cards))
                            }
                            Err(msg) => {
                                state().record_failure(&dir.uid, msg.clone());
                                let failure = DirectoryFailure {
                                    uid: dir.uid.clone(),
                                    name: dir.title(),
                                    message: msg,
                                };
                                (dir, Err(failure))
                            }
                        }
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        })
    }

    pub(crate) fn search(typed: &str) -> (Vec<Suggestion>, Vec<DirectoryFailure>) {
        let mut suggestions = Vec::new();
        let mut failures = Vec::new();
        for (_, res) in run_across_enabled(typed) {
            match res {
                Ok(cards) => {
                    for card in cards {
                        suggestions.extend(suggestions_from_vcard(&card));
                    }
                }
                Err(failure) => failures.push(failure),
            }
        }
        (suggestions, failures)
    }

    pub(crate) fn search_contacts(
        typed: &str,
        limit: usize,
    ) -> (Vec<ContactDetails>, Vec<DirectoryFailure>) {
        let mut contacts = Vec::new();
        let mut failures = Vec::new();
        for (dir, res) in run_across_enabled(typed) {
            match res {
                Ok(cards) => {
                    contacts.extend(contacts_from_vcards(&dir, &cards, limit, pretty_birthday));
                }
                Err(failure) => failures.push(failure),
            }
        }
        contacts.sort_by_key(|c| c.name.to_lowercase());
        (contacts, failures)
    }
}

pub(crate) mod graph_directory {
    use crate::config::AccountConfig;

    use super::Suggestion;

    pub(crate) use buzon_contacts::graph_directory::usable;

    pub(crate) fn accounts() -> Vec<AccountConfig> {
        crate::config::load()
            .map(|all| buzon_contacts::graph_directory::usable_accounts(&all))
            .unwrap_or_default()
    }

    pub(crate) fn search(typed: &str, accounts: &[AccountConfig]) -> Vec<Suggestion> {
        buzon_contacts::graph_directory::search_with(
            typed,
            accounts,
            crate::worker::oauth_token_blocking,
            crate::worker::forget_access_token,
        )
    }
}

pub(crate) mod contact_sources {
    use std::collections::HashMap;

    use buzon_contacts::contact_sources::{
        assemble_sources, OnlineAccountInfo, SourceStrings, EDS_LOCAL_ID,
    };

    use crate::i18n::{i18n, i18n_f, ni18n_f};

    use super::{carddav, directory, eds, local};

    pub(crate) use buzon_contacts::contact_sources::{
        book_used, buzon_used, group_of, names, off, set_name, set_off, Book, Kind, Origin, Source,
    };

    fn book_count_label(n: usize) -> String {
        ni18n_f(
            "{n} address book",
            "{n} address books",
            n as u32,
            &[("n", &n.to_string())],
        )
    }

    pub(crate) fn list_with_eds() -> (Vec<Source>, bool) {
        let maybe_eds = eds::registry_sources();
        let eds_available = maybe_eds.is_some();
        let eds_sources = maybe_eds.unwrap_or_default();

        let goa_accounts: HashMap<String, OnlineAccountInfo> =
            crate::services::goa::contacts_accounts()
                .into_iter()
                .map(|(k, v)| {
                    (
                        k,
                        OnlineAccountInfo {
                            provider_type: v.provider_type,
                            provider_name: v.provider_name,
                            identity: v.identity,
                            contacts_disabled: v.contacts_disabled,
                        },
                    )
                })
                .collect();

        let off_set = off();
        let custom_names = names();
        let local_count = local::count();
        let buzon_detail = ni18n_f(
            "{n} contact, kept by Buzón",
            "{n} contacts, kept by Buzón",
            local_count as u32,
            &[("n", &local_count.to_string())],
        );

        let local_eds_count = eds_sources
            .iter()
            .filter(|(_, _, data)| {
                let kf = buzon_contacts::keyfile::KeyFile::parse_lossy(data);
                kf.has_group("Address Book")
                    && kf.non_empty("Address Book", "BackendName").as_deref() == Some("local")
            })
            .count();
        let books_str = book_count_label(local_eds_count);
        let this_computer_detail = i18n_f(
            "{books} · kept by GNOME Contacts and Evolution",
            &[("books", &books_str)],
        );

        let strings = SourceStrings {
            buzon_title: i18n("Buzón Address Book"),
            buzon_detail,
            this_computer_title: i18n("On This Computer"),
            this_computer_detail,
            online_account_fallback: i18n("Online account"),
            goa_contacts_off: i18n(
                "Contacts is switched off for this account in GNOME Online Accounts.",
            ),
            looking_for_books: i18n("Looking for address books…"),
            book_off_in_evolution: i18n("This address book is switched off in Evolution."),
            carddav_fallback_title: i18n("CardDAV Address Book"),
        };

        let sources = assemble_sources(
            &eds_sources,
            &goa_accounts,
            &off_set,
            &custom_names,
            &strings,
            carddav::status,
            |uid| crate::config::load_cloud_password(&format!("ldap:{uid}")).is_some(),
            book_count_label,
        );
        (sources, eds_available)
    }

    pub(crate) fn list() -> Vec<Source> {
        list_with_eds().0
    }

    pub(crate) fn switch_source(source: &Source, on: bool) -> Result<(), String> {
        match &source.kind {
            Kind::Buzon => set_off(local::LOCAL_BOOK_UID, !on),
            Kind::ThisComputer => set_off(EDS_LOCAL_ID, !on),
            Kind::CardDav(account) => {
                set_off(&source.id, !on)?;
                if on && !account.enabled {
                    carddav::set_enabled(account, true)?;
                }
                Ok(())
            }
            Kind::Ldap(dir) => {
                set_off(&source.id, !on)?;
                if on && !dir.enabled {
                    directory::set_enabled(dir, true)?;
                }
                directory::list_changed();
                Ok(())
            }
            Kind::Online | Kind::Other => set_off(&source.id, !on),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::glib::variant::ToVariant;

    #[test]
    fn registry_reply_keeps_sources_and_skips_unrelated_objects() {
        let mut source_props: HashMap<String, gtk::glib::Variant> = HashMap::new();
        source_props.insert("UID".into(), "book-1".to_variant());
        source_props.insert(
            "Data".into(),
            "[Data Source]\nDisplayName=Work\n".to_variant(),
        );

        let mut source_ifaces: HashMap<String, HashMap<String, gtk::glib::Variant>> =
            HashMap::new();
        source_ifaces.insert(eds::SOURCE_IFACE.into(), source_props);

        let mut other_ifaces: HashMap<String, HashMap<String, gtk::glib::Variant>> = HashMap::new();
        other_ifaces.insert("org.example.Unrelated".into(), HashMap::new());

        let mut managed: HashMap<
            gtk::glib::variant::ObjectPath,
            HashMap<String, HashMap<String, gtk::glib::Variant>>,
        > = HashMap::new();
        managed.insert(
            gtk::glib::variant::ObjectPath::try_from("/org/gnome/evolution/dataserver/Source/1")
                .unwrap(),
            source_ifaces,
        );
        managed.insert(
            gtk::glib::variant::ObjectPath::try_from("/org/example/Other").unwrap(),
            other_ifaces,
        );

        let reply = (managed,).to_variant();
        let parsed = eds::sources_from_reply(&reply);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0, "book-1");
        assert_eq!(parsed[0].1, "/org/gnome/evolution/dataserver/Source/1");
        assert!(parsed[0].2.contains("DisplayName=Work"));
    }
}
