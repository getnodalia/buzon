// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure-Rust contacts domain crate for Buzón: vCard parsing/serialization, local SQLite
//! address book, read-only EDS SQLite reading, background photo indexing, `contacts.toml`
//! source switches, CardDAV/LDAP `.source` INI codecs, and Microsoft Graph directory search.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use buzon_mail_io::compose::recipients::format_recipient;

pub mod carddav;
pub mod contact_sources;
pub mod demo;
pub mod details;
pub mod directory;
pub mod edit;
pub mod graph_directory;
pub mod keyfile;
pub mod local;
pub mod names;
pub mod photos;
pub mod read;
pub mod registry;
pub mod vcard;

pub use details::{
    birthday_parts, birthday_value, default_pretty_birthday, is_valid_calendar_date,
    parse_vcard_fields, parse_vcard_fields_with, person_address, photo_key, resolve_book_members,
    resolve_members, vcard_type_label, ContactDetails, GroupFormat, Labeled, Member, Postal,
};
pub use edit::{
    add_email_to_vcard, merge_target, moved_vcard, new_group_vcard, new_vcard, patched_apple_group,
    patched_group_vcard, patched_vcard, sexpr_escape, vcard_for, AddOutcome, ContactEdit,
    GroupEdit, PhotoEdit, EMPTY_VCARD,
};
pub use names::{
    build_saved_names, contact_name, contact_names_generation, set_contact_names, shown_name,
    shown_name_or_addr,
};
pub use photos::{
    contact_photos, local_changed, photo_generation, photos_ready, set_books_provider,
    watch_photo_changes,
};
pub use read::{
    details_from_local_vcards, is_auto_collected, is_local_book, local_book_named, open_book_db,
    prefer_book, read_contact_details_in, read_contacts_in, read_groups_in, source_display_name,
    Book, EdsLayout, SavedAddresses, CACHED_BOOKS, EDS_LAYOUTS, LOCAL_BOOKS,
};
pub use registry::{
    active_books_from_sources, book_display_name, book_uid_active, book_uid_name,
    data_source_disabled, group_format_for, with_account_name, with_given_name, BookLabels,
};
pub use vcard::{
    confine_to_roots, escape_vcard_text, insert_after_version, is_group_vcard,
    parse_local_file_uri, property_name, split_unescaped, split_vcard_line, unescape_vcard_text,
    unfold_vcard, vcard_display_name, vcard_photo, vcard_photo_with, MAX_PHOTO_BYTES,
};

/// A minimal contact `(name, email)` pair used for recipient suggestions and mail merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contact {
    pub name: String,
    pub email: String,
}

/// Reachable contact group payload carried inside a [`Suggestion`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestedGroup {
    pub members: Vec<Contact>,
    pub hide_addresses: bool,
}

/// A recipient autocomplete suggestion from address books, mail history, own accounts, or directories.
#[derive(Debug, Clone, Default)]
pub struct Suggestion {
    pub name: String,
    pub email: String,
    pub from_contacts: bool,
    pub from_directory: bool,
    pub score: u32,
    pub own: bool,
    pub group: Option<Arc<SuggestedGroup>>,
}

impl Suggestion {
    /// Formats this suggestion as an RFC 5322 recipient string (`Name <email>` or `email`).
    pub fn display(&self) -> String {
        format_recipient(&self.name, &self.email)
    }

    /// Case-insensitive substring match against `email` or `name`.
    pub fn matches(&self, q: &str) -> bool {
        let needle = q.to_lowercase();
        self.email.to_lowercase().contains(&needle) || self.name.to_lowercase().contains(&needle)
    }
}

/// Converts parsed group cards into deduplicated [`Suggestion`] entries (only groups with >= 1
/// reachable member are included).
pub fn group_suggestions(groups: Vec<ContactDetails>) -> Vec<Suggestion> {
    let mut seen: HashSet<(String, Vec<String>)> = HashSet::new();
    let mut out = Vec::new();
    for g in groups {
        let members: Vec<Contact> = g
            .reachable()
            .map(|m| Contact {
                name: m.name.clone(),
                email: m.email.clone(),
            })
            .collect();
        if members.is_empty() {
            continue;
        }
        let mut key_emails: Vec<String> = members.iter().map(|m| m.email.to_lowercase()).collect();
        key_emails.sort();
        if !seen.insert((g.name.to_lowercase(), key_emails)) {
            continue;
        }
        out.push(Suggestion {
            name: g.name,
            email: String::new(),
            from_contacts: true,
            from_directory: false,
            score: 0,
            own: false,
            group: Some(Arc::new(SuggestedGroup {
                members,
                hide_addresses: g.hide_addresses,
            })),
        });
    }
    out
}

/// Builds the combined autocomplete suggestion list from contacts, mail cache history,
/// the user's own addresses, and contact groups.
pub fn build_suggestions(
    contacts: Vec<Contact>,
    history: Vec<(String, String, u32)>,
    own: &[(String, String)],
    groups: Vec<ContactDetails>,
) -> Vec<Suggestion> {
    let own_keys: HashSet<String> = own
        .iter()
        .map(|(_, email)| email.trim().to_lowercase())
        .filter(|e| e.contains('@'))
        .collect();

    let mut by_email: HashMap<String, Suggestion> = HashMap::new();

    for c in contacts {
        let email = c.email.trim();
        let key = email.to_lowercase();
        if key.is_empty() || own_keys.contains(&key) {
            continue;
        }
        by_email.entry(key).or_insert_with(|| Suggestion {
            name: c.name,
            email: email.to_string(),
            from_contacts: true,
            from_directory: false,
            score: 0,
            own: false,
            group: None,
        });
    }

    for (name, email, count) in history {
        let email_trimmed = email.trim();
        let key = email_trimmed.to_lowercase();
        if key.is_empty() || own_keys.contains(&key) {
            continue;
        }
        by_email
            .entry(key)
            .and_modify(|s| {
                s.score = s.score.max(count);
            })
            .or_insert_with(|| Suggestion {
                name,
                email: email_trimmed.to_string(),
                from_contacts: false,
                from_directory: false,
                score: count,
                own: false,
                group: None,
            });
    }

    for (name, email) in own {
        let email_trimmed = email.trim();
        if email_trimmed.is_empty() || !email_trimmed.contains('@') {
            continue;
        }
        let key = email_trimmed.to_lowercase();
        by_email.entry(key).or_insert_with(|| Suggestion {
            name: if name.trim().is_empty() {
                email_trimmed.to_string()
            } else {
                name.clone()
            },
            email: email_trimmed.to_string(),
            from_contacts: false,
            from_directory: false,
            score: 0,
            own: true,
            group: None,
        });
    }

    let mut out: Vec<Suggestion> = by_email.into_values().collect();
    out.extend(group_suggestions(groups));
    out.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// Ranks matching suggestions for `typed`: own addresses last, prefix matches first,
/// then descending `score`, then ascending lowercased `name`.
pub fn rank(matches: &mut [Suggestion], typed: &str) {
    let q = typed.to_lowercase();
    matches.sort_by(|a, b| {
        let a_prefix =
            a.email.to_lowercase().starts_with(&q) || a.name.to_lowercase().starts_with(&q);
        let b_prefix =
            b.email.to_lowercase().starts_with(&q) || b.name.to_lowercase().starts_with(&q);
        a.own
            .cmp(&b.own)
            .then_with(|| b_prefix.cmp(&a_prefix))
            .then_with(|| b.score.cmp(&a.score))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

/// Merges directory matches into `known` (marking overlapping addresses with `from_directory = true`
/// and deduplicating directory results without re-filtering against `typed`), then calls [`rank`].
pub fn merge_found(
    mut known: Vec<Suggestion>,
    directory: &[Suggestion],
    typed: &str,
) -> Vec<Suggestion> {
    let dir_emails: HashSet<String> = directory
        .iter()
        .map(|s| s.email.to_lowercase())
        .filter(|e| !e.is_empty())
        .collect();

    let mut seen: HashSet<String> = HashSet::new();
    for s in &mut known {
        let key = s.email.to_lowercase();
        if !key.is_empty() {
            if dir_emails.contains(&key) {
                s.from_directory = true;
            }
            seen.insert(key);
        }
    }

    for s in directory {
        let key = s.email.to_lowercase();
        if !key.is_empty() && seen.insert(key) {
            known.push(s.clone());
        }
    }

    rank(&mut known, typed);
    known
}
