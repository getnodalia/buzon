// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Core message model, importance levels, tag/label pills, and thread summaries.

use std::collections::HashSet;

use buzon_config::tags::{Tag, TAG_COLORS};

/// Placeholder preview stored for encrypted messages whose plaintext is not cached.
pub const ENCRYPTED_PREVIEW: &str = "\u{1F512}";

/// True when `preview` is the encrypted-message placeholder token.
pub fn preview_is_encrypted(preview: &str) -> bool {
    preview.trim() == ENCRYPTED_PREVIEW
}

/// True when `subject` starts with a reply or forward prefix.
pub fn is_reply_or_forward_subject(subject: &str) -> bool {
    buzon_formats::unsubscribe::is_reply_or_forward_subject(subject)
}

/// Message importance stored in `messages.importance` as `-1`, `0`, or `1`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Importance {
    #[default]
    Normal,
    High,
    Low,
}

impl Importance {
    /// Parses a single `X-Priority`, `Importance`, or `Priority` header value.
    pub fn from_header(name: &str, value: &str) -> Self {
        let normalized = value.trim().to_ascii_lowercase();
        if name.eq_ignore_ascii_case("x-priority") {
            match normalized.chars().next() {
                Some('1' | '2') => Self::High,
                Some('4' | '5') => Self::Low,
                _ => Self::Normal,
            }
        } else {
            let token = normalized
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .next()
                .unwrap_or("");
            match token {
                "high" | "urgent" => Self::High,
                "low" | "non-urgent" => Self::Low,
                _ => Self::Normal,
            }
        }
    }

    /// Evaluates `X-Priority`, `Importance`, and `Priority` in order, returning the first non-normal level.
    pub fn from_headers<'a>(header: impl Fn(&'static str) -> Option<&'a str>) -> Self {
        for name in ["X-Priority", "Importance", "Priority"] {
            if let Some(value) = header(name) {
                let parsed = Self::from_header(name, value);
                if parsed != Self::Normal {
                    return parsed;
                }
            }
        }
        Self::Normal
    }

    /// Encodes importance for SQLite storage (`High = 1`, `Normal = 0`, `Low = -1`).
    pub fn to_i64(self) -> i64 {
        match self {
            Self::Normal => 0,
            Self::High => 1,
            Self::Low => -1,
        }
    }

    /// Decodes a stored SQLite importance value.
    pub fn from_i64(value: i64) -> Self {
        match value {
            1 => Self::High,
            -1 => Self::Low,
            _ => Self::Normal,
        }
    }
}

/// Mail message header/summary row and optional HTML body.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub id: u32,
    pub account_id: u32,
    pub folder_id: u32,
    pub uid: u32,
    pub from_name: String,
    pub from_addr: String,
    pub reply_to: String,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub preview: String,
    pub body: String,
    pub date: String,
    pub timestamp: i64,
    pub unread: bool,
    pub starred: bool,
    pub answered: bool,
    pub forwarded: bool,
    pub keywords: Vec<String>,
    pub has_attachment: bool,
    pub message_id: String,
    pub references: String,
    pub importance: Importance,
    pub due: i64,
    pub labels: Vec<String>,
}

fn label_matches_tag(raw_label: &str, shown_label: &str, tag: &Tag) -> bool {
    tag.keyword.eq_ignore_ascii_case(raw_label) || tag.name.eq_ignore_ascii_case(shown_label)
}

fn decoded_label(raw: &str) -> String {
    buzon_formats::folder_name::decode(raw).replace('\0', " ")
}

fn scrub_string(s: &mut String) {
    if s.contains('\0') {
        *s = s.replace('\0', " ");
    }
}

impl Message {
    /// Creates an empty message with default flags and zeroed identifiers.
    pub fn blank() -> Self {
        Self {
            id: 0,
            account_id: 0,
            folder_id: 0,
            uid: 0,
            from_name: String::new(),
            from_addr: String::new(),
            reply_to: String::new(),
            to: String::new(),
            cc: String::new(),
            bcc: String::new(),
            subject: String::new(),
            preview: String::new(),
            body: String::new(),
            date: String::new(),
            timestamp: 0,
            unread: false,
            starred: false,
            answered: false,
            forwarded: false,
            keywords: Vec::new(),
            has_attachment: false,
            message_id: String::new(),
            references: String::new(),
            importance: Importance::Normal,
            due: 0,
            labels: Vec::new(),
        }
    }

    /// Creates a blank message pre-populated with `(account_id, folder_id, uid)` and `id = uid`.
    pub fn with_ids(account_id: u32, folder_id: u32, uid: u32) -> Self {
        Self {
            id: uid,
            account_id,
            folder_id,
            uid,
            ..Self::blank()
        }
    }

    /// True when `keywords` contains `keyword` (ASCII case-insensitive).
    pub fn has_keyword(&self, keyword: &str) -> bool {
        self.keywords
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(keyword))
    }

    /// Adds or removes `keyword` case-insensitively.
    pub fn set_keyword(&mut self, keyword: &str, add: bool) {
        self.keywords
            .retain(|existing| !existing.eq_ignore_ascii_case(keyword));
        if add {
            self.keywords.push(keyword.to_string());
        }
    }

    /// True when the message carries `tag` via IMAP keywords or matching Gmail labels.
    pub fn has_tag(&self, tag: &Tag) -> bool {
        if self.has_keyword(&tag.keyword) {
            return true;
        }
        self.labels.iter().any(|raw| {
            let shown = decoded_label(raw);
            label_matches_tag(raw, &shown, tag)
        })
    }

    /// Returns all message keywords plus keywords of any `tags` matched via Gmail labels.
    pub fn tag_keywords(&self, tags: &[Tag]) -> Vec<String> {
        let mut out = self.keywords.clone();
        let decoded: Vec<(&str, String)> = self
            .labels
            .iter()
            .map(|raw| (raw.as_str(), decoded_label(raw)))
            .collect();
        for tag in tags {
            let already = out
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&tag.keyword));
            if !already
                && decoded
                    .iter()
                    .any(|(raw, shown)| label_matches_tag(raw, shown, tag))
            {
                out.push(tag.keyword.clone());
            }
        }
        out
    }

    /// Removes `tag` from both `keywords` and matching Gmail `labels`.
    pub fn drop_tag(&mut self, tag: &Tag) {
        self.set_keyword(&tag.keyword, false);
        self.labels.retain(|raw| {
            let shown = decoded_label(raw);
            !label_matches_tag(raw, &shown, tag)
        });
    }

    /// Computes tag and unmatched-label pills in display order.
    pub fn pills<'a>(&self, tags: &'a [Tag]) -> Vec<Pill<'a>> {
        pills(&self.keywords, &self.labels, tags)
    }

    /// Replaces interior NUL bytes with spaces across all displayed text fields.
    pub fn scrub_nuls(&mut self) {
        scrub_string(&mut self.from_name);
        scrub_string(&mut self.from_addr);
        scrub_string(&mut self.reply_to);
        scrub_string(&mut self.to);
        scrub_string(&mut self.cc);
        scrub_string(&mut self.bcc);
        scrub_string(&mut self.subject);
        scrub_string(&mut self.preview);
        scrub_string(&mut self.body);
        scrub_string(&mut self.date);
    }
}

/// Identifies the server folder and UID of an existing draft being edited.
#[derive(Debug, Clone)]
pub struct DraftOrigin {
    pub account_id: u32,
    pub folder_id: u32,
    pub path: String,
    pub uid: u32,
}

/// Tag or unmatched Gmail label rendered as a compact pill on a message row.
#[derive(Debug, Clone, PartialEq)]
pub enum Pill<'a> {
    Tag(&'a Tag),
    Label(String),
}

/// Resolves configured tags first, followed by any remaining unmatched Gmail labels.
pub fn pills<'a>(keywords: &[String], labels: &[String], tags: &'a [Tag]) -> Vec<Pill<'a>> {
    let shown: Vec<String> = labels.iter().map(|raw| decoded_label(raw)).collect();
    let mut matched_label = vec![false; labels.len()];
    let mut out = Vec::new();

    for tag in tags {
        let mut hit = keywords
            .iter()
            .any(|kw| kw.eq_ignore_ascii_case(&tag.keyword));
        for (idx, raw) in labels.iter().enumerate() {
            if label_matches_tag(raw, &shown[idx], tag) {
                matched_label[idx] = true;
                hit = true;
            }
        }
        if hit {
            out.push(Pill::Tag(tag));
        }
    }

    for (idx, label_name) in shown.into_iter().enumerate() {
        if !matched_label[idx] {
            out.push(Pill::Label(label_name));
        }
    }
    out
}

/// Deterministic palette index (`0..TAG_COLORS.len()`) derived via 32-bit FNV-1a.
pub fn label_hue(name: &str) -> usize {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in name.to_lowercase().bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    (hash as usize) % TAG_COLORS.len()
}

/// Latest visible message snapshot in a conversation thread.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadLatest {
    pub from_name: String,
    pub from_addr: String,
    pub preview: String,
    pub timestamp: i64,
    pub date: String,
}

/// Cross-folder summary for a collapsed conversation thread.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadSummary {
    pub count: usize,
    pub latest: Option<ThreadLatest>,
    pub members: Vec<Message>,
}

/// Collects deduplicated non-empty `message_id` and `references` tokens in first-seen order.
pub fn thread_ids<'a>(msgs: impl IntoIterator<Item = &'a Message>) -> Vec<String> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    for msg in msgs {
        if !msg.message_id.is_empty() && seen.insert(msg.message_id.as_str()) {
            out.push(msg.message_id.clone());
        }
        for token in msg.references.split_whitespace() {
            if !token.is_empty() && seen.insert(token) {
                out.push(token.to_string());
            }
        }
    }
    out
}
