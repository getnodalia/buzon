// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Outbound queue item model and pure waiting-age classification.

use crate::message::Message;

/// Synthetic folder ID assigned to messages projected from the local Outbox.
pub const OUTBOX_FOLDER_ID: u32 = u32::MAX;

/// Queued outbound message waiting for delivery or scheduled send.
#[derive(Debug, Clone)]
pub struct OutboxItem {
    pub id: u32,
    pub account_id: u32,
    pub from_addr: String,
    pub rcpts: Vec<String>,
    pub recipients: String,
    pub subject: String,
    pub preview: String,
    pub raw: Vec<u8>,
    pub sent_path: Option<String>,
    pub queued_at: i64,
    pub attempts: u32,
    pub last_error: String,
    pub send_at: Option<i64>,
    pub forwards: String,
    pub status: String,
}

/// Pure elapsed-time bucket for formatting an outbox waiting label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitingAge {
    JustNow,
    Minutes(i64),
    AnHour,
    Hours(i64),
    Yesterday,
    Days(i64),
}

/// Classifies elapsed time since `queued_at` relative to `now` (Unix seconds).
pub fn waiting_age(queued_at: i64, now: i64) -> WaitingAge {
    let secs = (now - queued_at).max(0);
    if secs < 90 {
        WaitingAge::JustNow
    } else if secs < 3600 {
        WaitingAge::Minutes(secs / 60)
    } else if secs < 7200 {
        WaitingAge::AnHour
    } else if secs < 86_400 {
        WaitingAge::Hours(secs / 3600)
    } else if secs < 172_800 {
        WaitingAge::Yesterday
    } else {
        WaitingAge::Days(secs / 86_400)
    }
}

impl OutboxItem {
    /// Projects this outbox queue entry into a list-display [`Message`] using caller-provided
    /// localized scheduled/waiting labels.
    pub fn as_message_with(
        &self,
        now: i64,
        scheduled_label: impl FnOnce(i64) -> String,
        waiting_label: impl FnOnce(i64) -> String,
    ) -> Message {
        let from_name = if self.recipients.trim().is_empty() {
            "(no recipients)".to_string()
        } else {
            self.recipients.clone()
        };
        let subject = if self.subject.trim().is_empty() {
            "(no subject)".to_string()
        } else {
            self.subject.clone()
        };
        let preview = if !self.status.is_empty() {
            self.status.clone()
        } else {
            let waiting = match self.send_at {
                Some(at) if at > now => scheduled_label(at),
                _ => waiting_label(self.queued_at),
            };
            let attempts = match self.attempts {
                0 | 1 => String::new(),
                n => format!(" \u{b7} {n} attempts"),
            };
            let reason = if self.last_error.trim().is_empty() {
                self.preview.trim()
            } else {
                self.last_error.trim()
            };
            if reason.is_empty() {
                format!("{waiting}{attempts}")
            } else {
                format!("{waiting}{attempts} \u{b7} {reason}")
            }
        };

        Message {
            id: self.id,
            account_id: self.account_id,
            folder_id: OUTBOX_FOLDER_ID,
            uid: self.id,
            from_name,
            from_addr: self.from_addr.clone(),
            to: self.recipients.clone(),
            subject,
            preview,
            timestamp: self.send_at.unwrap_or(self.queued_at),
            unread: true,
            ..Message::blank()
        }
    }
}
