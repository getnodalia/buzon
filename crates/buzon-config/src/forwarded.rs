// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Deduplication log of filter-forwarded messages (`filter_forwarded.toml`).

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{config_file, read_toml, save_private_toml};

/// Window (30 days) within which incoming messages are eligible for filter forwarding.
pub const FORWARD_WINDOW_SECS: i64 = 30 * 24 * 3600;

const KEEP_SECS: i64 = 2 * FORWARD_WINDOW_SECS;

#[derive(Serialize, Deserialize)]
struct Entry {
    key: String,
    date: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    queued: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct ForwardedFile {
    #[serde(default)]
    forwards: Vec<Entry>,
}

/// Build the canonical deduplication key `"{account_lower}|{message_ref}|{sorted_to}"`.
pub fn forward_key(account_email: &str, message_ref: &str, to: &[String]) -> String {
    let mut sorted: Vec<String> = to.iter().map(|s| s.to_lowercase()).collect();
    sorted.sort();
    format!(
        "{}|{}|{}",
        account_email.to_lowercase(),
        message_ref,
        sorted.join(",")
    )
}

/// Delivery state recorded for a filter-forwarded message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forwarded {
    Sent,
    Queued,
}

/// In-memory and persisted log of messages forwarded by filter rules.
#[derive(Default)]
pub struct ForwardedLog {
    entries: HashMap<String, (i64, Forwarded)>,
}

fn forwarded_path() -> Option<PathBuf> {
    config_file("filter_forwarded.toml")
}

impl ForwardedLog {
    /// Load `filter_forwarded.toml`, pruning entries older than `now - 60 days`.
    pub fn load_at(now: i64) -> Self {
        let cutoff = now.saturating_sub(KEEP_SECS);
        let file = read_toml::<ForwardedFile>(forwarded_path()).unwrap_or_default();
        let mut entries = HashMap::new();
        for entry in file.forwards {
            if entry.date >= cutoff {
                let state = if entry.queued {
                    Forwarded::Queued
                } else {
                    Forwarded::Sent
                };
                entries.insert(entry.key, (entry.date, state));
            }
        }
        Self { entries }
    }

    /// Look up the recorded forwarding state for `key`.
    pub fn state(&self, key: &str) -> Option<Forwarded> {
        self.entries.get(key).map(|&(_, s)| s)
    }

    /// Record `(key, date, state)` and persist privately if changed, pruning entries older than 60 days.
    pub fn record_at(&mut self, key: String, date: i64, state: Forwarded, now: i64) {
        if self.entries.get(&key) == Some(&(date, state)) {
            return;
        }
        self.entries.insert(key, (date, state));
        let cutoff = now.saturating_sub(KEEP_SECS);
        self.entries.retain(|_, (d, _)| *d >= cutoff);

        let mut forwards: Vec<Entry> = self
            .entries
            .iter()
            .map(|(k, &(d, s))| Entry {
                key: k.clone(),
                date: d,
                queued: s == Forwarded::Queued,
            })
            .collect();
        forwards.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.key.cmp(&b.key)));
        save_private_toml(
            forwarded_path(),
            &ForwardedFile { forwards },
            "forwarded messages",
            true,
        );
    }

    /// Construct a log pre-populated with `Sent` keys (for tests).
    pub fn with_keys(keys: Vec<String>) -> Self {
        let entries = keys
            .into_iter()
            .map(|k| (k, (i64::MAX, Forwarded::Sent)))
            .collect();
        Self { entries }
    }

    /// Construct a log with one `Queued` key (for tests).
    pub fn with_queued(key: String) -> Self {
        let mut entries = HashMap::new();
        entries.insert(key, (i64::MAX, Forwarded::Queued));
        Self { entries }
    }
}
