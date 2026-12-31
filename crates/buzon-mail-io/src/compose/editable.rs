// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Disassembling raw RFC 5322 drafts/outbox messages back into composer fields, and Bcc preservation.

use std::collections::HashSet;

use buzon_models::{Attachment, Importance};
use lettre::message::header::{Bcc, Headers};
use lettre::message::Mailboxes;
use mail_parser::{HeaderValue, Message, MessageParser, MessagePart, PartType};

use crate::compose::recipients::{
    addr_list, format_recipient, mailbox, parse_recipients, unnamed_rcpts,
};
use crate::compose::EditableMessage;

const INLINE_IMAGE_BUDGET: usize = 16 * 1024 * 1024;

/// Prepends a `Bcc:` header block in front of `raw` for saved Sent copies without altering `raw` bytes.
pub fn with_bcc(raw: &[u8], bcc: &str) -> Vec<u8> {
    let mut mailboxes = Mailboxes::new();
    let mut any = false;
    for (name, addr) in parse_recipients(bcc) {
        if let Ok(mb) = mailbox(&name, &addr) {
            mailboxes.push(mb);
            any = true;
        }
    }
    if !any {
        return raw.to_vec();
    }
    let mut headers = Headers::new();
    headers.set(Bcc::from(mailboxes));
    let mut out = headers.to_string().into_bytes();
    out.extend_from_slice(raw);
    out
}

/// Restores stripped envelope `Bcc` recipients onto a queued message's raw bytes.
pub fn queued_with_bcc(raw: &[u8], envelope_rcpts: &[String]) -> Vec<u8> {
    let Some(parsed) = MessageParser::default().parse_headers(raw) else {
        return raw.to_vec();
    };
    let to = addr_list(parsed.to());
    let cc = addr_list(parsed.cc());
    let bcc = addr_list(parsed.bcc());
    let missing = unnamed_rcpts(envelope_rcpts, &[&to, &cc, &bcc]);
    if missing.is_empty() {
        return raw.to_vec();
    }
    with_bcc(raw, &missing.join(", "))
}

fn header_ids(val: &HeaderValue<'_>) -> String {
    let clean = |s: &str| {
        s.split_whitespace()
            .map(|tok| tok.trim_matches(|c| c == '<' || c == '>'))
            .filter(|tok| !tok.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    match val {
        HeaderValue::Text(s) => clean(s),
        HeaderValue::TextList(list) => list
            .iter()
            .map(|s| clean(s))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

fn has_html_part(msg: &Message<'_>) -> bool {
    msg.html_body.iter().any(|&idx| {
        matches!(
            msg.parts.get(idx as usize).map(|p| &p.body),
            Some(PartType::Html(_))
        )
    })
}

/// Disassembles a raw RFC 5322 draft or queued message using caller-provided CID inliner
/// and attachment extractor hooks.
pub fn editable_from_raw_with<'a>(
    raw: &'a [u8],
    envelope_rcpts: &[String],
    inline_cid: impl FnOnce(&str, &[MessagePart<'a>], &mut usize, &mut HashSet<String>) -> String,
    extract_attachments: impl FnOnce(&Message<'a>, &'a [u8]) -> Vec<(Option<String>, Attachment)>,
) -> EditableMessage {
    let Some(parsed) = MessageParser::default().parse(raw) else {
        return EditableMessage::default();
    };

    let from = parsed
        .from()
        .and_then(|a| a.first())
        .and_then(|a| {
            let email = a.address()?.trim();
            if email.is_empty() {
                None
            } else {
                Some(format_recipient(a.name().unwrap_or_default(), email))
            }
        })
        .unwrap_or_default();

    let to = addr_list(parsed.to());
    let cc = addr_list(parsed.cc());
    let header_bcc = addr_list(parsed.bcc());
    let extra_bcc = unnamed_rcpts(envelope_rcpts, &[&to, &cc, &header_bcc]);
    let bcc = match (header_bcc.is_empty(), extra_bcc.is_empty()) {
        (true, true) => String::new(),
        (false, true) => header_bcc,
        (true, false) => extra_bcc.join(", "),
        (false, false) => format!("{header_bcc}, {}", extra_bcc.join(", ")),
    };

    let subject = parsed.subject().unwrap_or_default().to_string();
    let in_reply_to = header_ids(parsed.in_reply_to());
    let references = header_ids(parsed.references());

    let html_present = has_html_part(&parsed);
    let mut embedded: HashSet<String> = HashSet::new();
    let mut body_html = if html_present {
        parsed
            .body_html(0)
            .map(|h| {
                let mut budget = INLINE_IMAGE_BUDGET;
                inline_cid(&h, &parsed.parts, &mut budget, &mut embedded)
            })
            .unwrap_or_default()
    } else {
        String::new()
    };

    if body_html.trim().is_empty() {
        let plain_body = parsed.body_text(0).unwrap_or_default();
        let trimmed = plain_body.trim_end_matches(['\r', '\n']);
        body_html = if trimmed.is_empty() {
            String::new()
        } else {
            format!(
                "<div>{}</div>",
                buzon_formats::html::from_plain_text(trimmed)
            )
        };
    }

    let attachments = extract_attachments(&parsed, raw)
        .into_iter()
        .filter(|(cid, _)| match cid {
            Some(id) => !embedded.contains(id),
            None => true,
        })
        .map(|(_, att)| att)
        .collect();

    let receipt = buzon_formats::receipt::detect(&parsed).is_some();
    let importance = Importance::from_headers(|name| parsed.header_raw(name));

    EditableMessage {
        from,
        to,
        cc,
        bcc,
        subject,
        in_reply_to,
        references,
        body_html,
        attachments,
        receipt,
        importance,
        plain: !html_present,
    }
}
