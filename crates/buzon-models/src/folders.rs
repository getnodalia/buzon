// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Folder models, mailbox quotas, role assignment, and special-folder classification.

use std::collections::BTreeMap;

pub use buzon_config::FolderKind;

/// Keyword discovered on the server during tag import.
#[derive(Debug, Clone)]
pub struct KeywordFinding {
    pub keyword: String,
    pub name: Option<String>,
    pub color: Option<String>,
    pub count: usize,
    pub folders: Vec<String>,
}

/// Account storage quota in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MailboxQuota {
    pub used: u64,
    pub limit: u64,
}

impl MailboxQuota {
    /// Used fraction in `0.0..=1.0`, or `0.0` when `limit` is zero.
    pub fn fraction(&self) -> f64 {
        if self.limit == 0 {
            return 0.0;
        }
        (self.used as f64 / self.limit as f64).clamp(0.0, 1.0)
    }

    /// Remaining storage in bytes.
    pub fn free_bytes(&self) -> u64 {
        self.limit.saturating_sub(self.used)
    }

    /// Rounded percentage of free space (`0..=100`).
    pub fn free_percent(&self) -> u32 {
        ((1.0 - self.fraction()) * 100.0).round() as u32
    }
}

/// Mailbox folder entry belonging to an account.
#[derive(Debug, Clone)]
pub struct Folder {
    pub id: u32,
    pub account_id: u32,
    pub name: String,
    pub path: String,
    pub kind: FolderKind,
    pub unread: u32,
    pub childless: bool,
}

fn special_folder_aliases(kind: FolderKind) -> Option<(&'static str, &'static [&'static str])> {
    match kind {
        FolderKind::Inbox => Some(("Inbox", &["inbox"])),
        FolderKind::Sent => Some((
            "Sent",
            &["sent", "sent items", "sent mail", "sent messages"],
        )),
        FolderKind::Drafts => Some(("Drafts", &["drafts", "draft"])),
        FolderKind::Templates => Some(("Templates", &["templates", "template"])),
        FolderKind::Snoozed => Some(("Snoozed", &["snoozed"])),
        FolderKind::Trash => Some((
            "Trash",
            &["trash", "deleted items", "deleted messages", "bin"],
        )),
        FolderKind::Junk => Some((
            "Junk",
            &[
                "junk",
                "junk mail",
                "junk e-mail",
                "junk email",
                "spam",
                "bulk mail",
            ],
        )),
        FolderKind::Archive => Some(("Archive", &["archive", "archives"])),
        FolderKind::Starred => Some(("Starred", &["starred"])),
        FolderKind::Custom => None,
    }
}

/// Translates English server names for special folders using `translate`, leaving English sessions
/// with the server's original name whenever `translate(label) == label`.
pub fn localize_special_folder_names_with(
    folders: &mut [Folder],
    translate: impl Fn(&str) -> String,
) {
    for folder in folders {
        let Some((english_label, aliases)) = special_folder_aliases(folder.kind) else {
            continue;
        };
        if aliases
            .iter()
            .any(|alias| folder.name.eq_ignore_ascii_case(alias))
        {
            let translated = translate(english_label);
            if translated != english_label {
                folder.name = translated;
            }
        }
    }
}

/// True when `path` is hidden directly or sits beneath a hidden folder under `delimiter`.
pub fn folder_is_hidden(path: &str, delimiter: Option<&str>, hidden: &[String]) -> bool {
    let sep = delimiter.filter(|d| !d.is_empty());
    hidden.iter().any(|entry| {
        if entry == path {
            return true;
        }
        match sep {
            Some(d) => path
                .strip_prefix(entry.as_str())
                .is_some_and(|rest| rest.starts_with(d)),
            None => false,
        }
    })
}

const EXCHANGE_MARKERS: [&str; 4] = ["calendar", "contacts", "tasks", "journal"];
const EXCHANGE_NON_MAIL: [&str; 9] = [
    "calendar",
    "contacts",
    "tasks",
    "journal",
    "notes",
    "outbox",
    "sync issues",
    "conversation history",
    "scheduled",
];

/// Returns top-level custom Exchange/Outlook non-mail folders when at least two marker folders
/// (`calendar`, `contacts`, `tasks`, `journal`) appear at the account root.
pub fn exchange_non_mail_folders(folders: &[Folder]) -> Vec<String> {
    let top_level: Vec<(&Folder, String)> = folders
        .iter()
        .filter(|f| !f.path.contains('/') && !f.path.contains('\\'))
        .map(|f| (f, f.name.trim().to_lowercase()))
        .collect();

    let markers = top_level
        .iter()
        .filter(|(_, norm)| EXCHANGE_MARKERS.contains(&norm.as_str()))
        .count();
    if markers < 2 {
        return Vec::new();
    }

    top_level
        .into_iter()
        .filter(|(f, norm)| {
            f.kind == FolderKind::Custom && EXCHANGE_NON_MAIL.contains(&norm.as_str())
        })
        .map(|(f, _)| f.path.clone())
        .collect()
}

/// True when a folder name denotes Templates (`"templates"` or `"template"`).
pub fn is_templates_name(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    lower == "templates" || lower == "template"
}

/// True when a folder name denotes Snoozed (`"snoozed"`).
pub fn is_snoozed_name(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case("snoozed")
}

/// Applies user-configured folder role overrides without disturbing `Inbox`, slice order, or IDs.
pub fn assign_folder_roles(roles: &BTreeMap<String, String>, folders: &mut [Folder]) {
    for (role_key, target_path) in roles {
        let kind = match role_key.as_str() {
            "sent" => FolderKind::Sent,
            "drafts" => FolderKind::Drafts,
            "templates" => FolderKind::Templates,
            "snoozed" => FolderKind::Snoozed,
            "trash" => FolderKind::Trash,
            "junk" => FolderKind::Junk,
            "archive" => FolderKind::Archive,
            _ => continue,
        };
        let Some(target_idx) = folders.iter().position(|f| f.path == *target_path) else {
            continue;
        };
        if folders[target_idx].kind == FolderKind::Inbox {
            continue;
        }
        for folder in folders.iter_mut() {
            if folder.kind == kind {
                folder.kind = FolderKind::Custom;
            }
        }
        folders[target_idx].kind = kind;
    }
}
