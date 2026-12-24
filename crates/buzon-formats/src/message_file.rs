// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Whole messages kept as files: `.eml` (RFC 5322 as it is) and Outlook's
//! `.msg`. How one is recognised, and what one is called.

use std::path::Path;

/// How every OLE compound file starts, which is what a `.msg` is ([MS-CFB]).
const COMPOUND_FILE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
/// How much of a file without a suffix is read looking for headers.
const HEAD: usize = 16 * 1024;
/// The longest file name made from a subject, in characters, suffix aside.
const STEM: usize = 80;

fn extension(name: &str) -> Option<&str> {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
}

/// Whether the name ends in `.eml` or `.msg`.
pub fn has_message_suffix(name: &str) -> bool {
    extension(name).is_some_and(|e| e.eq_ignore_ascii_case("eml") || e.eq_ignore_ascii_case("msg"))
}

/// Whether a file is a message: by its suffix, or, when it has none, by
/// starting like one. A `.msg` must also really be a compound file.
pub fn is_message(name: &str, data: &[u8]) -> bool {
    match extension(name) {
        Some(e) if e.eq_ignore_ascii_case("eml") => true,
        Some(e) if e.eq_ignore_ascii_case("msg") => data.starts_with(&COMPOUND_FILE),
        Some(_) => false,
        None => starts_with_headers(data),
    }
}

/// A header block (RFC 5322 §2.2) with a `From` and at least one field more.
/// Values are not decoded: real mail carries 8-bit ones.
fn starts_with_headers(data: &[u8]) -> bool {
    let head = &data[..data.len().min(HEAD)];
    let mut fields = 0;
    let mut from = false;
    let mut lines = head.split(|&b| b == b'\n').peekable();
    while let Some(line) = lines.next() {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        match line.first() {
            None => break,
            Some(b' ' | b'\t') if fields > 0 => continue,
            Some(_) => {}
        }
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            // What was read may stop before a field reaches its colon.
            if data.len() >= HEAD && lines.peek().is_none() {
                break;
            }
            return false;
        };
        let name = &line[..colon];
        if name.is_empty() || !name.iter().all(u8::is_ascii_graphic) {
            return false;
        }
        fields += 1;
        from |= name.eq_ignore_ascii_case(b"From");
    }
    from && fields > 1
}

/// Whether a MIME type is a message carried inside another (RFC 2046 §5.2.1,
/// RFC 6532).
pub fn is_message_type(ty: &str, subtype: &str) -> bool {
    ty.eq_ignore_ascii_case("message")
        && (subtype.eq_ignore_ascii_case("rfc822") || subtype.eq_ignore_ascii_case("global"))
}

/// A subject made safe to name a file with; empty if nothing is left of it.
fn stem(subject: &str) -> String {
    let safe: String = subject
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    safe.trim().trim_matches('.').chars().take(STEM).collect()
}

/// The `.eml` name a message with that subject is saved under.
pub fn eml_file_name(subject: &str) -> String {
    let stem = stem(subject);
    let stem = if stem.is_empty() { "message" } else { &stem };
    format!("{stem}.eml")
}

/// The name of an attached message: the one it was sent with, made to end as a
/// message, or else its subject, or else its place among the attachments.
pub fn attached_message_name(given: Option<&str>, subject: Option<&str>, number: usize) -> String {
    if let Some(name) = given.map(str::trim).filter(|name| !name.is_empty()) {
        return if has_message_suffix(name) {
            name.to_string()
        } else {
            format!("{name}.eml")
        };
    }
    match subject.map(stem).filter(|stem| !stem.is_empty()) {
        Some(stem) => format!("{stem}.eml"),
        None => format!("attachment-{number}.eml"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suffix_or_a_header_block_makes_a_message() {
        assert!(is_message("a.EML", b"anything"));
        assert!(is_message("a.msg", &COMPOUND_FILE));
        assert!(!is_message("a.msg", b"From: a\nTo: b\n"));
        assert!(!is_message("a.txt", b"From: a\nTo: b\n"));
        assert!(is_message("mail", b"From: Jos\xe9\nTo: b\n"));
        for headers in ["From: a\r\nTo: b\r\n\r\nbody", "X-A: 1\nfrom:a\n more\n"] {
            assert!(is_message("mail", headers.as_bytes()), "{headers:?}");
        }
        for other in [
            "From: a\r\n\r\nbody",
            "To: b\nDate: d\n",
            "From a@b today\nFrom: a\nTo: b\n",
            "From: a\nnot a field\n",
            " From: a\nTo: b\n",
            "\nFrom: a\nTo: b\n",
        ] {
            assert!(!is_message("mail", other.as_bytes()), "{other:?}");
        }
    }

    #[test]
    fn names_are_safe_and_end_in_eml() {
        assert_eq!(eml_file_name("Re: a/b\tc"), "Re- a-b-c.eml");
        assert_eq!(eml_file_name(" .. "), "message.eml");
        assert_eq!(eml_file_name(&"é".repeat(100)).chars().count(), STEM + 4);
        assert_eq!(attached_message_name(Some(" a.MSG "), None, 1), "a.MSG");
        assert_eq!(attached_message_name(Some("a.txt"), None, 1), "a.txt.eml");
        assert_eq!(attached_message_name(Some(" "), Some("Hi"), 1), "Hi.eml");
        assert_eq!(
            attached_message_name(None, Some("."), 3),
            "attachment-3.eml"
        );
    }

    #[test]
    fn only_whole_messages_are_message_types() {
        assert!(is_message_type("Message", "RFC822"));
        assert!(is_message_type("message", "global"));
        assert!(!is_message_type("message", "delivery-status"));
    }
}
