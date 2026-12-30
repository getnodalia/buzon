// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Application configuration facade over [`buzon_config`], keeping localized labels,
//! Secret Service keyring persistence, `FolderKind` adapters, and clock hooks in `src/`.

#[cfg(test)]
pub(crate) mod golden;
mod secrets;

#[allow(unused_imports)]
pub(crate) use buzon_config::{
    accounts::{
        self, avatar_path, avatars_dir, blank_account, load, load_demo_accounts, local_mail_dir,
        path, prune_avatars, save_demo_accounts, sender_identity, split_identity,
        strip_passwords_on_disk, write_config, AccountConfig, AliasConfig, ConfigFile,
        NamedSignature, OAuthSettings, Protocol, ServerSecurity, LOCAL_ACCOUNT,
    },
    assistant::{AccountGrant, AssistantCap, AssistantPolicy},
    bundle::{keep_client_secrets, strip_client_secrets, SettingsBundle},
    cache_base, config_base, config_file, data_base,
    filters::{
        filter_body_needles, forward_start, load_filters, parse_forward_addresses, save_filters,
        FilterCondition, FilterField, FilterInput, FilterMatch, FilterRule, FiltersFile,
    },
    focus::{load_focus_mode, save_focus_mode, FocusMode, FocusPart},
    forwarded::{forward_key, Forwarded, ForwardedLog, FORWARD_WINDOW_SECS},
    launch_files::{
        cache_encrypted, load_language, load_renderer, save_cache_encrypted, save_language,
        save_renderer,
    },
    look::{
        default_list_columns, default_text_scale, list_column_widths_from, list_column_widths_to,
        load_date_format, load_list_column_widths, load_list_columns, load_list_layout,
        load_preview_lines, load_text_scale, load_theme, AppTheme, ClockStyle, DateStyle,
        ListColumn, ListLayout, MessageTheme, ReaderStyle, ReadingPane, TrayIcon, SYSTEM_THEME_ID,
        TEXT_SCALE_STEPS,
    },
    prefs::{
        load_attachment_keywords, load_autostart, load_compose_format, load_compose_zoom,
        load_contact_book, load_files_prefs, load_notification_buttons, load_plain_style,
        load_reader_override, load_reader_zoom, load_swipe_sensitivity, ComposeFormat, FilesAction,
        FilesLarge, FilesPrefs, FoldMessages, LauncherBadge, NotificationButton,
        NotificationButtons, OfflineMail, PrintOptions, ReadMark, ReaderDefault, ReceiptPolicy,
        ReplyCopies, ReplyPosition, ReturnedReceipts, SignaturePosition, READER_ZOOM_STEPS,
        SWIPE_SENSITIVITY_MAX, SWIPE_SENSITIVITY_MIN, UNDO_SEND_CHOICES,
    },
    privacy::{load_privacy, privacy_path, save_privacy, ListSort, PrivacyFile},
    private_dir, read_toml,
    remembered::{
        accept_keys, load_accepted_keys, load_invite_answers, load_read_by, load_receipts,
        load_unsubscribed, retain_accepted_keys, save_invite_answers, save_read_by, save_receipts,
        save_unsubscribed, AcceptedKey, InviteAnswer, ReadBy, ReadByFile, ReceiptAnswer,
        UnsubscribedList,
    },
    replace_file, save_plain_toml, save_private_toml,
    sections::{
        load_unified_chips, FolderSort, RailFold, SectionPlacement, SectionStyle, StartView,
        UnifiedChips, UnifiedKinds,
    },
    smart_folders::{
        load_smart_folders, new_smart_folder_id, save_smart_folders, SmartCondition, SmartField,
        SmartFolder, SmartFolderKind, SmartInput, SmartPrefilter,
    },
    snoozed::{load_snoozed, save_snoozed, Snooze},
    sound::{
        custom_sound, load_new_mail_sound, new_mail_sound, save_new_mail_sound, set_custom_sound,
        sound_when_focused, NewMailSound, SoundSource, BUILTIN_SOUNDS, CUSTOM_SOUND,
    },
    state::{
        decode_gallery_folder, default_gallery_thumb_width, default_list_pane_width,
        dismiss_mint_keyring_help, encode_gallery_folder, fetch_mode_from_name, fetch_mode_name,
        list_share, load_about_height, load_app_icon, load_app_icon_generation,
        load_calendar_choice, load_contacts_pane_width, load_drawer_state, load_event_alarms,
        load_fetch_mode, load_gallery_scope, load_gallery_view, load_last_view,
        load_list_pane_height, load_list_pane_shares, load_list_pane_width, load_merge_file,
        load_merge_rate, load_recent_fonts, load_split_reply_height, load_unread_seen,
        load_web_font_fallback, mark_wizard_completed, mint_keyring_help_dismissed,
        note_recent_font, save_about_height, save_app_icon, save_app_icon_generation,
        save_calendar_choice, save_contacts_pane_width, save_drawer_collapsed, save_drawer_height,
        save_drawer_list_view, save_drawer_sort_desc, save_event_alarms, save_fetch_mode,
        save_gallery_scope, save_gallery_sort, save_gallery_table_view, save_gallery_thumb_width,
        save_last_view, save_list_split, save_merge_file, save_merge_rate, save_split_reply_height,
        save_unread_seen, save_web_font_fallback, state_path, wizard_completed, DrawerState,
        LastView, MergeRate, RecentFont, StateFile,
    },
    tags::{load_tags, save_tags, tag_css_class, Tag, TAG_COLORS},
    toolbar::{
        load_reader_toolbar, save_reader_toolbar, ReaderToolbar, ToolbarFile, ToolbarItem,
        ToolbarSide, TOOLBAR_LEFT_MAX,
    },
    window::{
        load_sidebar_state, load_window_state, save_sidebar_state, save_window_state, sidebar_path,
        window_path, SidebarFile, SidebarState, WindowFile,
    },
    write_private, write_private_bytes, write_private_file,
};
#[allow(unused_imports)]
pub(crate) use secrets::*;

use crate::i18n::{i18n, i18n_noop};
use crate::models::FolderKind;

fn to_config_kind(kind: FolderKind) -> buzon_config::FolderKind {
    match kind {
        FolderKind::Inbox => buzon_config::FolderKind::Inbox,
        FolderKind::Starred => buzon_config::FolderKind::Starred,
        FolderKind::Sent => buzon_config::FolderKind::Sent,
        FolderKind::Drafts => buzon_config::FolderKind::Drafts,
        FolderKind::Templates => buzon_config::FolderKind::Templates,
        FolderKind::Snoozed => buzon_config::FolderKind::Snoozed,
        FolderKind::Archive => buzon_config::FolderKind::Archive,
        FolderKind::Junk => buzon_config::FolderKind::Junk,
        FolderKind::Trash => buzon_config::FolderKind::Trash,
        FolderKind::Custom => buzon_config::FolderKind::Custom,
    }
}

fn from_config_kind(kind: buzon_config::FolderKind) -> FolderKind {
    match kind {
        buzon_config::FolderKind::Inbox => FolderKind::Inbox,
        buzon_config::FolderKind::Starred => FolderKind::Starred,
        buzon_config::FolderKind::Sent => FolderKind::Sent,
        buzon_config::FolderKind::Drafts => FolderKind::Drafts,
        buzon_config::FolderKind::Templates => FolderKind::Templates,
        buzon_config::FolderKind::Snoozed => FolderKind::Snoozed,
        buzon_config::FolderKind::Archive => FolderKind::Archive,
        buzon_config::FolderKind::Junk => FolderKind::Junk,
        buzon_config::FolderKind::Trash => FolderKind::Trash,
        buzon_config::FolderKind::Custom => FolderKind::Custom,
    }
}

/// Construct the local "On This Computer" account with localized name.
pub(crate) fn local_account() -> AccountConfig {
    buzon_config::accounts::local_account_named(i18n("On This Computer"))
}

/// Resolve an account's signature set using the localized default fallback name.
pub(crate) fn signature_set(account: &AccountConfig) -> (Vec<NamedSignature>, Option<usize>) {
    account.signature_set_with_name(&i18n("Signature"))
}

fn store_secrets(accounts: &[AccountConfig]) {
    for acc in accounts {
        if !acc.password.is_empty() {
            if let Err(err) = secrets::store_password(&acc.email, &acc.password) {
                tracing::warn!("could not store password for {}: {err}", acc.email);
            }
        }
        if acc.smtp_separate && !acc.smtp_password.is_empty() {
            if let Err(err) = secrets::store_smtp_password(&acc.email, &acc.smtp_password) {
                tracing::warn!("could not store SMTP password for {}: {err}", acc.email);
            }
        }
        for alias in &acc.aliases {
            if alias.has_own_smtp() && !alias.smtp_password.is_empty() {
                let addr = alias.address();
                if let Err(err) =
                    secrets::store_alias_smtp_password(&acc.email, &addr, &alias.smtp_password)
                {
                    tracing::warn!(
                        "could not store alias SMTP password for {} ({addr}): {err}",
                        acc.email
                    );
                }
            }
        }
        if !acc.oauth_refresh.is_empty() {
            if let Err(err) = secrets::store_oauth_refresh(&acc.email, &acc.oauth_refresh) {
                tracing::warn!("could not store OAuth token for {}: {err}", acc.email);
            }
        }
    }
}

/// Persist accounts to `accounts.toml`, prune orphaned avatars, and queue keyring writes.
pub(crate) fn save(accounts: &[AccountConfig]) -> std::io::Result<()> {
    write_config(accounts)?;
    prune_avatars(accounts);
    let owned = accounts.to_vec();
    secrets::keyring_later(move || store_secrets(&owned));
    Ok(())
}

/// Export all settings, cloud accounts, and personal spell words as a TOML bundle.
pub(crate) fn export_bundle() -> Result<String, String> {
    let cloud = Some(crate::services::cloud::load_accounts());
    let words = crate::desktop::spell::all_personal_words();
    let spell_words = (!words.is_empty()).then_some(words);
    buzon_config::bundle::export_bundle_with(cloud, spell_words)
}

/// Import a TOML settings bundle, persisting accounts (with keyring), cloud accounts, and spell words.
pub(crate) fn import_bundle(text: &str) -> Result<usize, String> {
    buzon_config::bundle::import_bundle_with::<crate::services::cloud::CloudAccount>(
        text,
        save,
        crate::services::cloud::save_accounts,
        crate::desktop::spell::merge_personal_words,
    )
}

/// Load the filter-forwarding deduplication log at the app's current clock time.
pub(crate) fn load_forwarded_log() -> ForwardedLog {
    ForwardedLog::load_at(crate::datefmt::now())
}

/// Record a filter-forwarded message at the app's current clock time.
pub(crate) fn record_forwarded(log: &mut ForwardedLog, key: String, date: i64, state: Forwarded) {
    log.record_at(key, date, state, crate::datefmt::now());
}

/// Localized label for [`FolderSort`].
pub(crate) fn folder_sort_label(sort: FolderSort) -> String {
    match sort {
        FolderSort::Custom => i18n("Custom Order"),
        FolderSort::NameAsc => i18n("Name (A to Z)"),
        FolderSort::NameDesc => i18n("Name (Z to A)"),
        FolderSort::Path => i18n("Full Path"),
    }
}

/// Localized label for [`OfflineMail`].
pub(crate) fn offline_mail_label(offline: OfflineMail) -> String {
    match offline {
        OfflineMail::Newest => i18n("Newest messages"),
        OfflineMail::Week => i18n("Last week"),
        OfflineMail::Month => i18n("Last month"),
        OfflineMail::Year => i18n("Last year"),
        OfflineMail::All => i18n("All mail"),
    }
}

/// Localized label for [`ReplyCopies`].
pub(crate) fn reply_copies_label(copies: ReplyCopies) -> String {
    match copies {
        ReplyCopies::WithSent => i18n("With sent mail"),
        ReplyCopies::Original => i18n("Folder of the original"),
        ReplyCopies::OriginalNotInbox => i18n("Folder of the original, not the Inbox"),
    }
}

/// True when `kinds` includes `kind`.
pub(crate) fn unified_kinds_has(kinds: UnifiedKinds, kind: FolderKind) -> bool {
    kinds.has_kind(to_config_kind(kind))
}

/// Enabled unified [`FolderKind`] values in sidebar order.
pub(crate) fn unified_kinds_listed(kinds: UnifiedKinds) -> Vec<FolderKind> {
    kinds
        .listed_kinds()
        .into_iter()
        .map(from_config_kind)
        .collect()
}

/// True when `chips` enables an unread chip for `kind`.
pub(crate) fn unified_chips_has(chips: UnifiedChips, kind: FolderKind) -> bool {
    chips.has_kind(to_config_kind(kind))
}

/// True when `fold` collapses unified `kind` in rail mode.
pub(crate) fn rail_fold_kind(fold: RailFold, kind: FolderKind) -> bool {
    fold.folds_folder_kind(to_config_kind(kind))
}

/// Map a [`SmartFolderKind`] to its [`FolderKind`].
pub(crate) fn smart_folder_kind(kind: SmartFolderKind) -> FolderKind {
    from_config_kind(kind.folder_kind())
}

/// True when `grant` permits assistant access to folder `path` of role `kind`.
pub(crate) fn folder_allowed(grant: &AccountGrant, path: &str, kind: FolderKind) -> bool {
    grant.folder_allowed_kind(path, to_config_kind(kind))
}

/// True when `full` assistant access covers `kind` automatically.
pub(crate) fn full_covers(kind: FolderKind) -> bool {
    AccountGrant::full_covers_kind(to_config_kind(kind))
}

// Keep `xtr` extracting static English column and toolbar labels stored in `buzon-config`.
#[allow(dead_code)]
fn _pot_markers() -> &'static [&'static str] {
    &[
        i18n_noop("Star"),
        i18n_noop("Replied"),
        i18n_noop("Sender"),
        i18n_noop("Recipients"),
        i18n_noop("Correspondents"),
        i18n_noop("Subject"),
        i18n_noop("Tags"),
        i18n_noop("Attachment"),
        i18n_noop("Importance"),
        i18n_noop("Account"),
        i18n_noop("Due Date"),
        i18n_noop("Date"),
        i18n_noop("Reply"),
        i18n_noop("Reply All"),
        i18n_noop("Forward"),
        i18n_noop("Archive"),
        i18n_noop("Snooze"),
        i18n_noop("Delete"),
        i18n_noop("Spam"),
        i18n_noop("Read/Unread"),
        i18n_noop("Move To"),
        i18n_noop("Find"),
        i18n_noop("Print"),
    ]
}
