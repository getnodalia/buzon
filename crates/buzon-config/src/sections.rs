// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Sidebar unified sections, unread badge chips, rail folding, and folder sort settings.

use serde::{Deserialize, Serialize};

use crate::privacy::load_privacy;
use crate::{default_on, FolderKind};

/// Which unified mailbox kinds appear in the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnifiedKinds {
    #[serde(default = "default_on")]
    pub starred: bool,
    #[serde(default = "default_on")]
    pub sent: bool,
    #[serde(default = "default_on")]
    pub drafts: bool,
    #[serde(default = "default_on")]
    pub archive: bool,
    #[serde(default)]
    pub junk: bool,
    #[serde(default)]
    pub trash: bool,
    #[serde(default = "default_on")]
    pub snoozed: bool,
}

impl Default for UnifiedKinds {
    fn default() -> Self {
        Self {
            starred: true,
            sent: true,
            drafts: true,
            archive: true,
            junk: false,
            trash: false,
            snoozed: true,
        }
    }
}

impl UnifiedKinds {
    /// All unified kinds disabled.
    pub const NONE: Self = Self {
        starred: false,
        sent: false,
        drafts: false,
        archive: false,
        junk: false,
        trash: false,
        snoozed: false,
    };

    /// True when `kind` is enabled in this unified set.
    pub fn has_kind(self, kind: FolderKind) -> bool {
        match kind {
            FolderKind::Starred => self.starred,
            FolderKind::Sent => self.sent,
            FolderKind::Drafts => self.drafts,
            FolderKind::Archive => self.archive,
            FolderKind::Junk => self.junk,
            FolderKind::Trash => self.trash,
            FolderKind::Snoozed => self.snoozed,
            _ => false,
        }
    }

    /// Enabled unified folder kinds in canonical sidebar order.
    pub fn listed_kinds(self) -> Vec<FolderKind> {
        [
            FolderKind::Starred,
            FolderKind::Sent,
            FolderKind::Drafts,
            FolderKind::Archive,
            FolderKind::Junk,
            FolderKind::Trash,
            FolderKind::Snoozed,
        ]
        .into_iter()
        .filter(|&k| self.has_kind(k))
        .collect()
    }
}

/// Which unified mailbox rows show unread count chips.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnifiedChips {
    #[serde(default = "default_on")]
    pub all_inboxes: bool,
    #[serde(default = "default_on")]
    pub starred: bool,
    #[serde(default = "default_on")]
    pub drafts: bool,
    #[serde(default = "default_on")]
    pub archive: bool,
    #[serde(default = "default_on")]
    pub junk: bool,
    #[serde(default = "default_on")]
    pub trash: bool,
    #[serde(default = "default_on")]
    pub snoozed: bool,
}

impl Default for UnifiedChips {
    fn default() -> Self {
        Self {
            all_inboxes: true,
            starred: true,
            drafts: true,
            archive: true,
            junk: true,
            trash: true,
            snoozed: true,
        }
    }
}

impl UnifiedChips {
    /// True when `kind` displays an unread chip (`Sent` never does).
    pub fn has_kind(self, kind: FolderKind) -> bool {
        match kind {
            FolderKind::Inbox => self.all_inboxes,
            FolderKind::Starred => self.starred,
            FolderKind::Drafts => self.drafts,
            FolderKind::Archive => self.archive,
            FolderKind::Junk => self.junk,
            FolderKind::Trash => self.trash,
            FolderKind::Snoozed => self.snoozed,
            _ => false,
        }
    }
}

/// Load unified chip preferences, combining `unified_chips.all_inboxes` with legacy `unified_chip`.
pub fn load_unified_chips() -> UnifiedChips {
    let p = load_privacy();
    let mut chips = p.unified_chips;
    chips.all_inboxes = chips.all_inboxes && p.unified_chip;
    chips
}

/// Where an auxiliary sidebar section is placed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionPlacement {
    #[default]
    AllInboxes,
    AboveAccounts,
    BelowAccounts,
    Footer,
    Off,
}

impl SectionPlacement {
    /// True when shown in the main sidebar list (above or below accounts).
    pub fn shown(self) -> bool {
        matches!(self, Self::AboveAccounts | Self::BelowAccounts)
    }
}

/// Visual presentation style of sidebar sections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionStyle {
    #[default]
    Unified,
    #[serde(alias = "headings")]
    Tree,
}

/// Initial view opened on launch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartView {
    #[default]
    AllInboxes,
    AccountInbox,
    LastFolder,
}

/// Folder ordering inside an account tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderSort {
    #[default]
    Custom,
    NameAsc,
    NameDesc,
    Path,
}

impl FolderSort {
    /// All choices in settings display order.
    pub const ALL: [Self; 4] = [Self::Custom, Self::NameAsc, Self::NameDesc, Self::Path];

    /// Zero-based index inside [`Self::ALL`].
    pub fn index(self) -> u32 {
        Self::ALL.iter().position(|&v| v == self).unwrap_or(0) as u32
    }
}

/// Which sidebar groups collapse into compact rail icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailFold {
    #[serde(default = "default_on")]
    pub enabled: bool,
    #[serde(default = "default_on")]
    pub accounts: bool,
    #[serde(default = "default_on")]
    pub all_inboxes: bool,
    #[serde(default = "default_on")]
    pub starred: bool,
    #[serde(default = "default_on")]
    pub sent: bool,
    #[serde(default = "default_on")]
    pub drafts: bool,
    #[serde(default = "default_on")]
    pub archive: bool,
    #[serde(default = "default_on")]
    pub junk: bool,
    #[serde(default = "default_on")]
    pub trash: bool,
    #[serde(default = "default_on")]
    pub snoozed: bool,
    #[serde(default = "default_on")]
    pub filtered: bool,
    #[serde(default = "default_on")]
    pub tags: bool,
}

impl Default for RailFold {
    fn default() -> Self {
        Self {
            enabled: true,
            accounts: true,
            all_inboxes: true,
            starred: true,
            sent: true,
            drafts: true,
            archive: true,
            junk: true,
            trash: true,
            snoozed: true,
            filtered: true,
            tags: true,
        }
    }
}

impl RailFold {
    /// True when account trees fold in rail mode.
    pub fn folds_accounts(self) -> bool {
        self.enabled && self.accounts
    }

    /// True when the filtered-mail section folds in rail mode.
    pub fn folds_filtered(self) -> bool {
        self.enabled && self.filtered
    }

    /// True when the tags section folds in rail mode.
    pub fn folds_tags(self) -> bool {
        self.enabled && self.tags
    }

    /// True when unified `kind` folds in rail mode.
    pub fn folds_folder_kind(self, kind: FolderKind) -> bool {
        self.enabled
            && match kind {
                FolderKind::Inbox => self.all_inboxes,
                FolderKind::Starred => self.starred,
                FolderKind::Sent => self.sent,
                FolderKind::Drafts => self.drafts,
                FolderKind::Archive => self.archive,
                FolderKind::Junk => self.junk,
                FolderKind::Trash => self.trash,
                FolderKind::Snoozed => self.snoozed,
                _ => false,
            }
    }
}
