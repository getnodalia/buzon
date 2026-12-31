// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Remembered UI state (`state.toml`): pane sizes, last view, recent fonts,
//! gallery/drawer state, fetch modes, and merge rate.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{config_file, default_on, read_toml, save_plain_toml};

static STATE_LOCK: Mutex<()> = Mutex::new(());

fn default_drawer_height() -> i32 {
    160
}

/// Default thumbnail width in the attachment gallery (`230`).
pub fn default_gallery_thumb_width() -> i32 {
    230
}

/// Default message list pane width (`350`).
pub fn default_list_pane_width() -> i32 {
    350
}

fn default_list_pane_height() -> i32 {
    320
}

fn default_contacts_pane_width() -> i32 {
    280
}

fn default_about_height() -> i32 {
    740
}

fn default_merge_count() -> u32 {
    30
}

/// Mail-merge send rate limit configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct MergeRate {
    #[serde(default)]
    pub on: bool,
    #[serde(default = "default_merge_count")]
    pub count: u32,
    #[serde(default)]
    pub per_hour: bool,
}

impl Default for MergeRate {
    fn default() -> Self {
        Self {
            on: false,
            count: 30,
            per_hour: false,
        }
    }
}

impl MergeRate {
    /// Serde skip helper: true when equal to [`Self::default`].
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Delay between consecutive merged messages, or `None` when unlimited.
    pub fn interval(&self) -> Option<Duration> {
        if !self.on || self.count == 0 {
            return None;
        }
        let span = if self.per_hour { 3600.0 } else { 60.0 };
        Some(Duration::from_secs_f64(span / f64::from(self.count)))
    }
}

/// Recently chosen composer font entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct RecentFont {
    pub name: String,
    #[serde(default)]
    pub mono: bool,
}

/// Last opened folder/view identifier.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct LastView {
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub path: String,
}

/// Attachment drawer layout snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawerState {
    pub height: i32,
    pub collapsed: bool,
    pub thumb: i32,
    pub list_view: bool,
    pub sort_desc: bool,
}

impl Default for DrawerState {
    fn default() -> Self {
        Self {
            height: 160,
            collapsed: false,
            thumb: 56,
            list_view: false,
            sort_desc: false,
        }
    }
}

/// Persisted UI state (`state.toml`).
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct StateFile {
    #[serde(default)]
    pub mint_keyring_help_dismissed: bool,
    #[serde(default)]
    pub drawer_collapsed: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fetch_modes: BTreeMap<String, String>,
    #[serde(default = "default_drawer_height")]
    pub drawer_height: i32,
    #[serde(default)]
    pub drawer_list_view: bool,
    #[serde(default)]
    pub drawer_sort_desc: bool,
    #[serde(default)]
    pub gallery_table_view: bool,
    #[serde(default = "default_gallery_thumb_width")]
    pub gallery_thumb_width: i32,
    #[serde(default)]
    pub gallery_sort: u32,
    #[serde(default = "default_on")]
    pub gallery_archive: bool,
    #[serde(default = "default_on")]
    pub gallery_other: bool,
    #[serde(default)]
    pub gallery_folders: Vec<String>,
    #[serde(default = "default_list_pane_width")]
    pub list_pane_width: i32,
    #[serde(default = "default_list_pane_height")]
    pub list_pane_height: i32,
    #[serde(default)]
    pub list_pane_width_share: f64,
    #[serde(default)]
    pub list_pane_height_share: f64,
    #[serde(default = "default_contacts_pane_width")]
    pub contacts_pane_width: i32,
    #[serde(default = "default_about_height")]
    pub about_height: i32,
    #[serde(default)]
    pub split_reply_height: i32,
    #[serde(default)]
    pub wizard_completed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_font_fallback: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_view: Option<LastView>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_account: String,
    #[serde(default)]
    pub app_icon_generation: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_icon: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unread_seen: BTreeMap<String, u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_fonts: Vec<RecentFont>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_calendar: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_task_list: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_event_alarms: Vec<u32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub merge_file: String,
    #[serde(default, skip_serializing_if = "MergeRate::is_default")]
    pub merge_rate: MergeRate,
}

/// Path to `state.toml`.
pub fn state_path() -> Option<PathBuf> {
    config_file("state.toml")
}

fn load_state() -> StateFile {
    read_toml::<StateFile>(state_path())
        .unwrap_or_else(|| toml::from_str::<StateFile>("").ok().unwrap_or_default())
}

fn edit_state(change: impl FnOnce(&mut StateFile) -> bool) {
    let _guard = STATE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut state = load_state();
    if change(&mut state) {
        save_plain_toml(state_path(), &state);
    }
}

/// Load up to 5 recently used composer fonts.
pub fn load_recent_fonts() -> Vec<RecentFont> {
    load_state().recent_fonts
}

/// Prepend `font` to recent fonts (deduplicating case-insensitively and capping at 5).
pub fn note_recent_font(font: RecentFont) {
    edit_state(|s| {
        s.recent_fonts
            .retain(|existing| !existing.name.eq_ignore_ascii_case(&font.name));
        s.recent_fonts.insert(0, font);
        s.recent_fonts.truncate(5);
        true
    });
}

/// Load the last chosen calendar or task-list UID.
pub fn load_calendar_choice(task: bool) -> String {
    let s = load_state();
    if task {
        s.last_task_list
    } else {
        s.last_calendar
    }
}

/// Save the last chosen calendar or task-list UID.
pub fn save_calendar_choice(task: bool, uid: &str) {
    edit_state(|s| {
        let slot = if task {
            &mut s.last_task_list
        } else {
            &mut s.last_calendar
        };
        if slot == uid {
            return false;
        }
        *slot = uid.to_owned();
        true
    });
}

/// Load the last chosen mail-merge CSV file if it still exists on disk.
pub fn load_merge_file() -> Option<PathBuf> {
    let raw = load_state().merge_file;
    if raw.is_empty() {
        return None;
    }
    let path = PathBuf::from(raw);
    path.is_file().then_some(path)
}

/// Save the last chosen mail-merge CSV file path.
pub fn save_merge_file(path: &Path) {
    let rendered = path.to_string_lossy().into_owned();
    edit_state(|s| {
        if s.merge_file == rendered {
            return false;
        }
        s.merge_file = rendered;
        true
    });
}

/// Load the remembered mail-merge rate limit.
pub fn load_merge_rate() -> MergeRate {
    load_state().merge_rate
}

/// Save the remembered mail-merge rate limit.
pub fn save_merge_rate(rate: MergeRate) {
    edit_state(|s| {
        if s.merge_rate == rate {
            return false;
        }
        s.merge_rate = rate;
        true
    });
}

/// Load remembered calendar event reminder offsets (in minutes).
pub fn load_event_alarms() -> Vec<u32> {
    load_state().last_event_alarms
}

/// Save remembered calendar event reminder offsets.
pub fn save_event_alarms(alarms: &[u32]) {
    edit_state(|s| {
        if s.last_event_alarms == alarms {
            return false;
        }
        s.last_event_alarms = alarms.to_vec();
        true
    });
}

/// Load per-folder last-seen unread counts.
pub fn load_unread_seen() -> BTreeMap<String, u32> {
    load_state().unread_seen
}

/// Save per-folder last-seen unread counts.
pub fn save_unread_seen(seen: &BTreeMap<String, u32>) {
    edit_state(|s| {
        if &s.unread_seen == seen {
            return false;
        }
        s.unread_seen = seen.clone();
        true
    });
}

/// Load `(last_view, last_account)`.
pub fn load_last_view() -> (Option<LastView>, String) {
    let s = load_state();
    (s.last_view, s.last_account)
}

/// Save `view` as the last opened view, updating `last_account` when `view.email` is non-empty.
pub fn save_last_view(view: LastView) {
    edit_state(|s| {
        let new_account = if view.email.is_empty() {
            s.last_account.clone()
        } else {
            view.email.clone()
        };
        let new_view = Some(view);
        if s.last_view == new_view && s.last_account == new_account {
            return false;
        }
        s.last_view = new_view;
        s.last_account = new_account;
        true
    });
}

/// True when the first-run setup wizard has been completed.
pub fn wizard_completed() -> bool {
    load_state().wizard_completed
}

/// Mark the first-run setup wizard as completed.
pub fn mark_wizard_completed() {
    edit_state(|s| {
        if s.wizard_completed {
            return false;
        }
        s.wizard_completed = true;
        true
    });
}

/// Load remembered web-font fallback runtime identifier.
pub fn load_web_font_fallback() -> Option<String> {
    load_state().web_font_fallback.filter(|v| !v.is_empty())
}

/// Save or clear the web-font fallback runtime identifier.
pub fn save_web_font_fallback(runtime: Option<&str>) {
    let next = runtime.filter(|v| !v.is_empty()).map(str::to_owned);
    edit_state(|s| {
        if s.web_font_fallback == next {
            return false;
        }
        s.web_font_fallback = next;
        true
    });
}

/// Load the selected custom application icon ID.
pub fn load_app_icon() -> Option<String> {
    load_state().app_icon.filter(|v| !v.is_empty())
}

/// Load the application icon generation counter.
pub fn load_app_icon_generation() -> u32 {
    load_state().app_icon_generation
}

/// Save the application icon generation counter.
pub fn save_app_icon_generation(generation: u32) {
    edit_state(|s| {
        if s.app_icon_generation == generation {
            return false;
        }
        s.app_icon_generation = generation;
        true
    });
}

/// Save the selected custom application icon ID.
pub fn save_app_icon(id: &str) {
    let next = (!id.is_empty()).then(|| id.to_owned());
    edit_state(|s| {
        if s.app_icon == next {
            return false;
        }
        s.app_icon = next;
        true
    });
}

/// True when the Linux Mint keyring help banner was dismissed.
pub fn mint_keyring_help_dismissed() -> bool {
    load_state().mint_keyring_help_dismissed
}

/// Record that the Linux Mint keyring help banner was dismissed.
pub fn dismiss_mint_keyring_help() {
    edit_state(|s| {
        if s.mint_keyring_help_dismissed {
            return false;
        }
        s.mint_keyring_help_dismissed = true;
        true
    });
}

/// Load the attachment drawer state with height clamped to `96..=4000` and fixed thumb `56`.
pub fn load_drawer_state() -> DrawerState {
    let s = load_state();
    DrawerState {
        height: s.drawer_height.clamp(96, 4000),
        collapsed: s.drawer_collapsed,
        thumb: 56,
        list_view: s.drawer_list_view,
        sort_desc: s.drawer_sort_desc,
    }
}

/// Save whether the attachment drawer is collapsed.
pub fn save_drawer_collapsed(collapsed: bool) {
    edit_state(|s| {
        if s.drawer_collapsed == collapsed {
            return false;
        }
        s.drawer_collapsed = collapsed;
        true
    });
}

/// Save attachment drawer height clamped to `96..=4000`.
pub fn save_drawer_height(height: i32) {
    let clamped = height.clamp(96, 4000);
    edit_state(|s| {
        if s.drawer_height == clamped {
            return false;
        }
        s.drawer_height = clamped;
        true
    });
}

/// Save whether the attachment drawer uses list view.
pub fn save_drawer_list_view(list_view: bool) {
    edit_state(|s| {
        if s.drawer_list_view == list_view {
            return false;
        }
        s.drawer_list_view = list_view;
        true
    });
}

/// Save whether the attachment drawer sorts descending.
pub fn save_drawer_sort_desc(sort_desc: bool) {
    edit_state(|s| {
        if s.drawer_sort_desc == sort_desc {
            return false;
        }
        s.drawer_sort_desc = sort_desc;
        true
    });
}

/// Decode a stored fetch-mode tag into `(use_envelope, previews_rejected)`.
pub fn fetch_mode_from_name(name: Option<&str>) -> (bool, bool) {
    match name {
        Some("headers") => (false, false),
        Some("no-previews") => (true, true),
        Some("headers-no-previews") => (false, true),
        _ => (true, false),
    }
}

/// Encode `(use_envelope, previews_rejected)` into its stored fetch-mode tag (`None` for default).
pub fn fetch_mode_name(use_envelope: bool, previews_rejected: bool) -> Option<&'static str> {
    match (use_envelope, previews_rejected) {
        (true, false) => None,
        (false, false) => Some("headers"),
        (true, true) => Some("no-previews"),
        (false, true) => Some("headers-no-previews"),
    }
}

/// Load remembered IMAP fetch mode for `email`.
pub fn load_fetch_mode(email: &str) -> (bool, bool) {
    let key = email.to_ascii_lowercase();
    let s = load_state();
    fetch_mode_from_name(s.fetch_modes.get(&key).map(String::as_str))
}

/// Save or clear the remembered IMAP fetch mode for `email`.
pub fn save_fetch_mode(email: &str, use_envelope: bool, previews_rejected: bool) {
    let key = email.to_ascii_lowercase();
    let next = fetch_mode_name(use_envelope, previews_rejected).map(str::to_owned);
    edit_state(|s| {
        if s.fetch_modes.get(&key) == next.as_ref() {
            return false;
        }
        match next {
            Some(val) => {
                s.fetch_modes.insert(key, val);
            }
            None => {
                s.fetch_modes.remove(&key);
            }
        }
        true
    });
}

/// Load attachment gallery view tuple `(table_view, thumb_width.clamp(140, 380), sort)`.
pub fn load_gallery_view() -> (bool, i32, u32) {
    let s = load_state();
    (
        s.gallery_table_view,
        s.gallery_thumb_width.clamp(140, 380),
        s.gallery_sort,
    )
}

/// Save whether the attachment gallery uses table view.
pub fn save_gallery_table_view(table_view: bool) {
    edit_state(|s| {
        if s.gallery_table_view == table_view {
            return false;
        }
        s.gallery_table_view = table_view;
        true
    });
}

/// Save attachment gallery thumbnail width (saved unclamped; clamped on load).
pub fn save_gallery_thumb_width(width: i32) {
    edit_state(|s| {
        if s.gallery_thumb_width == width {
            return false;
        }
        s.gallery_thumb_width = width;
        true
    });
}

/// Save attachment gallery sort mode index.
pub fn save_gallery_sort(sort: u32) {
    edit_state(|s| {
        if s.gallery_sort == sort {
            return false;
        }
        s.gallery_sort = sort;
        true
    });
}

/// Encode a gallery folder entry as `"{id}\t{path}\t{0|1}"`.
pub fn encode_gallery_folder(id: u32, path: &str, on: bool) -> String {
    format!("{id}\t{path}\t{}", u8::from(on))
}

/// Decode a tab-delimited gallery folder entry into `(account_id, path, enabled)`.
pub fn decode_gallery_folder(entry: &str) -> Option<(u32, String, bool)> {
    let mut parts = entry.splitn(3, '\t');
    let id = parts.next()?.parse::<u32>().ok()?;
    let path = parts.next()?;
    if path.is_empty() {
        return None;
    }
    let on = parts.next()? == "1";
    Some((id, path.to_owned(), on))
}

/// Load attachment gallery scope `(archive, other, folders)`.
pub fn load_gallery_scope() -> (bool, bool, Vec<(u32, String, bool)>) {
    let s = load_state();
    let folders = s
        .gallery_folders
        .iter()
        .filter_map(|e| decode_gallery_folder(e))
        .collect();
    (s.gallery_archive, s.gallery_other, folders)
}

/// Save attachment gallery scope.
pub fn save_gallery_scope(archive: bool, other: bool, folders: &[(u32, String, bool)]) {
    let encoded: Vec<String> = folders
        .iter()
        .map(|(id, path, on)| encode_gallery_folder(*id, path, *on))
        .collect();
    edit_state(|s| {
        if s.gallery_archive == archive && s.gallery_other == other && s.gallery_folders == encoded
        {
            return false;
        }
        s.gallery_archive = archive;
        s.gallery_other = other;
        s.gallery_folders = encoded;
        true
    });
}

/// Load split-reply pane height (`0` stays `0`, otherwise clamped to `220..=4000`).
pub fn load_split_reply_height() -> i32 {
    let h = load_state().split_reply_height;
    if h == 0 {
        0
    } else {
        h.clamp(220, 4000)
    }
}

/// Save split-reply pane height clamped to `220..=4000`.
pub fn save_split_reply_height(height: i32) {
    let clamped = height.clamp(220, 4000);
    edit_state(|s| {
        if s.split_reply_height == clamped {
            return false;
        }
        s.split_reply_height = clamped;
        true
    });
}

/// Load About dialog height clamped to `400..=4000`.
pub fn load_about_height() -> i32 {
    load_state().about_height.clamp(400, 4000)
}

/// Save About dialog height clamped to `400..=4000`.
pub fn save_about_height(height: i32) {
    let clamped = height.clamp(400, 4000);
    edit_state(|s| {
        if s.about_height == clamped {
            return false;
        }
        s.about_height = clamped;
        true
    });
}

/// Load message list pane width clamped to `290..=4000`.
pub fn load_list_pane_width() -> i32 {
    load_state().list_pane_width.clamp(290, 4000)
}

/// Load message list pane height clamped to `120..=4000`.
pub fn load_list_pane_height() -> i32 {
    load_state().list_pane_height.clamp(120, 4000)
}

/// Validate a pane proportion share in `0.05..=0.95` (out-of-range or NaN becomes `0.0`).
pub fn list_share(value: f64) -> f64 {
    if (0.05..=0.95).contains(&value) {
        value
    } else {
        0.0
    }
}

/// Load validated `(width_share, height_share)` for the message list pane.
pub fn load_list_pane_shares() -> (f64, f64) {
    let s = load_state();
    (
        list_share(s.list_pane_width_share),
        list_share(s.list_pane_height_share),
    )
}

/// Save clamped message list pane dimensions and validated shares.
pub fn save_list_split(width: i32, height: i32, width_share: f64, height_share: f64) {
    let w = width.clamp(290, 4000);
    let h = height.clamp(120, 4000);
    let ws = list_share(width_share);
    let hs = list_share(height_share);
    edit_state(|s| {
        if s.list_pane_width == w
            && s.list_pane_height == h
            && s.list_pane_width_share == ws
            && s.list_pane_height_share == hs
        {
            return false;
        }
        s.list_pane_width = w;
        s.list_pane_height = h;
        s.list_pane_width_share = ws;
        s.list_pane_height_share = hs;
        true
    });
}

/// Load contacts pane width clamped to `280..=4000`.
pub fn load_contacts_pane_width() -> i32 {
    load_state().contacts_pane_width.clamp(280, 4000)
}

/// Save contacts pane width clamped to `280..=4000`.
pub fn save_contacts_pane_width(width: i32) {
    let clamped = width.clamp(280, 4000);
    edit_state(|s| {
        if s.contacts_pane_width == clamped {
            return false;
        }
        s.contacts_pane_width = clamped;
        true
    });
}
