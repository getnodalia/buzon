// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! `text/plain; format=flowed` (RFC 3676): text sent in short lines, where a
//! line ending in a space continues on the next one.

use mail_parser::{MessagePart, MimeHeaders};

/// Whether the part is flowed text, and if so whether it asks for `DelSp`
/// (the trailing space only marks the break and is not part of the text).
pub fn flowed_params(part: &MessagePart<'_>) -> Option<bool> {
    let content = part.content_type()?;
    let is = |value: Option<&str>, expected: &str| {
        value.is_some_and(|v| v.eq_ignore_ascii_case(expected))
    };
    let plain = is(Some(content.ctype()), "text") && is(content.subtype(), "plain");
    (plain && is(content.attribute("format"), "flowed"))
        .then(|| is(content.attribute("delsp"), "yes"))
}

/// The signature separator, which ends in a space but is never joined.
const SIGNATURE: &str = "-- ";

/// The text with its soft line breaks joined. Quoted lines keep one `>` per
/// level and are only joined to lines quoted as deeply.
pub fn unflow(text: &str, delsp: bool) -> String {
    let mut out = String::with_capacity(text.len());
    // The paragraph still open, and how deeply it is quoted.
    let mut open: Option<(usize, String)> = None;
    for line in text.lines() {
        let content = line.trim_start_matches('>');
        let depth = line.len() - content.len();
        // Space-stuffing: one leading space protects `>`, "From " and spaces.
        let content = content.strip_prefix(' ').unwrap_or(content);
        let signature = content == SIGNATURE;
        let flows = !signature && content.ends_with(' ');
        let content = match content.strip_suffix(' ') {
            Some(shorter) if flows && delsp => shorter,
            _ => content,
        };

        let mut paragraph = match open.take() {
            Some((d, so_far)) if d == depth && !signature => so_far,
            Some((d, so_far)) => {
                push_line(&mut out, d, &so_far);
                String::new()
            }
            None => String::new(),
        };
        paragraph.push_str(content);
        if flows {
            open = Some((depth, paragraph));
        } else {
            push_line(&mut out, depth, &paragraph);
        }
    }
    if let Some((depth, paragraph)) = open {
        push_line(&mut out, depth, &paragraph);
    }
    if !text.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    out
}

fn push_line(out: &mut String, depth: usize, content: &str) {
    for _ in 0..depth {
        out.push('>');
    }
    if depth > 0 && !content.is_empty() {
        out.push(' ');
    }
    out.push_str(content);
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail_parser::MessageParser;

    #[test]
    fn soft_breaks_are_joined() {
        assert_eq!(
            unflow("one \ntwo \nthree\nfour\n", false),
            "one two three\nfour\n"
        );
    }

    #[test]
    fn delsp_drops_the_marking_space() {
        assert_eq!(unflow("日本 \n語\n", true), "日本語\n");
        assert_eq!(unflow("end  \nnext\n", true), "end next\n");
    }

    #[test]
    fn crlf_and_no_final_break() {
        assert_eq!(unflow("a \r\nb\r\n\r\nc", false), "a b\n\nc");
    }

    #[test]
    fn quoted_lines_join_only_at_their_own_depth() {
        assert_eq!(
            unflow("> a \n> b\n>> c \nreply \n> d\n", false),
            "> a b\n>> c \n".to_owned() + "reply \n> d\n"
        );
    }

    #[test]
    fn the_signature_separator_stays_alone() {
        assert_eq!(unflow("bye \n-- \nAna\n", false), "bye \n-- \nAna\n");
    }

    #[test]
    fn a_flowed_line_never_swallows_the_signature() {
        assert_eq!(
            unflow(
                "bye 
-- 
Ana",
                true
            ),
            "bye\n-- \nAna"
        );
    }

    #[test]
    fn stuffed_lines_lose_one_space() {
        assert_eq!(
            unflow(" From me\n  two\n >x\n", false),
            "From me\n two\n>x\n"
        );
    }

    #[test]
    fn a_paragraph_left_open_is_not_lost() {
        assert_eq!(unflow("tail ", false), "tail ");
    }

    #[test]
    fn only_flowed_plain_text_is_flowed() {
        let params = |content_type: &str| {
            let raw = format!("Content-Type: {content_type}\r\n\r\nx\r\n");
            let message = MessageParser::default().parse(raw.as_bytes()).unwrap();
            flowed_params(&message.parts[0])
        };
        assert_eq!(params("text/plain; format=flowed"), Some(false));
        assert_eq!(params("TEXT/Plain; Format=Flowed; DelSp=Yes"), Some(true));
        assert_eq!(params("text/plain"), None);
        assert_eq!(params("text/html; format=flowed"), None);
    }
}
