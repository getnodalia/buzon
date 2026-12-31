// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! AI assistant access policy and per-account capability grants (`[assistant]` in `privacy.toml`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::FolderKind;

/// Granular capability that can be granted to an external AI assistant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssistantCap {
    List,
    Read,
    SearchServer,
    Attachments,
    Draft,
    MarkRead,
    Star,
    Tag,
    Move,
    Trash,
    OpenConversation,
    OpenDrafts,
    OwnDrafts,
}

impl AssistantCap {
    /// All capabilities in canonical settings order.
    pub const ALL: [Self; 13] = [
        Self::List,
        Self::Read,
        Self::SearchServer,
        Self::Attachments,
        Self::Draft,
        Self::MarkRead,
        Self::Star,
        Self::Tag,
        Self::Move,
        Self::Trash,
        Self::OpenConversation,
        Self::OpenDrafts,
        Self::OwnDrafts,
    ];

    /// True when enabling `full` account access grants this capability automatically.
    pub fn in_full_access(self) -> bool {
        !matches!(
            self,
            Self::OpenConversation | Self::OpenDrafts | Self::OwnDrafts
        )
    }

    /// English description sent to AI assistants when explaining permissions.
    pub fn name(self) -> &'static str {
        match self {
            Self::List => "see message lists",
            Self::Read => "read message text",
            Self::SearchServer => "search on the mail server",
            Self::Attachments => "read attachments",
            Self::Draft => "prepare messages",
            Self::MarkRead => "mark mail read or unread",
            Self::Star => "add and remove stars",
            Self::Tag => "add and remove tags",
            Self::Move => "move and archive mail",
            Self::Trash => "move mail to Trash",
            Self::OpenConversation => "see the conversation open in Buzón",
            Self::OpenDrafts => "read and edit the open drafts agents prepared",
            Self::OwnDrafts => "read and edit the drafts the user is writing",
        }
    }
}

/// Per-account assistant permission switches and folder allow/deny overrides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountGrant {
    pub on: bool,
    pub full: bool,
    pub list: bool,
    pub read: bool,
    pub search_server: bool,
    pub attachments: bool,
    pub draft: bool,
    pub mark_read: bool,
    pub star: bool,
    pub tag: bool,
    pub move_mail: bool,
    pub trash: bool,
    pub open_conversation: bool,
    pub open_drafts: bool,
    pub own_drafts: bool,
    pub folders: BTreeMap<String, bool>,
}

impl Default for AccountGrant {
    fn default() -> Self {
        Self {
            on: false,
            full: false,
            list: true,
            read: true,
            search_server: true,
            attachments: false,
            draft: true,
            mark_read: false,
            star: false,
            tag: false,
            move_mail: false,
            trash: false,
            open_conversation: false,
            open_drafts: false,
            own_drafts: false,
            folders: BTreeMap::new(),
        }
    }
}

impl AccountGrant {
    /// Read the raw toggle value for `cap`.
    pub fn switch(&self, cap: AssistantCap) -> bool {
        match cap {
            AssistantCap::List => self.list,
            AssistantCap::Read => self.read,
            AssistantCap::SearchServer => self.search_server,
            AssistantCap::Attachments => self.attachments,
            AssistantCap::Draft => self.draft,
            AssistantCap::MarkRead => self.mark_read,
            AssistantCap::Star => self.star,
            AssistantCap::Tag => self.tag,
            AssistantCap::Move => self.move_mail,
            AssistantCap::Trash => self.trash,
            AssistantCap::OpenConversation => self.open_conversation,
            AssistantCap::OpenDrafts => self.open_drafts,
            AssistantCap::OwnDrafts => self.own_drafts,
        }
    }

    /// Set the raw toggle value for `cap`.
    pub fn set_switch(&mut self, cap: AssistantCap, value: bool) {
        match cap {
            AssistantCap::List => self.list = value,
            AssistantCap::Read => self.read = value,
            AssistantCap::SearchServer => self.search_server = value,
            AssistantCap::Attachments => self.attachments = value,
            AssistantCap::Draft => self.draft = value,
            AssistantCap::MarkRead => self.mark_read = value,
            AssistantCap::Star => self.star = value,
            AssistantCap::Tag => self.tag = value,
            AssistantCap::Move => self.move_mail = value,
            AssistantCap::Trash => self.trash = value,
            AssistantCap::OpenConversation => self.open_conversation = value,
            AssistantCap::OpenDrafts => self.open_drafts = value,
            AssistantCap::OwnDrafts => self.own_drafts = value,
        }
    }

    /// Reset all switches, full-access flag, and folder overrides while preserving `on`.
    pub fn reset(&mut self) {
        let on = self.on;
        *self = Self {
            on,
            ..Self::default()
        };
    }

    /// Evaluate whether `cap` is effectively permitted by this grant.
    pub fn allows(&self, cap: AssistantCap) -> bool {
        if !self.on {
            return false;
        }
        match cap {
            AssistantCap::OpenConversation => {
                self.open_conversation && (self.full || (self.list && self.read))
            }
            AssistantCap::OpenDrafts => self.open_drafts,
            AssistantCap::OwnDrafts => self.open_drafts && self.own_drafts,
            _ => {
                self.full
                    || (self.list
                        && self.switch(cap)
                        && (cap != AssistantCap::SearchServer || self.read))
            }
        }
    }

    /// True when the assistant may compose drafts on this account (does not require `list`).
    pub fn may_compose(&self) -> bool {
        self.on && (self.full || self.draft)
    }

    /// True when `kind` is open by default and covered automatically by `full` access.
    pub fn full_covers_kind(kind: FolderKind) -> bool {
        !matches!(kind, FolderKind::Junk | FolderKind::Trash)
    }

    /// True when the assistant may access folder `path` of role `kind`.
    pub fn folder_allowed_kind(&self, path: &str, kind: FolderKind) -> bool {
        let open_by_default = Self::full_covers_kind(kind);
        (self.full && open_by_default) || self.folders.get(path).copied().unwrap_or(open_by_default)
    }
}

/// Top-level AI assistant policy stored under `[assistant]` in `privacy.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantPolicy {
    pub enabled: bool,
    pub address_books: bool,
    pub mail_people: bool,
    pub accounts: BTreeMap<String, AccountGrant>,
}

impl AssistantPolicy {
    /// Look up the active grant for `address` (case-insensitive), returning `None` if off.
    pub fn grant(&self, address: &str) -> Option<&AccountGrant> {
        self.accounts.get(&address.to_lowercase()).filter(|g| g.on)
    }

    /// Get or insert the mutable grant record for `address` (lowercased).
    pub fn grant_mut(&mut self, address: &str) -> &mut AccountGrant {
        self.accounts.entry(address.to_lowercase()).or_default()
    }
}
