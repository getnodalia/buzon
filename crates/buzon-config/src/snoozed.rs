// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Snoozed message schedule persistence (`snoozed.toml`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{config_file, read_toml, save_plain_toml};

/// Single snoozed message entry (`[[snoozed]]` in `snoozed.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snooze {
    pub account: String,
    pub message_id: String,
    pub until: i64,
    pub at: i64,
    pub folder: String,
    pub path: String,
    #[serde(default)]
    pub subject: String,
}

/// Top-level `snoozed.toml` document.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SnoozedFile {
    #[serde(default)]
    pub snoozed: Vec<Snooze>,
}

fn snoozed_path() -> Option<PathBuf> {
    config_file("snoozed.toml")
}

/// Load snoozed messages from `snoozed.toml`.
pub fn load_snoozed() -> Vec<Snooze> {
    read_toml::<SnoozedFile>(snoozed_path())
        .unwrap_or_default()
        .snoozed
}

/// Save snoozed messages to `snoozed.toml`.
pub fn save_snoozed(snoozed: &[Snooze]) {
    save_plain_toml(
        snoozed_path(),
        &SnoozedFile {
            snoozed: snoozed.to_vec(),
        },
    );
}
