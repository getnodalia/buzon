// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Main application settings file (`privacy.toml`), legacy switch migrations, and defaults.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::assistant::AssistantPolicy;
use crate::look::{
    default_list_columns, default_text_scale, AppTheme, ClockStyle, DateStyle, ListLayout,
    MessageTheme, ReadingPane, TrayIcon,
};
use crate::prefs::{
    ComposeFormat, FilesAction, FilesLarge, FoldMessages, LauncherBadge, NotificationButtons,
    PrintOptions, ReadMark, ReaderDefault, ReceiptPolicy, ReplyPosition, ReturnedReceipts,
    SignaturePosition,
};
use crate::sections::{
    FolderSort, RailFold, SectionPlacement, SectionStyle, StartView, UnifiedChips, UnifiedKinds,
};
use crate::{config_file, default_on, is_zero, save_private_toml, write_private};

fn default_fetch_interval() -> u64 {
    300
}

fn default_thread_expansion() -> bool {
    false
}

fn default_single_message_card() -> bool {
    true
}

fn default_reader_zoom() -> u32 {
    100
}

fn default_notification_buttons() -> Vec<String> {
    NotificationButtons::default().to_list()
}

fn default_swipe_sensitivity() -> f64 {
    3.5
}

fn default_undo_send_secs() -> u32 {
    5
}

fn default_preview_lines() -> u32 {
    1
}

fn default_chevrons_left() -> bool {
    false
}

fn default_files_limit_mb() -> u32 {
    20
}

/// Per-folder message list sort order stored in `privacy.toml`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ListSort {
    pub order: String,
    #[serde(default)]
    pub reversed: bool,
}

/// Main settings document persisted at `~/.config/buzon/privacy.toml`.
#[derive(Debug, Deserialize, Serialize)]
pub struct PrivacyFile {
    #[serde(default)]
    pub allowed_senders: Vec<String>,
    #[serde(default)]
    pub auto_remote_content: bool,
    #[serde(default)]
    pub remote_ahead: bool,
    #[serde(default = "default_on")]
    pub clean_links: bool,
    #[serde(default)]
    pub gravatar: bool,
    #[serde(default = "default_on")]
    pub avatars: bool,
    #[serde(default)]
    pub sender_logos: bool,
    #[serde(default = "default_on")]
    pub own_mailbox_face: bool,
    #[serde(default = "default_on")]
    pub tag_row_tint: bool,
    #[serde(default)]
    pub contact_book: String,
    #[serde(default)]
    pub date_style: DateStyle,
    #[serde(default)]
    pub clock_style: ClockStyle,
    #[serde(default = "default_fetch_interval")]
    pub fetch_interval_secs: u64,
    #[serde(default = "default_on")]
    pub push: bool,
    #[serde(default = "default_on")]
    pub metered_save_data: bool,
    #[serde(default)]
    pub blacklist: Vec<String>,
    #[serde(default = "default_on")]
    pub threading: bool,
    #[serde(default)]
    pub threads_expanded: bool,
    #[serde(default = "default_thread_expansion")]
    pub thread_expansion: bool,
    #[serde(default)]
    pub thread_row_newest: bool,
    #[serde(default)]
    pub thread_newest_first: bool,
    #[serde(default)]
    pub fold_messages: FoldMessages,
    #[serde(default)]
    pub always_show_recipients: bool,
    #[serde(default)]
    pub pgp_labels: bool,
    #[serde(default)]
    pub reader_find_bottom: bool,
    #[serde(default = "default_single_message_card")]
    pub single_message_card: bool,
    #[serde(default)]
    pub reader_mode: bool,
    #[serde(default = "default_on")]
    pub reader_switch: bool,
    #[serde(rename = "theme_switch_shown", default = "default_on")]
    pub theme_switch: bool,
    #[serde(default = "default_on")]
    pub account_chip: bool,
    #[serde(default)]
    pub desktop_icons: bool,
    #[serde(default)]
    pub reader_default: ReaderDefault,
    #[serde(default = "default_reader_zoom")]
    pub reader_zoom: u32,
    #[serde(default = "default_on")]
    pub card_attachments: bool,
    #[serde(default = "default_on")]
    pub attachment_drawer: bool,
    #[serde(default = "default_on")]
    pub confirm_thread_delete: bool,
    #[serde(default)]
    pub message_theme: MessageTheme,
    #[serde(default)]
    pub override_fonts: bool,
    #[serde(default)]
    pub reader_font: String,
    #[serde(default)]
    pub override_colors: bool,
    #[serde(default)]
    pub plain_monospace: bool,
    #[serde(default)]
    pub plain_font: String,
    #[serde(default = "default_on")]
    pub notifications: bool,
    #[serde(default = "default_on")]
    pub notification_content: bool,
    #[serde(default = "default_notification_buttons")]
    pub notification_buttons: Vec<String>,
    #[serde(default = "default_on")]
    pub show_attachments: bool,
    #[serde(default)]
    pub settings_open_accounts: bool,
    #[serde(default = "default_on")]
    pub swipe_enabled: bool,
    #[serde(default)]
    pub swipe_reversed: bool,
    #[serde(default = "default_swipe_sensitivity")]
    pub swipe_sensitivity: f64,
    #[serde(default = "default_on")]
    pub compose_inline: bool,
    #[serde(default = "default_on")]
    pub reply_inline: bool,
    #[serde(default)]
    pub reply_fields: bool,
    #[serde(default)]
    pub compose_default_from: String,
    #[serde(default)]
    pub single_card_default_applied: bool,
    #[serde(default = "default_on")]
    pub paste_plain: bool,
    #[serde(default)]
    pub return_paragraph: bool,
    #[serde(default)]
    pub toolbar_expanded: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub compose_font: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub compose_font_size: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub compose_zoom: u32,
    #[serde(default)]
    pub compose_plain: bool,
    #[serde(default)]
    pub compose_format: Option<ComposeFormat>,
    #[serde(default)]
    pub follow_plain: bool,
    #[serde(default = "default_on")]
    pub ask_plain_switch: bool,
    #[serde(default)]
    pub reply_position: ReplyPosition,
    #[serde(default)]
    pub signature_position: SignaturePosition,
    #[serde(default)]
    pub signature_dashes: bool,
    #[serde(default = "default_on")]
    pub fold_quote: bool,
    #[serde(default)]
    pub reply_header: String,
    #[serde(default = "default_undo_send_secs")]
    pub undo_send_secs: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_keywords: Option<String>,
    #[serde(default = "default_on")]
    pub spellcheck: bool,
    #[serde(default)]
    pub spellcheck_langs: String,
    #[serde(default)]
    pub sidebar_hover_expand: bool,
    #[serde(default = "default_on")]
    pub remember_sidebar: bool,
    #[serde(default = "default_on")]
    pub remember_rail: bool,
    #[serde(default = "default_on")]
    pub rail_dots: bool,
    #[serde(default)]
    pub seen_counts: bool,
    #[serde(default)]
    pub rail_fold: RailFold,
    #[serde(default)]
    pub app_theme: AppTheme,
    #[serde(default = "default_text_scale")]
    pub text_scale: u32,
    #[serde(default)]
    pub theme: String,
    #[serde(default = "default_preview_lines")]
    pub preview_lines: u32,
    #[serde(default)]
    pub list_layout: ListLayout,
    #[serde(default = "default_list_columns")]
    pub list_columns: Vec<String>,
    #[serde(default)]
    pub list_headings: bool,
    #[serde(default)]
    pub list_column_scroll: bool,
    #[serde(default = "default_on")]
    pub list_group_by_date: bool,
    #[serde(default)]
    pub list_pills_below: bool,
    #[serde(default)]
    pub list_follows_window: bool,
    #[serde(default)]
    pub list_sort: String,
    #[serde(default)]
    pub list_sort_reversed: bool,
    #[serde(default)]
    pub list_sorts: BTreeMap<String, ListSort>,
    #[serde(default)]
    pub date_groups_default_applied: bool,
    #[serde(default)]
    pub list_search_open: bool,
    #[serde(default)]
    pub contacts_search_open: bool,
    #[serde(default)]
    pub contact_names: bool,
    #[serde(default)]
    pub list_search_bottom: bool,
    #[serde(default)]
    pub list_bulk_bar_bottom: bool,
    #[serde(default)]
    pub toolbar_fold_right: bool,
    #[serde(default)]
    pub list_column_widths: BTreeMap<String, i32>,
    #[serde(default)]
    pub single_key_shortcuts: bool,
    #[serde(default)]
    pub gmail_keys: bool,
    #[serde(default)]
    pub keep_downloads_days: u32,
    #[serde(default)]
    pub run_in_background: bool,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default)]
    pub start_fullscreen: bool,
    #[serde(default)]
    pub system_window_controls: bool,
    #[serde(default)]
    pub reading_pane: ReadingPane,
    #[serde(default)]
    pub tray: bool,
    #[serde(default)]
    pub tray_icon: TrayIcon,
    #[serde(default = "default_on")]
    pub tray_mail: bool,
    #[serde(default = "default_on")]
    pub launcher_count: bool,
    #[serde(default)]
    pub launcher_badge: Option<LauncherBadge>,
    #[serde(default = "default_on")]
    pub show_remote_banner: bool,
    #[serde(default = "default_on")]
    pub show_spoof_banner: bool,
    #[serde(default = "default_on")]
    pub show_unified: bool,
    #[serde(default = "default_on")]
    pub unified_chip: bool,
    #[serde(default)]
    pub unified_chips: UnifiedChips,
    #[serde(default)]
    pub unified_kinds: UnifiedKinds,
    #[serde(default = "default_on")]
    pub show_accounts: bool,
    #[serde(default)]
    pub section_style: SectionStyle,
    #[serde(default)]
    pub filtered_placement: SectionPlacement,
    #[serde(default)]
    pub tags_placement: SectionPlacement,
    #[serde(default)]
    pub favorites_placement: SectionPlacement,
    #[serde(default)]
    pub contacts_placement: SectionPlacement,
    #[serde(default)]
    pub contacts_footer_default_applied: bool,
    #[serde(default = "default_chevrons_left")]
    pub chevrons_left: bool,
    #[serde(default)]
    pub account_click_folds: bool,
    #[serde(default)]
    pub console_mode: bool,
    #[serde(default)]
    pub status_bar_top: bool,
    #[serde(default)]
    pub read_mark: ReadMark,
    #[serde(default)]
    pub receipts: ReceiptPolicy,
    #[serde(default)]
    pub request_receipts: bool,
    #[serde(default)]
    pub returned_receipts: ReturnedReceipts,
    #[serde(default = "default_on")]
    pub notify_receipts: bool,
    #[serde(default)]
    pub files_action: FilesAction,
    #[serde(default)]
    pub files_large: FilesLarge,
    #[serde(default = "default_files_limit_mb")]
    pub files_limit_mb: u32,
    #[serde(default)]
    pub link_browser: String,
    #[serde(default)]
    pub start_view: StartView,
    #[serde(default)]
    pub folder_sort: FolderSort,
    #[serde(default)]
    pub assistant: AssistantPolicy,
    #[serde(default)]
    pub print: PrintOptions,
}

impl Default for PrivacyFile {
    fn default() -> Self {
        Self {
            allowed_senders: Vec::new(),
            auto_remote_content: false,
            remote_ahead: false,
            clean_links: true,
            gravatar: false,
            avatars: true,
            sender_logos: false,
            own_mailbox_face: true,
            tag_row_tint: true,
            contact_book: String::new(),
            date_style: DateStyle::System,
            clock_style: ClockStyle::System,
            fetch_interval_secs: 300,
            push: true,
            metered_save_data: true,
            blacklist: Vec::new(),
            threading: true,
            threads_expanded: false,
            thread_expansion: false,
            thread_row_newest: false,
            thread_newest_first: false,
            fold_messages: FoldMessages::Never,
            always_show_recipients: false,
            pgp_labels: false,
            reader_find_bottom: false,
            single_message_card: true,
            reader_mode: false,
            reader_switch: true,
            theme_switch: true,
            account_chip: true,
            desktop_icons: false,
            reader_default: ReaderDefault::Remember,
            reader_zoom: 100,
            card_attachments: true,
            attachment_drawer: true,
            confirm_thread_delete: true,
            message_theme: MessageTheme::System,
            override_fonts: false,
            reader_font: String::new(),
            override_colors: false,
            plain_monospace: false,
            plain_font: String::new(),
            notifications: true,
            notification_content: true,
            notification_buttons: default_notification_buttons(),
            show_attachments: true,
            settings_open_accounts: false,
            swipe_enabled: true,
            swipe_reversed: false,
            swipe_sensitivity: 3.5,
            compose_inline: true,
            reply_inline: true,
            reply_fields: false,
            compose_default_from: String::new(),
            single_card_default_applied: false,
            paste_plain: true,
            return_paragraph: false,
            toolbar_expanded: false,
            compose_font: String::new(),
            compose_font_size: 0,
            compose_zoom: 0,
            compose_plain: false,
            compose_format: None,
            follow_plain: false,
            ask_plain_switch: true,
            reply_position: ReplyPosition::Top,
            signature_position: SignaturePosition::AboveQuote,
            signature_dashes: false,
            fold_quote: true,
            reply_header: String::new(),
            undo_send_secs: 5,
            attachment_keywords: None,
            spellcheck: true,
            spellcheck_langs: String::new(),
            sidebar_hover_expand: false,
            remember_sidebar: true,
            remember_rail: true,
            rail_dots: true,
            seen_counts: false,
            rail_fold: RailFold::default(),
            app_theme: AppTheme::System,
            text_scale: 100,
            theme: String::new(),
            preview_lines: 1,
            list_layout: ListLayout::Automatic,
            list_columns: default_list_columns(),
            list_headings: false,
            list_column_scroll: false,
            list_group_by_date: true,
            list_pills_below: false,
            list_follows_window: false,
            list_sort: String::new(),
            list_sort_reversed: false,
            list_sorts: BTreeMap::new(),
            date_groups_default_applied: true,
            list_search_open: false,
            contacts_search_open: false,
            contact_names: false,
            list_search_bottom: false,
            list_bulk_bar_bottom: false,
            toolbar_fold_right: true,
            list_column_widths: BTreeMap::new(),
            single_key_shortcuts: true,
            gmail_keys: false,
            keep_downloads_days: 0,
            run_in_background: false,
            autostart: false,
            start_fullscreen: false,
            system_window_controls: false,
            reading_pane: ReadingPane::Right,
            tray: false,
            tray_icon: TrayIcon::Symbolic,
            tray_mail: true,
            launcher_count: true,
            launcher_badge: None,
            show_remote_banner: true,
            show_spoof_banner: true,
            show_unified: true,
            unified_chip: true,
            unified_chips: UnifiedChips::default(),
            unified_kinds: UnifiedKinds::default(),
            show_accounts: true,
            section_style: SectionStyle::Unified,
            filtered_placement: SectionPlacement::AboveAccounts,
            tags_placement: SectionPlacement::AboveAccounts,
            favorites_placement: SectionPlacement::AboveAccounts,
            contacts_placement: SectionPlacement::Footer,
            contacts_footer_default_applied: true,
            chevrons_left: false,
            account_click_folds: false,
            console_mode: false,
            status_bar_top: false,
            read_mark: ReadMark::Shown,
            receipts: ReceiptPolicy::Ask,
            request_receipts: false,
            returned_receipts: ReturnedReceipts::Trash,
            notify_receipts: true,
            files_action: FilesAction::Ask,
            files_large: FilesLarge::Ask,
            files_limit_mb: 20,
            link_browser: String::new(),
            start_view: StartView::AllInboxes,
            folder_sort: FolderSort::Custom,
            assistant: AssistantPolicy::default(),
            print: PrintOptions::default(),
        }
    }
}

impl PrivacyFile {
    /// Resolve effective launcher badge setting, honoring legacy `launcher_count`.
    pub fn launcher_badge(&self) -> LauncherBadge {
        self.launcher_badge.unwrap_or(if self.launcher_count {
            LauncherBadge::AllUnread
        } else {
            LauncherBadge::Off
        })
    }
}

/// Legacy boolean sidebar visibility switches upgraded into [`SectionPlacement`].
#[derive(Deserialize)]
pub struct LegacySwitches {
    #[serde(default = "default_on")]
    unified_filtered: bool,
    #[serde(default = "default_on")]
    unified_tags: bool,
    #[serde(default = "default_on")]
    unified_favorites: bool,
    #[serde(default = "default_on")]
    show_contacts: bool,
}

impl LegacySwitches {
    /// Upgrade `AllInboxes` default placements using legacy boolean flags.
    pub fn place(&self, file: &mut PrivacyFile) -> bool {
        let mut changed = false;
        for (slot, enabled) in [
            (&mut file.filtered_placement, self.unified_filtered),
            (&mut file.tags_placement, self.unified_tags),
            (&mut file.favorites_placement, self.unified_favorites),
            (&mut file.contacts_placement, self.show_contacts),
        ] {
            if *slot == SectionPlacement::AllInboxes {
                *slot = if enabled {
                    SectionPlacement::AboveAccounts
                } else {
                    SectionPlacement::Off
                };
                changed = true;
            }
        }
        changed
    }
}

/// Apply one-time default upgrades for existing `privacy.toml` files.
pub fn apply_new_defaults(file: &mut PrivacyFile) -> bool {
    let mut changed = false;
    if !file.single_card_default_applied {
        file.single_card_default_applied = true;
        file.single_message_card = true;
        changed = true;
    }
    if !file.date_groups_default_applied {
        file.date_groups_default_applied = true;
        file.list_group_by_date = true;
        changed = true;
    }
    if !file.contacts_footer_default_applied {
        file.contacts_footer_default_applied = true;
        if file.contacts_placement != SectionPlacement::Off {
            file.contacts_placement = SectionPlacement::Footer;
        }
        changed = true;
    }
    changed
}

/// Path to `privacy.toml`.
pub fn privacy_path() -> Option<PathBuf> {
    config_file("privacy.toml")
}

/// Load `privacy.toml`, applying legacy switch upgrades and one-time defaults if present.
pub fn load_privacy() -> PrivacyFile {
    let Some(path) = privacy_path() else {
        return PrivacyFile::default();
    };
    let Ok(text) = fs::read_to_string(&path) else {
        return PrivacyFile::default();
    };
    let mut file: PrivacyFile = toml::from_str(&text).unwrap_or_default();
    let moved = toml::from_str::<LegacySwitches>(&text)
        .map(|old| old.place(&mut file))
        .unwrap_or(false);
    let upgraded = apply_new_defaults(&mut file);
    if upgraded || moved {
        if let Ok(rendered) = toml::to_string_pretty(&file) {
            let _ = write_private(&path, &rendered);
        }
    }
    file
}

/// Save `privacy.toml` with private permissions.
pub fn save_privacy(file: PrivacyFile) {
    save_private_toml(privacy_path(), &file, "privacy settings", true);
}
