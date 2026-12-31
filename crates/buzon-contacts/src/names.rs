// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Thread-local saved contact display-name cache and generation tracking.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

use crate::Contact;

struct SavedNamesState {
    names: HashMap<String, String>,
    generation: u64,
}

thread_local! {
    static SAVED_NAMES: RefCell<SavedNamesState> = RefCell::new(SavedNamesState {
        names: HashMap::new(),
        generation: 0,
    });
}

/// Builds a lowercased-email → display-name map from saved contacts, skipping entries whose
/// name is empty or repeats the email address.
pub fn build_saved_names(contacts: impl IntoIterator<Item = Contact>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for contact in contacts {
        let email = contact.email.trim();
        let name = contact.name.trim();
        if email.is_empty() || name.is_empty() || name.eq_ignore_ascii_case(email) {
            continue;
        }
        map.insert(email.to_lowercase(), name.to_string());
    }
    map
}

/// Replaces the thread-local saved-names map if changed, bumping the generation counter.
/// Returns `true` iff the map changed.
pub fn set_contact_names(names: HashMap<String, String>) -> bool {
    SAVED_NAMES.with(|cell| {
        let mut state = cell.borrow_mut();
        if state.names == names {
            return false;
        }
        state.names = names;
        state.generation = state.generation.wrapping_add(1);
        true
    })
}

/// Returns the current thread-local saved-names generation counter.
pub fn contact_names_generation() -> u64 {
    SAVED_NAMES.with(|cell| cell.borrow().generation)
}

/// Looks up the saved display name for `addr` (case-insensitive).
pub fn contact_name(addr: &str) -> Option<String> {
    let trimmed = addr.trim();
    if trimmed.is_empty() {
        return None;
    }
    SAVED_NAMES.with(|cell| {
        let state = cell.borrow();
        if state.names.is_empty() {
            return None;
        }
        state.names.get(&trimmed.to_lowercase()).cloned()
    })
}

/// Returns the saved display name for `addr` if one exists, otherwise `name`.
pub fn shown_name<'a>(name: &'a str, addr: &str) -> Cow<'a, str> {
    match contact_name(addr) {
        Some(saved) => Cow::Owned(saved),
        None => Cow::Borrowed(name),
    }
}

/// Returns `shown_name(name, addr)`, falling back to `addr` when the result is blank.
pub fn shown_name_or_addr<'a>(name: &'a str, addr: &'a str) -> Cow<'a, str> {
    let shown = shown_name(name, addr);
    if shown.trim().is_empty() {
        Cow::Borrowed(addr)
    } else {
        shown
    }
}
