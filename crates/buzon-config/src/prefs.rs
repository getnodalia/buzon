// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Small preference enums, value ranges, and derived accessors over `privacy.toml`.

use serde::{Deserialize, Serialize};

use crate::default_on;
use crate::privacy::load_privacy;

/// Allowed reader and composer zoom steps (percentage).
pub const READER_ZOOM_STEPS: [u32; 12] = [50, 60, 70, 80, 90, 100, 110, 125, 150, 175, 200, 250];

/// Minimum swipe sensitivity setting.
pub const SWIPE_SENSITIVITY_MIN: f64 = 1.0;

/// Maximum swipe sensitivity setting.
pub const SWIPE_SENSITIVITY_MAX: f64 = 10.0;

/// Supported undo-send delay durations in seconds.
pub const UNDO_SEND_CHOICES: [u32; 6] = [0, 3, 5, 10, 20, 30];

/// Printing layout toggles stored under `[print]` in `privacy.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintOptions {
    #[serde(default = "default_on")]
    pub page_numbers: bool,
    #[serde(default)]
    pub date: bool,
    #[serde(default)]
    pub punch_margin: bool,
}

impl Default for PrintOptions {
    fn default() -> Self {
        Self {
            page_numbers: true,
            date: false,
            punch_margin: false,
        }
    }
}

/// How far back to keep message bodies cached offline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfflineMail {
    #[default]
    Newest,
    Week,
    Month,
    Year,
    All,
}

impl OfflineMail {
    /// All choices in settings display order.
    pub const ALL: [Self; 5] = [Self::Newest, Self::Week, Self::Month, Self::Year, Self::All];

    /// Zero-based index inside [`Self::ALL`].
    pub fn index(self) -> u32 {
        Self::ALL.iter().position(|&v| v == self).unwrap_or(0) as u32
    }

    /// Lower-bound Unix timestamp to prefetch from, or `None` for newest-only.
    pub fn since(self, now: i64) -> Option<i64> {
        match self {
            Self::Newest => None,
            Self::Week => Some(now - 7 * 86_400),
            Self::Month => Some(now - 31 * 86_400),
            Self::Year => Some(now - 366 * 86_400),
            Self::All => Some(i64::MIN),
        }
    }

    /// Serde skip helper: true for [`Self::Newest`].
    pub fn is_default(&self) -> bool {
        *self == Self::Newest
    }
}

/// Where copies of sent replies are filed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyCopies {
    #[default]
    WithSent,
    Original,
    OriginalNotInbox,
}

impl ReplyCopies {
    /// All choices in settings display order.
    pub const ALL: [Self; 3] = [Self::WithSent, Self::Original, Self::OriginalNotInbox];

    /// Zero-based index inside [`Self::ALL`].
    pub fn index(self) -> u32 {
        Self::ALL.iter().position(|&v| v == self).unwrap_or(0) as u32
    }

    /// Serde skip helper: true for [`Self::WithSent`].
    pub fn is_default(&self) -> bool {
        *self == Self::WithSent
    }
}

/// When an opened message is marked as read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadMark {
    #[default]
    Shown,
    Delay,
    Manual,
}

/// Policy for answering incoming read-receipt requests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptPolicy {
    #[default]
    Ask,
    Always,
    Never,
}

/// Disposition for incoming read-receipt confirmation messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReturnedReceipts {
    #[default]
    Trash,
    Archive,
    Keep,
}

/// Action when files are dropped onto the window or passed on launch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilesAction {
    #[default]
    Ask,
    New,
    Draft,
    Reply,
}

/// How to handle attachments exceeding the size threshold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilesLarge {
    #[default]
    Ask,
    Attach,
    Cloud,
}

/// Combined file-drop and large-attachment preferences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilesPrefs {
    pub action: FilesAction,
    pub large: FilesLarge,
    pub limit_mb: u32,
}

impl Default for FilesPrefs {
    fn default() -> Self {
        Self {
            action: FilesAction::Ask,
            large: FilesLarge::Ask,
            limit_mb: 20,
        }
    }
}

impl FilesPrefs {
    /// Attachment limit in decimal bytes (`limit_mb * 1_000_000`).
    pub fn limit_bytes(&self) -> u64 {
        u64::from(self.limit_mb) * 1_000_000
    }
}

/// Default Reader View state when opening a message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReaderDefault {
    #[default]
    Remember,
    On,
    Off,
}

impl ReaderDefault {
    /// Initial Reader View state, or `None` when remembering the last toggle.
    pub fn starts_on(self) -> Option<bool> {
        match self {
            Self::Remember => None,
            Self::On => Some(true),
            Self::Off => Some(false),
        }
    }
}

/// Composer editing format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComposeFormat {
    #[default]
    Rich,
    Markdown,
    Html,
    Plain,
}

impl ComposeFormat {
    /// True when the editor works directly on text source (`Markdown` or `Html`).
    pub fn is_source(self) -> bool {
        matches!(self, Self::Markdown | Self::Html)
    }
}

/// Which messages in a conversation thread start collapsed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoldMessages {
    #[default]
    Never,
    Read,
    AllButNewest,
}

/// Where the cursor starts when replying.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyPosition {
    #[default]
    Top,
    Bottom,
    Follow,
}

/// Where the signature is placed relative to the quoted message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignaturePosition {
    #[default]
    AboveQuote,
    BelowQuote,
}

/// Unread counter style shown on the desktop launcher badge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LauncherBadge {
    Off,
    #[default]
    AllUnread,
    NewSinceFront,
}

/// Action button available on desktop new-mail notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationButton {
    MarkRead,
    Archive,
    Delete,
    Reply,
    Forward,
    Spam,
}

impl NotificationButton {
    /// Canonical order of all notification buttons.
    pub const ALL: [Self; 6] = [
        Self::MarkRead,
        Self::Archive,
        Self::Delete,
        Self::Reply,
        Self::Forward,
        Self::Spam,
    ];

    /// Persistent key string in `privacy.toml`.
    pub fn key(self) -> &'static str {
        match self {
            Self::MarkRead => "mark_read",
            Self::Archive => "archive",
            Self::Delete => "delete",
            Self::Reply => "reply",
            Self::Forward => "forward",
            Self::Spam => "spam",
        }
    }
}

/// Selection of up to [`Self::MAX`] desktop notification action buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotificationButtons {
    pub mark_read: bool,
    pub archive: bool,
    pub delete: bool,
    pub reply: bool,
    pub forward: bool,
    pub spam: bool,
}

impl NotificationButtons {
    /// Maximum number of enabled notification buttons.
    pub const MAX: usize = 3;

    /// All buttons disabled.
    pub const NONE: Self = Self {
        mark_read: false,
        archive: false,
        delete: false,
        reply: false,
        forward: false,
        spam: false,
    };

    /// Read whether `button` is enabled.
    pub fn get(self, button: NotificationButton) -> bool {
        match button {
            NotificationButton::MarkRead => self.mark_read,
            NotificationButton::Archive => self.archive,
            NotificationButton::Delete => self.delete,
            NotificationButton::Reply => self.reply,
            NotificationButton::Forward => self.forward,
            NotificationButton::Spam => self.spam,
        }
    }

    /// Enable or disable `button`.
    pub fn set(&mut self, button: NotificationButton, on: bool) {
        match button {
            NotificationButton::MarkRead => self.mark_read = on,
            NotificationButton::Archive => self.archive = on,
            NotificationButton::Delete => self.delete = on,
            NotificationButton::Reply => self.reply = on,
            NotificationButton::Forward => self.forward = on,
            NotificationButton::Spam => self.spam = on,
        }
    }

    /// Number of currently enabled buttons.
    pub fn count(self) -> usize {
        NotificationButton::ALL
            .into_iter()
            .filter(|&b| self.get(b))
            .count()
    }

    /// True when [`Self::MAX`] or more buttons are enabled.
    pub fn full(self) -> bool {
        self.count() >= Self::MAX
    }

    /// Parse button keys in canonical [`NotificationButton::ALL`] order, capping at [`Self::MAX`].
    pub fn from_list(names: &[String]) -> Self {
        let mut out = Self::NONE;
        for button in NotificationButton::ALL {
            if out.full() {
                break;
            }
            if names.iter().any(|n| n == button.key()) {
                out.set(button, true);
            }
        }
        out
    }

    /// Serialize enabled buttons as key strings in canonical order.
    pub fn to_list(self) -> Vec<String> {
        NotificationButton::ALL
            .into_iter()
            .filter(|&b| self.get(b))
            .map(|b| b.key().to_owned())
            .collect()
    }
}

impl Default for NotificationButtons {
    fn default() -> Self {
        Self {
            mark_read: true,
            archive: true,
            delete: true,
            reply: false,
            forward: false,
            spam: false,
        }
    }
}

/// Load file-drop and large-attachment preferences from `privacy.toml`.
pub fn load_files_prefs() -> FilesPrefs {
    let f = load_privacy();
    FilesPrefs {
        action: f.files_action,
        large: f.files_large,
        limit_mb: f.files_limit_mb.max(1),
    }
}

/// Load validated reader zoom percentage (defaults to `100`).
pub fn load_reader_zoom() -> u32 {
    let z = load_privacy().reader_zoom;
    if READER_ZOOM_STEPS.contains(&z) {
        z
    } else {
        100
    }
}

/// Load validated composer zoom percentage (defaults to [`load_reader_zoom`]).
pub fn load_compose_zoom() -> u32 {
    let z = load_privacy().compose_zoom;
    if READER_ZOOM_STEPS.contains(&z) {
        z
    } else {
        load_reader_zoom()
    }
}

/// Load reader font/color overrides: `(override_fonts, reader_font, override_colors)`.
pub fn load_reader_override() -> (bool, String, bool) {
    let p = load_privacy();
    (p.override_fonts, p.reader_font, p.override_colors)
}

/// Load plain-text display font settings: `(plain_monospace, plain_font)`.
pub fn load_plain_style() -> (bool, String) {
    let p = load_privacy();
    (p.plain_monospace, p.plain_font)
}

/// Load default composer format, respecting the legacy `compose_plain` flag when unset.
pub fn load_compose_format() -> ComposeFormat {
    let p = load_privacy();
    p.compose_format.unwrap_or(if p.compose_plain {
        ComposeFormat::Plain
    } else {
        ComposeFormat::Rich
    })
}

/// Load configured desktop notification action buttons.
pub fn load_notification_buttons() -> NotificationButtons {
    NotificationButtons::from_list(&load_privacy().notification_buttons)
}

/// Load swipe sensitivity clamped to `SWIPE_SENSITIVITY_MIN..=SWIPE_SENSITIVITY_MAX`.
pub fn load_swipe_sensitivity() -> f64 {
    load_privacy()
        .swipe_sensitivity
        .clamp(SWIPE_SENSITIVITY_MIN, SWIPE_SENSITIVITY_MAX)
}

/// Load attachment-reminder keywords, falling back to the built-in default list.
pub fn load_attachment_keywords() -> String {
    load_privacy()
        .attachment_keywords
        .unwrap_or_else(|| buzon_formats::attachment_reminder::DEFAULT_KEYWORDS.to_owned())
}

/// Load preferred default address book identifier.
pub fn load_contact_book() -> String {
    load_privacy().contact_book
}

/// True when background operation and autostart are both enabled.
pub fn load_autostart() -> bool {
    let p = load_privacy();
    p.run_in_background && p.autostart
}
