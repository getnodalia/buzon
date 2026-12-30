// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Customizable reader toolbar layout and persistence (`toolbar.toml`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{config_file, read_toml, save_plain_toml};

/// Maximum number of actions pinned on the left side of the reader toolbar.
pub const TOOLBAR_LEFT_MAX: usize = 7;

const TOOLBAR_REVISION: u32 = 1;

const KNOWN_BEFORE_SNOOZE: [&str; 12] = [
    "reply",
    "reply_all",
    "forward",
    "star",
    "archive",
    "delete",
    "spam",
    "read_unread",
    "tags",
    "move_to",
    "find",
    "print",
];

/// Action button that can be placed on the reader toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolbarItem {
    Reply,
    ReplyAll,
    Forward,
    Star,
    Archive,
    Snooze,
    Delete,
    Spam,
    ReadUnread,
    Tags,
    MoveTo,
    Find,
    Print,
}

impl ToolbarItem {
    /// All toolbar actions in canonical order.
    pub const ALL: [Self; 13] = [
        Self::Reply,
        Self::ReplyAll,
        Self::Forward,
        Self::Star,
        Self::Archive,
        Self::Snooze,
        Self::Delete,
        Self::Spam,
        Self::ReadUnread,
        Self::Tags,
        Self::MoveTo,
        Self::Find,
        Self::Print,
    ];

    /// Persistent key string for this action.
    pub fn key(self) -> &'static str {
        match self {
            Self::Reply => "reply",
            Self::ReplyAll => "reply_all",
            Self::Forward => "forward",
            Self::Star => "star",
            Self::Archive => "archive",
            Self::Snooze => "snooze",
            Self::Delete => "delete",
            Self::Spam => "spam",
            Self::ReadUnread => "read_unread",
            Self::Tags => "tags",
            Self::MoveTo => "move_to",
            Self::Find => "find",
            Self::Print => "print",
        }
    }

    /// Look up a toolbar action by its persistent key.
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "reply" => Some(Self::Reply),
            "reply_all" => Some(Self::ReplyAll),
            "forward" => Some(Self::Forward),
            "star" => Some(Self::Star),
            "archive" => Some(Self::Archive),
            "snooze" => Some(Self::Snooze),
            "delete" => Some(Self::Delete),
            "spam" => Some(Self::Spam),
            "read_unread" => Some(Self::ReadUnread),
            "tags" => Some(Self::Tags),
            "move_to" => Some(Self::MoveTo),
            "find" => Some(Self::Find),
            "print" => Some(Self::Print),
            _ => None,
        }
    }

    /// Untranslated English display name (localized by callers via `i18n`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Reply => "Reply",
            Self::ReplyAll => "Reply All",
            Self::Forward => "Forward",
            Self::Star => "Star",
            Self::Archive => "Archive",
            Self::Snooze => "Snooze",
            Self::Delete => "Delete",
            Self::Spam => "Spam",
            Self::ReadUnread => "Read/Unread",
            Self::Tags => "Tags",
            Self::MoveTo => "Move To",
            Self::Find => "Find",
            Self::Print => "Print",
        }
    }

    /// Symbolic icon name for this action.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Reply => "mail-reply-sender-symbolic",
            Self::ReplyAll => "mail-reply-all-symbolic",
            Self::Forward => "mail-forward-symbolic",
            Self::Star => "buzon-non-starred-symbolic",
            Self::Archive => "mail-archive-symbolic",
            Self::Snooze => "alarm-symbolic",
            Self::Delete => "user-trash-symbolic",
            Self::Spam => "mail-mark-junk-symbolic",
            Self::ReadUnread => "mail-unread-symbolic",
            Self::Tags => "tag-outline-symbolic",
            Self::MoveTo => "folder-symbolic",
            Self::Find => "loupe-with-arrow-symbolic",
            Self::Print => "printer-symbolic",
        }
    }
}

/// Which side of the reader toolbar an item sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarSide {
    Left,
    Right,
}

/// Left and right action lists for the reader toolbar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderToolbar {
    pub left: Vec<ToolbarItem>,
    pub right: Vec<ToolbarItem>,
}

impl Default for ReaderToolbar {
    fn default() -> Self {
        Self {
            left: vec![
                ToolbarItem::Reply,
                ToolbarItem::ReplyAll,
                ToolbarItem::Forward,
                ToolbarItem::Star,
                ToolbarItem::Archive,
                ToolbarItem::Spam,
                ToolbarItem::Delete,
            ],
            right: vec![
                ToolbarItem::Snooze,
                ToolbarItem::Tags,
                ToolbarItem::ReadUnread,
                ToolbarItem::MoveTo,
                ToolbarItem::Find,
                ToolbarItem::Print,
            ],
        }
    }
}

impl ReaderToolbar {
    /// Side on which `item` currently appears, or `None` if hidden.
    pub fn side(&self, item: ToolbarItem) -> Option<ToolbarSide> {
        if self.left.contains(&item) {
            Some(ToolbarSide::Left)
        } else if self.right.contains(&item) {
            Some(ToolbarSide::Right)
        } else {
            None
        }
    }

    /// Actions in [`ToolbarItem::ALL`] that are currently hidden.
    pub fn hidden(&self) -> Vec<ToolbarItem> {
        ToolbarItem::ALL
            .into_iter()
            .filter(|&item| self.side(item).is_none())
            .collect()
    }

    /// True when `item` can be placed on `side` without exceeding [`TOOLBAR_LEFT_MAX`].
    pub fn has_room(&self, side: Option<ToolbarSide>, item: ToolbarItem) -> bool {
        match side {
            Some(ToolbarSide::Left) => {
                self.left.contains(&item) || self.left.len() < TOOLBAR_LEFT_MAX
            }
            Some(ToolbarSide::Right) | None => true,
        }
    }

    /// Move `item` to `side` at `index` (clamped), or hide it when `side` is `None`.
    pub fn place(&mut self, item: ToolbarItem, side: Option<ToolbarSide>, index: usize) {
        if !self.has_room(side, item) {
            return;
        }
        self.left.retain(|&x| x != item);
        self.right.retain(|&x| x != item);
        if let Some(target_side) = side {
            let list = match target_side {
                ToolbarSide::Left => &mut self.left,
                ToolbarSide::Right => &mut self.right,
            };
            let pos = index.min(list.len());
            list.insert(pos, item);
        }
    }
}

/// On-disk TOML representation of `toolbar.toml`.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ToolbarFile {
    #[serde(default)]
    pub left: Vec<String>,
    #[serde(default)]
    pub right: Vec<String>,
    #[serde(default)]
    pub known: Vec<String>,
    #[serde(default)]
    pub revision: u32,
}

impl ToolbarFile {
    /// Build a [`ToolbarFile`] snapshot from `layout`.
    pub fn of(layout: &ReaderToolbar) -> Self {
        Self {
            left: layout.left.iter().map(|i| i.key().to_owned()).collect(),
            right: layout.right.iter().map(|i| i.key().to_owned()).collect(),
            known: ToolbarItem::ALL
                .iter()
                .map(|i| i.key().to_owned())
                .collect(),
            revision: TOOLBAR_REVISION,
        }
    }

    /// Resolve a saved [`ToolbarFile`] into a deduplicated, migrated [`ReaderToolbar`].
    pub fn layout(&self) -> ReaderToolbar {
        let mut left = Vec::new();
        let mut right = Vec::new();
        for key in &self.left {
            if let Some(item) = ToolbarItem::from_key(key) {
                if !left.contains(&item) && left.len() < TOOLBAR_LEFT_MAX {
                    left.push(item);
                }
            }
        }
        for key in &self.right {
            if let Some(item) = ToolbarItem::from_key(key) {
                if !left.contains(&item) && !right.contains(&item) {
                    right.push(item);
                }
            }
        }

        let mut layout = ReaderToolbar { left, right };
        let defaults = ReaderToolbar::default();
        let known: Vec<&str> = if self.known.is_empty() {
            KNOWN_BEFORE_SNOOZE.to_vec()
        } else {
            self.known.iter().map(String::as_str).collect()
        };

        for item in ToolbarItem::ALL {
            if !known.contains(&item.key()) && layout.side(item).is_none() {
                if let Some(idx) = defaults.left.iter().position(|&x| x == item) {
                    layout.place(item, Some(ToolbarSide::Left), idx);
                } else if let Some(idx) = defaults.right.iter().position(|&x| x == item) {
                    layout.place(item, Some(ToolbarSide::Right), idx);
                }
            }
        }

        if self.revision < 1
            && layout.left
                == [
                    ToolbarItem::Reply,
                    ToolbarItem::ReplyAll,
                    ToolbarItem::Forward,
                    ToolbarItem::Star,
                    ToolbarItem::Archive,
                    ToolbarItem::Delete,
                ]
            && layout.side(ToolbarItem::Spam) == Some(ToolbarSide::Right)
        {
            layout.place(ToolbarItem::Spam, Some(ToolbarSide::Left), 5);
        }

        layout
    }
}

fn toolbar_path() -> Option<PathBuf> {
    config_file("toolbar.toml")
}

/// Load the reader toolbar layout from `toolbar.toml`, falling back to defaults.
pub fn load_reader_toolbar() -> ReaderToolbar {
    read_toml::<ToolbarFile>(toolbar_path())
        .map(|file| file.layout())
        .unwrap_or_default()
}

/// Save the reader toolbar layout to `toolbar.toml`.
pub fn save_reader_toolbar(layout: &ReaderToolbar) {
    save_plain_toml(toolbar_path(), &ToolbarFile::of(layout));
}
