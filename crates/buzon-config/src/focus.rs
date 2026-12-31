// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Focus Mode layout and decluttering preferences (`focus.toml`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::look::ListLayout;
use crate::sections::{RailFold, SectionPlacement, UnifiedChips, UnifiedKinds};
use crate::{config_file, default_on, read_toml, save_plain_toml};

/// Persisted Focus Mode configuration (`focus.toml`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusMode {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub start_focused: bool,
    #[serde(default = "default_on")]
    pub reader_toolbar: bool,
    #[serde(default = "default_on")]
    pub list_header: bool,
    #[serde(default = "default_on")]
    pub hide_accounts: bool,
    #[serde(default = "default_on")]
    pub fold_unified: bool,
    #[serde(default = "default_on")]
    pub hide_avatars: bool,
    pub preview_lines: Option<u32>,
    #[serde(default = "default_on", skip_serializing)]
    pub one_preview_line: bool,
    #[serde(default = "default_on", skip_serializing)]
    pub hide_preview: bool,
    #[serde(default)]
    pub hide_subject: bool,
    #[serde(default)]
    pub column_headings: bool,
    #[serde(default)]
    pub hide_stars: bool,
    #[serde(default)]
    pub hide_attachment_icons: bool,
    #[serde(default = "default_on")]
    pub rail_sidebar: bool,
    #[serde(default = "default_on")]
    pub reader_view: bool,
    #[serde(default = "default_on")]
    pub rail_dots: bool,
    #[serde(default)]
    pub hover_expand: bool,
    #[serde(default = "default_on")]
    pub fold_accounts: bool,
    #[serde(default)]
    pub click_folds: bool,
    #[serde(default = "default_on")]
    pub unread_counts: bool,
    #[serde(default = "default_on")]
    pub show_favorites: bool,
    #[serde(default = "default_on")]
    pub show_filters: bool,
    #[serde(default = "default_on")]
    pub show_tags: bool,
    #[serde(default = "default_on")]
    pub show_contacts: bool,
    #[serde(default = "default_on")]
    pub show_attachments: bool,
    #[serde(default = "default_on")]
    pub show_inboxes: bool,
    #[serde(default)]
    pub tags_below: bool,
    #[serde(default)]
    pub layout: ListLayout,
    #[serde(default)]
    pub unified: UnifiedKinds,
}

impl Default for FocusMode {
    fn default() -> Self {
        Self {
            enabled: false,
            start_focused: false,
            reader_toolbar: true,
            list_header: true,
            hide_accounts: true,
            fold_unified: true,
            hide_avatars: true,
            preview_lines: None,
            one_preview_line: true,
            hide_preview: true,
            hide_subject: true,
            column_headings: false,
            hide_stars: true,
            hide_attachment_icons: true,
            rail_sidebar: true,
            reader_view: true,
            rail_dots: true,
            hover_expand: false,
            fold_accounts: true,
            click_folds: false,
            unread_counts: true,
            show_favorites: true,
            show_filters: true,
            show_tags: true,
            show_contacts: true,
            show_attachments: true,
            show_inboxes: true,
            tags_below: false,
            layout: ListLayout::Automatic,
            unified: UnifiedKinds::default(),
        }
    }
}

/// Individual boolean toggle inside [`FocusMode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusPart {
    Enabled,
    StartFocused,
    ReaderToolbar,
    ListHeader,
    HideAccounts,
    FoldUnified,
    HideAvatars,
    HideSubject,
    ColumnHeadings,
    HideStars,
    HideAttachmentIcons,
    RailSidebar,
    ReaderView,
    RailDots,
    HoverExpand,
    FoldAccounts,
    ClickFolds,
    UnreadCounts,
    ShowFavorites,
    ShowFilters,
    ShowTags,
    ShowContacts,
    ShowAttachments,
    ShowInboxes,
    TagsBelow,
    Starred,
    Sent,
    Drafts,
    Archive,
    Junk,
    Trash,
    Snoozed,
}

impl FocusMode {
    /// Read the toggle value of `part`.
    pub fn get(&self, part: FocusPart) -> bool {
        match part {
            FocusPart::Enabled => self.enabled,
            FocusPart::StartFocused => self.start_focused,
            FocusPart::ReaderToolbar => self.reader_toolbar,
            FocusPart::ListHeader => self.list_header,
            FocusPart::HideAccounts => self.hide_accounts,
            FocusPart::FoldUnified => self.fold_unified,
            FocusPart::HideAvatars => self.hide_avatars,
            FocusPart::HideSubject => self.hide_subject,
            FocusPart::ColumnHeadings => self.column_headings,
            FocusPart::HideStars => self.hide_stars,
            FocusPart::HideAttachmentIcons => self.hide_attachment_icons,
            FocusPart::RailSidebar => self.rail_sidebar,
            FocusPart::ReaderView => self.reader_view,
            FocusPart::RailDots => self.rail_dots,
            FocusPart::HoverExpand => self.hover_expand,
            FocusPart::FoldAccounts => self.fold_accounts,
            FocusPart::ClickFolds => self.click_folds,
            FocusPart::UnreadCounts => self.unread_counts,
            FocusPart::ShowFavorites => self.show_favorites,
            FocusPart::ShowFilters => self.show_filters,
            FocusPart::ShowTags => self.show_tags,
            FocusPart::ShowContacts => self.show_contacts,
            FocusPart::ShowAttachments => self.show_attachments,
            FocusPart::ShowInboxes => self.show_inboxes,
            FocusPart::TagsBelow => self.tags_below,
            FocusPart::Starred => self.unified.starred,
            FocusPart::Sent => self.unified.sent,
            FocusPart::Drafts => self.unified.drafts,
            FocusPart::Archive => self.unified.archive,
            FocusPart::Junk => self.unified.junk,
            FocusPart::Trash => self.unified.trash,
            FocusPart::Snoozed => self.unified.snoozed,
        }
    }

    /// Update the toggle value of `part`.
    pub fn set(&mut self, part: FocusPart, on: bool) {
        match part {
            FocusPart::Enabled => self.enabled = on,
            FocusPart::StartFocused => self.start_focused = on,
            FocusPart::ReaderToolbar => self.reader_toolbar = on,
            FocusPart::ListHeader => self.list_header = on,
            FocusPart::HideAccounts => self.hide_accounts = on,
            FocusPart::FoldUnified => self.fold_unified = on,
            FocusPart::HideAvatars => self.hide_avatars = on,
            FocusPart::HideSubject => self.hide_subject = on,
            FocusPart::ColumnHeadings => self.column_headings = on,
            FocusPart::HideStars => self.hide_stars = on,
            FocusPart::HideAttachmentIcons => self.hide_attachment_icons = on,
            FocusPart::RailSidebar => self.rail_sidebar = on,
            FocusPart::ReaderView => self.reader_view = on,
            FocusPart::RailDots => self.rail_dots = on,
            FocusPart::HoverExpand => self.hover_expand = on,
            FocusPart::FoldAccounts => self.fold_accounts = on,
            FocusPart::ClickFolds => self.click_folds = on,
            FocusPart::UnreadCounts => self.unread_counts = on,
            FocusPart::ShowFavorites => self.show_favorites = on,
            FocusPart::ShowFilters => self.show_filters = on,
            FocusPart::ShowTags => self.show_tags = on,
            FocusPart::ShowContacts => self.show_contacts = on,
            FocusPart::ShowAttachments => self.show_attachments = on,
            FocusPart::ShowInboxes => self.show_inboxes = on,
            FocusPart::TagsBelow => self.tags_below = on,
            FocusPart::Starred => self.unified.starred = on,
            FocusPart::Sent => self.unified.sent = on,
            FocusPart::Drafts => self.unified.drafts = on,
            FocusPart::Archive => self.unified.archive = on,
            FocusPart::Junk => self.unified.junk = on,
            FocusPart::Trash => self.unified.trash = on,
            FocusPart::Snoozed => self.unified.snoozed = on,
        }
    }

    /// True when Focus Mode is enabled and `part` is turned on.
    pub fn active(&self, part: FocusPart) -> bool {
        self.enabled && self.get(part)
    }

    /// Resolved preview line count (`0..=3`), respecting legacy `hide_preview` when unset.
    pub fn preview_line_count(&self) -> u32 {
        match self.preview_lines {
            Some(lines) => lines.min(3),
            None => u32::from(!self.hide_preview),
        }
    }

    /// Return a copy with `preview_lines` explicitly populated for saving.
    pub fn with_preview_lines_set(&self) -> Self {
        let mut copy = *self;
        copy.preview_lines = Some(self.preview_line_count());
        copy
    }

    /// Map a boolean section toggle to its Focus Mode [`SectionPlacement`].
    pub fn section_placement(on: bool) -> SectionPlacement {
        if on {
            SectionPlacement::AboveAccounts
        } else {
            SectionPlacement::Off
        }
    }

    /// Contacts section placement under Focus Mode.
    pub fn contacts_placement(&self) -> SectionPlacement {
        if self.show_contacts {
            SectionPlacement::Footer
        } else {
            SectionPlacement::Off
        }
    }

    /// Effective rail fold configuration under Focus Mode.
    pub fn rail_fold(&self) -> RailFold {
        RailFold {
            enabled: true,
            accounts: self.fold_accounts,
            all_inboxes: false,
            starred: false,
            sent: false,
            drafts: false,
            archive: false,
            junk: false,
            trash: false,
            snoozed: false,
            filtered: false,
            tags: false,
        }
    }

    /// Effective unread chip toggles under Focus Mode.
    pub fn unified_chips(&self) -> UnifiedChips {
        let on = self.unread_counts;
        UnifiedChips {
            all_inboxes: on,
            starred: on,
            drafts: on,
            archive: on,
            junk: on,
            trash: on,
            snoozed: on,
        }
    }
}

fn focus_path() -> Option<PathBuf> {
    config_file("focus.toml")
}

/// Load Focus Mode settings from `focus.toml`.
pub fn load_focus_mode() -> FocusMode {
    read_toml::<FocusMode>(focus_path()).unwrap_or_default()
}

/// Save Focus Mode settings to `focus.toml` with `preview_lines` explicitly stored.
pub fn save_focus_mode(focus: &FocusMode) {
    save_plain_toml(focus_path(), &focus.with_preview_lines_set());
}
