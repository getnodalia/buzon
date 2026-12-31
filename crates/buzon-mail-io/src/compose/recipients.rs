// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! RFC 5322 recipient list parsing, invisible-character scrubbing, validation, and formatting.

use std::collections::HashSet;

use lettre::message::Mailbox;
use lettre::Address;

use super::BoxError;

fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00ad}'
            | '\u{061c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
    )
}

fn is_nbsp(c: char) -> bool {
    matches!(c, '\u{00a0}' | '\u{2007}' | '\u{202f}')
}

fn clean_address(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| !is_invisible(c))
        .map(|c| if is_nbsp(c) { ' ' } else { c })
        .collect();
    cleaned.trim().to_string()
}

fn unquote_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some(next) => out.push(next),
                    None => out.push('\\'),
                }
            } else {
                out.push(ch);
            }
        }
        out.trim().to_string()
    } else {
        trimmed.trim_matches('"').trim().to_string()
    }
}

/// Splits a comma-separated recipient field into `(display_name, address)` pairs,
/// preserving quoted commas and rejoining unquoted `Last, First <addr>` forms.
pub fn parse_recipients(s: &str) -> Vec<(String, String)> {
    let mut pieces: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut escaped = false;
    let mut angle = false;

    for ch in s.chars() {
        if escaped {
            escaped = false;
            cur.push(ch);
        } else if ch == '\\' && quoted {
            escaped = true;
            cur.push(ch);
        } else if ch == '"' {
            quoted = !quoted;
            cur.push(ch);
        } else if ch == '<' && !quoted {
            angle = true;
            cur.push(ch);
        } else if ch == '>' && !quoted {
            angle = false;
            cur.push(ch);
        } else if ch == ',' && !quoted && !angle {
            pieces.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    pieces.push(cur);

    let mut out = Vec::new();
    let mut carry = String::new();
    for idx in 0..pieces.len() {
        let combined = if carry.is_empty() {
            pieces[idx].trim().to_string()
        } else {
            format!("{carry},{}", pieces[idx]).trim().to_string()
        };
        carry.clear();
        if combined.is_empty() {
            continue;
        }
        let next_has_angle = pieces.get(idx + 1).is_some_and(|next| next.contains('<'));
        if !combined.contains('@') && next_has_angle {
            carry = combined;
            continue;
        }
        match (combined.rfind('<'), combined.rfind('>')) {
            (Some(lt), Some(gt)) if lt < gt => {
                out.push((
                    unquote_name(&combined[..lt]),
                    clean_address(&combined[lt + 1..gt]),
                ));
            }
            _ => out.push((String::new(), clean_address(&combined))),
        }
    }
    out
}

/// Formats `(name, email)` for display and RFC 5322 headers, quoting display names containing specials.
pub fn format_recipient(name: &str, email: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == email {
        return email.to_string();
    }
    const SPECIALS: &str = "()<>[]:;@\\,.\"";
    if trimmed.chars().any(|c| SPECIALS.contains(c)) {
        let escaped = trimmed.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\" <{email}>")
    } else {
        format!("{trimmed} <{email}>")
    }
}

/// Cleans pasted invisible characters and non-breaking spaces from addresses in `field`,
/// returning `Some(cleaned)` only when the result differs from `field.trim()`.
pub fn clean_recipient_field(field: &str) -> Option<String> {
    if !field.chars().any(|c| is_invisible(c) || is_nbsp(c)) {
        return None;
    }
    let clean = parse_recipients(field)
        .into_iter()
        .map(|(name, addr)| format_recipient(&name, &addr))
        .collect::<Vec<_>>()
        .join(", ");
    if clean != field.trim() {
        Some(clean)
    } else {
        None
    }
}

/// Returns the first address in `field` that fails RFC 5322 address parsing.
pub fn invalid_recipient(field: &str) -> Option<String> {
    parse_recipients(field)
        .into_iter()
        .map(|(_, addr)| addr)
        .find(|addr| addr.parse::<Address>().is_err())
}

/// Constructs a `lettre::message::Mailbox` directly from `(name, addr)`, dropping redundant names.
pub fn mailbox(name: &str, addr: &str) -> Result<Mailbox, BoxError> {
    let address: Address = addr
        .parse()
        .map_err(|err| format!("invalid email address {addr:?}: {err}"))?;
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(addr.trim()) {
        Ok(Mailbox::new(None, address))
    } else {
        Ok(Mailbox::new(Some(trimmed.to_string()), address))
    }
}

/// Formats a `mail_parser::Address` header into a comma-separated recipient string.
pub fn addr_list(header: Option<&mail_parser::Address<'_>>) -> String {
    let Some(header) = header else {
        return String::new();
    };
    header
        .iter()
        .filter_map(|addr| {
            let email = addr.address()?.trim();
            if email.is_empty() {
                return None;
            }
            Some(format_recipient(addr.name().unwrap_or_default(), email))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Returns envelope recipients not already listed in any of `named_fields` (case-insensitive).
pub fn unnamed_rcpts(envelope_rcpts: &[String], named_fields: &[&str]) -> Vec<String> {
    let mut listed: HashSet<String> = HashSet::new();
    for field in named_fields {
        for (_, addr) in parse_recipients(field) {
            if !addr.is_empty() {
                listed.insert(addr.to_ascii_lowercase());
            }
        }
    }
    let mut out = Vec::new();
    for rcpt in envelope_rcpts {
        let cleaned = clean_address(rcpt);
        if !cleaned.is_empty() && listed.insert(cleaned.to_ascii_lowercase()) {
            out.push(cleaned);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comma_in_a_name_does_not_split_it() {
        let parsed = parse_recipients(
            r#""Martin, Jason" <j@x.example>, Doe, Jane <jane@x.example>, "A \"B\"" <ab@x.example>, bob, a@x.example,"#,
        );
        assert_eq!(
            parsed,
            vec![
                ("Martin, Jason".into(), "j@x.example".into()),
                ("Doe, Jane".into(), "jane@x.example".into()),
                ("A \"B\"".into(), "ab@x.example".into()),
                (String::new(), "bob".into()),
                (String::new(), "a@x.example".into()),
            ]
        );
    }

    #[test]
    fn formatted_recipients_read_back() {
        let samples = [
            ("Ada Lovelace", "ada@x.example"),
            ("Lovelace, Ada", "ada@x.example"),
            (r#"Ada "The" Lovelace"#, "ada@x.example"),
            (r"Ada \ Lovelace", "ada@x.example"),
            ("", "bare@x.example"),
        ];
        for (name, email) in samples {
            let formatted = format_recipient(name, email);
            assert_eq!(
                parse_recipients(&formatted),
                vec![(name.to_string(), email.to_string())]
            );
        }
    }

    #[test]
    fn pasted_addresses_lose_invisible_characters() {
        let raw = "مریم\u{200c} <\u{200b}maryam\u{200e}@x.example>, \u{feff}\u{00a0}bob@x.example";
        let cleaned = clean_recipient_field(raw).expect("should clean invisible address chars");
        assert!(cleaned.contains("مریم\u{200c}"));
        assert!(cleaned.contains("<maryam@x.example>"));
        assert!(cleaned.contains("bob@x.example"));
        assert_eq!(clean_recipient_field("clean@x.example"), None);
        assert_eq!(invalid_recipient("ok@x.example, bob@"), Some("bob@".into()));
        assert_eq!(
            invalid_recipient("ann example.com"),
            Some("ann example.com".into())
        );
    }

    #[test]
    fn mailbox_quotes_display_names_that_are_not_atoms() {
        for name in ["José García", "Doe, Jane", "Dr. Who", "not@an.addr"] {
            let mb = mailbox(name, "user@x.example").unwrap();
            assert_eq!(mb.name.as_deref(), Some(name));
        }
    }

    #[test]
    fn mailbox_drops_a_name_that_merely_repeats_the_address() {
        let mb = mailbox("User@X.Example", "user@x.example").unwrap();
        assert_eq!(mb.name, None);
    }
}
