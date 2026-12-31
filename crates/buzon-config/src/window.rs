// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Sidebar expansion/ordering state (`sidebar.toml`) and window geometry (`window.toml`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{config_file, default_on, read_toml, save_plain_toml, save_private_toml};

/// Alias matching bundle serialization naming.
pub type SidebarFile = SidebarState;

/// Persisted sidebar tree expansion, ordering, and favorites (`sidebar.toml`).
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct SidebarState {
    #[serde(default)]
    pub order: Vec<String>,
    #[serde(default)]
    pub collapsed: Vec<String>,
    #[serde(default)]
    pub folders_expanded: Vec<String>,
    #[serde(default)]
    pub icon_only: bool,
    #[serde(default)]
    pub tree_collapsed: Vec<String>,
    #[serde(default)]
    pub folder_order: Vec<String>,
    #[serde(default = "default_on")]
    pub unified_expanded: bool,
    #[serde(default = "default_on")]
    pub filtered_expanded: bool,
    #[serde(default = "default_on")]
    pub tags_expanded: bool,
    #[serde(default)]
    pub starred_expanded: bool,
    #[serde(default)]
    pub sent_expanded: bool,
    #[serde(default)]
    pub drafts_expanded: bool,
    #[serde(default)]
    pub archive_expanded: bool,
    #[serde(default)]
    pub junk_expanded: bool,
    #[serde(default)]
    pub trash_expanded: bool,
    #[serde(default)]
    pub snoozed_expanded: bool,
    #[serde(default)]
    pub favorites: Vec<String>,
    #[serde(default = "default_on")]
    pub favorites_expanded: bool,
    #[serde(default = "default_on")]
    pub smart_expanded: bool,
    #[serde(default)]
    pub contacts_expanded: bool,
    #[serde(default)]
    pub contacts_folded: Vec<String>,
    #[serde(default)]
    pub filtered_expanded_accounts: Vec<String>,
    #[serde(default)]
    pub tags_expanded_accounts: Vec<String>,
}

/// Path to `sidebar.toml`.
pub fn sidebar_path() -> Option<PathBuf> {
    config_file("sidebar.toml")
}

/// Load `sidebar.toml`, defaulting to `SidebarState::default()`.
pub fn load_sidebar_state() -> SidebarState {
    read_toml::<SidebarState>(sidebar_path()).unwrap_or_default()
}

/// Save `sidebar.toml` with private permissions.
pub fn save_sidebar_state(state: &SidebarState) {
    save_private_toml(sidebar_path(), state, "sidebar state", true);
}

/// Persisted main window size and maximized flag (`window.toml`).
#[derive(Debug, Deserialize, Serialize)]
pub struct WindowFile {
    pub width: i32,
    pub height: i32,
    #[serde(default)]
    pub maximized: bool,
}

impl Default for WindowFile {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 840,
            maximized: false,
        }
    }
}

/// Path to `window.toml`.
pub fn window_path() -> Option<PathBuf> {
    config_file("window.toml")
}

/// Load validated `(width, height, maximized)` from `window.toml`.
pub fn load_window_state() -> (i32, i32, bool) {
    let file = read_toml::<WindowFile>(window_path()).unwrap_or_default();
    let width = if file.width >= 360 { file.width } else { 1280 };
    let height = if file.height >= 300 { file.height } else { 840 };
    (width, height, file.maximized)
}

/// Save main window geometry to `window.toml`.
pub fn save_window_state(width: i32, height: i32, maximized: bool) {
    save_plain_toml(
        window_path(),
        &WindowFile {
            width,
            height,
            maximized,
        },
    );
}
