// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Read-receipt tracking state for sent messages.

use std::collections::{HashMap, HashSet};

/// Tracks sent messages that requested a read receipt and any returned read confirmations.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ReceiptMarks {
    pub asked: HashSet<String>,
    pub read: HashMap<String, Vec<(String, i64)>>,
}

/// Resolved read-receipt indicator displayed on a message row or banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptMark {
    pub read: bool,
    pub tooltip: String,
}

/// Pure status lookup result for a message's read receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptStatus<'a> {
    Pending,
    Read(&'a [(String, i64)]),
}

impl ReceiptMarks {
    /// Looks up the receipt status of `message_id` (matched case-insensitively).
    pub fn status_of(&self, message_id: &str) -> Option<ReceiptStatus<'_>> {
        if message_id.is_empty() || (self.asked.is_empty() && self.read.is_empty()) {
            return None;
        }
        let key = message_id.to_lowercase();
        if let Some(readers) = self.read.get(&key) {
            if !readers.is_empty() {
                return Some(ReceiptStatus::Read(readers.as_slice()));
            }
        }
        if self.asked.contains(&key) {
            return Some(ReceiptStatus::Pending);
        }
        None
    }
}
