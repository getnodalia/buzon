// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Plain one-line startup files read before GTK/TOML initialization
//! (`language`, `renderer`, `cache-encryption`).

use std::fs;
use std::path::PathBuf;

use crate::config_file;

fn read_line_file(path: Option<PathBuf>) -> String {
    let Some(path) = path else {
        return String::new();
    };
    fs::read_to_string(path)
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

fn write_line_file(path: Option<PathBuf>, value: &str) {
    let Some(path) = path else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        let _ = fs::remove_file(&path);
    } else {
        let _ = fs::write(&path, format!("{trimmed}\n"));
    }
}

/// Read the UI language override from `~/.config/buzon/language`.
pub fn load_language() -> String {
    read_line_file(config_file("language"))
}

/// Write or clear the UI language override file.
pub fn save_language(lang: &str) {
    write_line_file(config_file("language"), lang);
}

/// Read the GSK renderer override from `~/.config/buzon/renderer`.
pub fn load_renderer() -> String {
    read_line_file(config_file("renderer"))
}

/// Write or clear the GSK renderer override file.
pub fn save_renderer(renderer: &str) {
    write_line_file(config_file("renderer"), renderer);
}

/// True when `~/.config/buzon/cache-encryption` contains `"on"`.
pub fn cache_encrypted() -> bool {
    read_line_file(config_file("cache-encryption")) == "on"
}

/// Enable or disable `~/.config/buzon/cache-encryption`.
pub fn save_cache_encrypted(on: bool) {
    write_line_file(config_file("cache-encryption"), if on { "on" } else { "" });
}
