// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Saved-search smart folders, prefilter extraction, and persistence (`smart_folders.toml`).

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::filters::{FilterCondition, FilterField, FilterInput, FilterMatch};
use crate::{config_file, is_false, save_private_toml, FolderKind};

fn contains_match() -> FilterMatch {
    FilterMatch::Contains
}

/// Mailbox role scope for a [`SmartFolder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmartFolderKind {
    Inbox,
    Sent,
    Drafts,
    Archive,
    Junk,
    Trash,
}

impl SmartFolderKind {
    /// All selectable folder scopes in canonical UI order.
    pub const ALL: [Self; 6] = [
        Self::Inbox,
        Self::Sent,
        Self::Drafts,
        Self::Archive,
        Self::Junk,
        Self::Trash,
    ];

    /// Map to [`FolderKind`].
    pub fn folder_kind(self) -> FolderKind {
        match self {
            Self::Inbox => FolderKind::Inbox,
            Self::Sent => FolderKind::Sent,
            Self::Drafts => FolderKind::Drafts,
            Self::Archive => FolderKind::Archive,
            Self::Junk => FolderKind::Junk,
            Self::Trash => FolderKind::Trash,
        }
    }
}

/// Field or flag tested by a [`SmartCondition`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmartField {
    FromAddress,
    FromName,
    Subject,
    Recipients,
    ReplyTo,
    Body,
    FromInContacts,
    FromNotInContacts,
    Starred,
    NotStarred,
    Unread,
    Read,
    Attachment,
    Tagged,
}

impl SmartField {
    /// All fields in editor display order (state fields first).
    pub const ALL: [Self; 14] = [
        Self::Starred,
        Self::NotStarred,
        Self::Unread,
        Self::Read,
        Self::Attachment,
        Self::Tagged,
        Self::FromAddress,
        Self::FromName,
        Self::Subject,
        Self::Recipients,
        Self::ReplyTo,
        Self::Body,
        Self::FromInContacts,
        Self::FromNotInContacts,
    ];

    /// Corresponding [`FilterField`] for text/contact fields, or `None` for state/tag checks.
    pub fn filter_field(self) -> Option<FilterField> {
        match self {
            Self::FromAddress => Some(FilterField::FromAddress),
            Self::FromName => Some(FilterField::FromName),
            Self::Subject => Some(FilterField::Subject),
            Self::Recipients => Some(FilterField::Recipients),
            Self::ReplyTo => Some(FilterField::ReplyTo),
            Self::Body => Some(FilterField::Body),
            Self::FromInContacts => Some(FilterField::FromInContacts),
            Self::FromNotInContacts => Some(FilterField::FromNotInContacts),
            Self::Starred
            | Self::NotStarred
            | Self::Unread
            | Self::Read
            | Self::Attachment
            | Self::Tagged => None,
        }
    }

    /// True when this field expects a text needle input.
    pub fn takes_text(self) -> bool {
        self.filter_field().is_some_and(|f| !f.is_contact_check())
    }
}

/// Single condition inside a [`SmartFolder`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartCondition {
    pub field: SmartField,
    #[serde(default = "contains_match")]
    pub matcher: FilterMatch,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
}

/// Persisted smart folder definition (`[[folders]]` in `smart_folders.toml`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartFolder {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub account_email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<SmartFolderKind>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub any: bool,
    #[serde(default)]
    pub conditions: Vec<SmartCondition>,
}

/// Top-level `smart_folders.toml` document.
#[derive(Default, Serialize, Deserialize)]
pub struct SmartFoldersFile {
    #[serde(default)]
    pub folders: Vec<SmartFolder>,
}

/// Message attributes evaluated against a [`SmartFolder`].
pub struct SmartInput<'a> {
    pub text: FilterInput<'a>,
    pub starred: bool,
    pub unread: bool,
    pub attachment: bool,
    pub keywords: &'a [String],
    pub tags: &'a [String],
}

/// SQL/cache-level flag prefilter derived from an `all`-mode [`SmartFolder`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SmartPrefilter {
    pub starred: Option<bool>,
    pub unread: Option<bool>,
    pub attachment: Option<bool>,
}

impl SmartCondition {
    /// True when this condition matches `input`.
    pub fn matches(&self, input: &SmartInput<'_>) -> bool {
        match self.field {
            SmartField::Starred => input.starred,
            SmartField::NotStarred => !input.starred,
            SmartField::Unread => input.unread,
            SmartField::Read => !input.unread,
            SmartField::Attachment => input.attachment,
            SmartField::Tagged => {
                if self.value.is_empty() {
                    input
                        .keywords
                        .iter()
                        .any(|k| input.tags.contains(&k.to_lowercase()))
                } else {
                    input
                        .keywords
                        .iter()
                        .any(|k| k.eq_ignore_ascii_case(&self.value))
                }
            }
            other => other.filter_field().is_some_and(|field| {
                FilterCondition {
                    field,
                    matcher: self.matcher,
                    value: self.value.clone(),
                }
                .matches(&input.text)
            }),
        }
    }
}

impl SmartFolder {
    /// True when `input` matches this smart folder (empty conditions match everything).
    pub fn matches(&self, input: &SmartInput<'_>) -> bool {
        if self.conditions.is_empty() {
            return true;
        }
        if self.any {
            self.conditions.iter().any(|c| c.matches(input))
        } else {
            self.conditions.iter().all(|c| c.matches(input))
        }
    }

    /// Derive cache prefilter flags for conjunctive (`any == false`) smart folders.
    pub fn prefilter(&self) -> SmartPrefilter {
        if self.any {
            return SmartPrefilter::default();
        }
        let mut pre = SmartPrefilter::default();
        for cond in &self.conditions {
            match cond.field {
                SmartField::Starred => pre.starred = Some(true),
                SmartField::NotStarred => pre.starred = Some(false),
                SmartField::Unread => pre.unread = Some(true),
                SmartField::Read => pre.unread = Some(false),
                SmartField::Attachment => pre.attachment = Some(true),
                _ => {}
            }
        }
        pre
    }

    /// True when any condition tests address-book contact membership.
    pub fn needs_contacts(&self) -> bool {
        self.conditions.iter().any(|c| {
            matches!(
                c.field,
                SmartField::FromInContacts | SmartField::FromNotInContacts
            )
        })
    }
}

/// Generate a 12-character RFC 3986 unreserved random identifier for a new smart folder.
pub fn new_smart_folder_id() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
    const LIMIT: u8 = (256usize / ALPHABET.len() * ALPHABET.len()) as u8;
    let mut out = String::with_capacity(12);
    let mut buf = [0u8; 32];
    while out.len() < 12 {
        if getrandom::fill(&mut buf).is_err() {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            return format!("{nanos:x}");
        }
        for &byte in &buf {
            if byte < LIMIT {
                out.push(ALPHABET[usize::from(byte) % ALPHABET.len()] as char);
                if out.len() == 12 {
                    break;
                }
            }
        }
    }
    out
}

fn smart_folders_path() -> Option<PathBuf> {
    config_file("smart_folders.toml")
}

/// Load smart folders from `smart_folders.toml` (logging parse failures).
pub fn load_smart_folders() -> Vec<SmartFolder> {
    let Some(path) = smart_folders_path() else {
        return Vec::new();
    };
    let Ok(text) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    match toml::from_str::<SmartFoldersFile>(&text) {
        Ok(file) => file.folders,
        Err(err) => {
            tracing::warn!("could not read smart folders: {err}");
            Vec::new()
        }
    }
}

/// Save smart folders to `smart_folders.toml` with private permissions.
pub fn save_smart_folders(folders: &[SmartFolder]) {
    save_private_toml(
        smart_folders_path(),
        &SmartFoldersFile {
            folders: folders.to_vec(),
        },
        "smart folders",
        false,
    );
}
