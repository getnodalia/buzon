// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Appearance, theme, date/clock style, reading pane, and message-list layout settings.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::privacy::load_privacy;

/// Allowed UI text-scaling percentages.
pub const TEXT_SCALE_STEPS: &[u32] = &[90, 100, 110, 120, 135, 150];

/// Identifier for following the desktop's own colour palette.
pub const SYSTEM_THEME_ID: &str = "system";

/// Overall application color scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AppTheme {
    #[default]
    System,
    Light,
    Dark,
}

/// System tray icon variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrayIcon {
    Buzon,
    #[default]
    #[serde(alias = "envelope-light", alias = "envelope-dark")]
    Symbolic,
}

/// Color scheme used inside the message body view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageTheme {
    #[default]
    System,
    Light,
    Dark,
}

impl MessageTheme {
    /// Explicit dark/light override, or `None` when following the app theme.
    pub fn dark_override(self) -> Option<bool> {
        match self {
            Self::System => None,
            Self::Light => Some(false),
            Self::Dark => Some(true),
        }
    }
}

/// Reader typography and color override preferences.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct ReaderStyle {
    pub font: Option<String>,
    pub colors: bool,
    pub plain_font: Option<String>,
}

impl ReaderStyle {
    /// No overrides enabled.
    pub const NONE: Self = Self {
        font: None,
        colors: false,
        plain_font: None,
    };

    /// True when any font or color override is enabled.
    pub fn active(&self) -> bool {
        self.font.is_some() || self.colors || self.plain_font.is_some()
    }
}

/// Date component ordering preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DateStyle {
    #[default]
    System,
    MonthFirst,
    DayFirst,
    YearFirst,
}

/// 12-hour vs 24-hour clock preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ClockStyle {
    #[default]
    System,
    Twelve,
    TwentyFour,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ReadingPaneSaved {
    Name(String),
    On(bool),
}

/// Reading pane placement relative to the message list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "ReadingPaneSaved")]
pub enum ReadingPane {
    #[default]
    Right,
    Below,
    Off,
}

impl From<ReadingPaneSaved> for ReadingPane {
    fn from(saved: ReadingPaneSaved) -> Self {
        match saved {
            ReadingPaneSaved::Name(name) => Self::from_key(&name).unwrap_or_default(),
            ReadingPaneSaved::On(true) => Self::Right,
            ReadingPaneSaved::On(false) => Self::Off,
        }
    }
}

impl ReadingPane {
    /// Wire key string for this placement.
    pub fn key(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Below => "below",
            Self::Off => "off",
        }
    }

    /// Parse a wire key into a [`ReadingPane`].
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "right" => Some(Self::Right),
            "below" => Some(Self::Below),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

/// Message list row layout mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListLayout {
    #[default]
    Cards,
    SingleLine,
    Automatic,
}

/// Column identifiers available in single-line list layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListColumn {
    Star,
    Replied,
    Sender,
    Recipients,
    Correspondents,
    Subject,
    Tags,
    Attachment,
    Importance,
    Account,
    Due,
    Date,
}

impl ListColumn {
    /// All supported columns in display order.
    pub const ALL: [Self; 12] = [
        Self::Star,
        Self::Replied,
        Self::Sender,
        Self::Recipients,
        Self::Correspondents,
        Self::Subject,
        Self::Tags,
        Self::Attachment,
        Self::Importance,
        Self::Account,
        Self::Due,
        Self::Date,
    ];

    /// Default visible columns in order.
    pub const DEFAULT: [Self; 7] = [
        Self::Star,
        Self::Replied,
        Self::Sender,
        Self::Subject,
        Self::Tags,
        Self::Attachment,
        Self::Date,
    ];

    /// Persistent key string for this column.
    pub fn key(self) -> &'static str {
        match self {
            Self::Star => "star",
            Self::Replied => "replied",
            Self::Sender => "sender",
            Self::Recipients => "recipients",
            Self::Correspondents => "correspondents",
            Self::Subject => "subject",
            Self::Tags => "tags",
            Self::Attachment => "attachment",
            Self::Importance => "importance",
            Self::Account => "account",
            Self::Due => "due",
            Self::Date => "date",
        }
    }

    /// Look up a column by its persistent key.
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "star" => Some(Self::Star),
            "replied" => Some(Self::Replied),
            "sender" => Some(Self::Sender),
            "recipients" => Some(Self::Recipients),
            "correspondents" => Some(Self::Correspondents),
            "subject" => Some(Self::Subject),
            "tags" => Some(Self::Tags),
            "attachment" => Some(Self::Attachment),
            "importance" => Some(Self::Importance),
            "account" => Some(Self::Account),
            "due" => Some(Self::Due),
            "date" => Some(Self::Date),
            _ => None,
        }
    }

    /// Untranslated English display name (localized by callers via `i18n`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Star => "Star",
            Self::Replied => "Replied",
            Self::Sender => "Sender",
            Self::Recipients => "Recipients",
            Self::Correspondents => "Correspondents",
            Self::Subject => "Subject",
            Self::Tags => "Tags",
            Self::Attachment => "Attachment",
            Self::Importance => "Importance",
            Self::Account => "Account",
            Self::Due => "Due Date",
            Self::Date => "Date",
        }
    }

    /// Symbolic icon name for column headers and chooser UI.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Star => "starred-symbolic",
            Self::Replied => "mail-reply-sender-symbolic",
            Self::Sender => "avatar-default-symbolic",
            Self::Recipients => "mail-send-symbolic",
            Self::Correspondents => "chat-bubbles-text-symbolic",
            Self::Subject => "text-x-generic-symbolic",
            Self::Tags => "tag-outline-symbolic",
            Self::Attachment => "mail-attachment-symbolic",
            Self::Importance => "emblem-important-symbolic",
            Self::Account => "mail-inbox-symbolic",
            Self::Due => "alarm-symbolic",
            Self::Date => "x-office-calendar-symbolic",
        }
    }

    /// Parse and deduplicate column keys, guaranteeing [`ListColumn::Subject`] is present.
    pub fn from_keys(keys: &[String]) -> Vec<Self> {
        let mut cols = Vec::new();
        for key in keys {
            if let Some(col) = Self::from_key(key) {
                if !cols.contains(&col) {
                    cols.push(col);
                }
            }
        }
        if !cols.contains(&Self::Subject) {
            let pos = cols
                .iter()
                .position(|&c| c == Self::Sender)
                .map(|i| i + 1)
                .unwrap_or(0);
            cols.insert(pos, Self::Subject);
        }
        cols
    }

    /// Convert columns back to persistent key strings.
    pub fn to_keys(columns: &[Self]) -> Vec<String> {
        columns.iter().map(|c| c.key().to_owned()).collect()
    }
}

/// Default text scale percentage (`100`).
pub fn default_text_scale() -> u32 {
    100
}

/// Default serialized list column key list.
pub fn default_list_columns() -> Vec<String> {
    ListColumn::to_keys(&ListColumn::DEFAULT)
}

/// Load date and clock formatting preferences from `privacy.toml`.
pub fn load_date_format() -> (DateStyle, ClockStyle) {
    let p = load_privacy();
    (p.date_style, p.clock_style)
}

/// Load the configured text scale, falling back to `100` if not a valid step.
pub fn load_text_scale() -> u32 {
    let scale = load_privacy().text_scale;
    if TEXT_SCALE_STEPS.contains(&scale) {
        scale
    } else {
        100
    }
}

/// Load the configured color theme ID, defaulting to [`SYSTEM_THEME_ID`].
pub fn load_theme() -> String {
    let theme = load_privacy().theme;
    if theme.is_empty() {
        SYSTEM_THEME_ID.to_owned()
    } else {
        theme
    }
}

/// Load the configured message list layout.
pub fn load_list_layout() -> ListLayout {
    load_privacy().list_layout
}

/// Load the configured single-line list columns.
pub fn load_list_columns() -> Vec<ListColumn> {
    ListColumn::from_keys(&load_privacy().list_columns)
}

/// Convert saved column widths from `privacy.toml`, dropping unknown keys and clamping to `32..=800`.
pub fn list_column_widths_from(saved: &BTreeMap<String, i32>) -> HashMap<ListColumn, i32> {
    let mut out = HashMap::new();
    for (k, &w) in saved {
        if let Some(col) = ListColumn::from_key(k) {
            out.insert(col, w.clamp(32, 800));
        }
    }
    out
}

/// Convert runtime column widths back to a sorted map for `privacy.toml`.
pub fn list_column_widths_to(widths: &HashMap<ListColumn, i32>) -> BTreeMap<String, i32> {
    widths
        .iter()
        .map(|(&col, &w)| (col.key().to_owned(), w))
        .collect()
}

/// Load clamped single-line list column widths from `privacy.toml`.
pub fn load_list_column_widths() -> HashMap<ListColumn, i32> {
    list_column_widths_from(&load_privacy().list_column_widths)
}

/// Load message preview line count clamped to `0..=3`.
pub fn load_preview_lines() -> u32 {
    load_privacy().preview_lines.min(3)
}
