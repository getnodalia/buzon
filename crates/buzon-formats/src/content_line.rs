// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The content lines of iCalendar (RFC 5545 §3.1): `NAME;PARAM=value:value`,
//! folded so that no line is long. Reading is forgiving, since calendars come
//! from anywhere.

/// The longest line written, in octets, a continuation's space included. The
/// standard asks for no more than 75.
const WIDTH: usize = 73;

#[derive(Debug, Default)]
pub struct Line {
    pub name: String,
    params: Vec<(String, String)>,
    /// The value with its TEXT escapes read.
    pub value: String,
    /// The value as written, for properties that are not TEXT.
    pub raw: String,
}

impl Line {
    /// The first parameter of that name, without its quotes.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// The content lines of a calendar, each with its continuations joined to it.
/// Empty lines and lines without a name are left out.
pub fn unfold(text: &str) -> Vec<Line> {
    let mut joined: Vec<String> = Vec::new();
    // An empty line ends the one before it: nothing continues across it.
    let mut open = false;
    for physical in text.split('\n') {
        let physical = physical.strip_suffix('\r').unwrap_or(physical);
        match (physical.strip_prefix([' ', '\t']), joined.last_mut()) {
            (Some(rest), Some(line)) if open => line.push_str(rest),
            _ => {
                open = !physical.is_empty();
                if open {
                    joined.push(physical.to_string());
                }
            }
        }
    }
    joined.iter().filter_map(|line| parse(line)).collect()
}

/// Breaks a content line so that no part is over the width, never inside a
/// character. Each continuation starts with a space.
pub fn fold(line: &str) -> String {
    let mut out = String::with_capacity(line.len() + line.len() / WIDTH * 3);
    let mut used = 0;
    for c in line.chars() {
        if used + c.len_utf8() > WIDTH {
            out.push_str("\r\n ");
            used = 1;
        }
        out.push(c);
        used += c.len_utf8();
    }
    out
}

fn parse(line: &str) -> Option<Line> {
    let (head, raw) = split_unquoted(line, ':').unwrap_or((line, ""));
    let mut rest = head;
    let mut parts = std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let (part, after) = split_unquoted(rest, ';').unwrap_or((rest, ""));
        rest = after;
        Some(part)
    });
    let name = parts.next()?.trim();
    if name.is_empty() {
        return None;
    }
    let params = parts
        .filter_map(|part| part.split_once('='))
        .map(|(key, value)| {
            let value = value.trim();
            let unquoted = value
                .strip_prefix('"')
                .and_then(|inner| inner.strip_suffix('"'));
            (
                key.trim().to_string(),
                unquoted.unwrap_or(value).to_string(),
            )
        })
        .collect();
    Some(Line {
        name: name.to_string(),
        params,
        value: crate::text_value::unescape(raw),
        raw: raw.to_string(),
    })
}

/// Splits at the first `separator` that is not between double quotes.
fn split_unquoted(text: &str, separator: char) -> Option<(&str, &str)> {
    let mut quoted = false;
    let (at, _) = text.char_indices().find(|&(_, c)| {
        quoted ^= c == '"';
        c == separator && !quoted
    })?;
    Some((&text[..at], &text[at + separator.len_utf8()..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_names_parameters_and_values() {
        let lines = unfold("ATTENDEE;CN=\"A; B: C\";RSVP=TRUE:mailto:a@x.org\r\n");
        let line = &lines[0];
        assert_eq!(line.name, "ATTENDEE");
        assert_eq!(line.param("cn"), Some("A; B: C"));
        assert_eq!(line.param("RSVP"), Some("TRUE"));
        assert_eq!(line.param("ROLE"), None);
        assert_eq!(line.value, "mailto:a@x.org");
    }

    #[test]
    fn joins_folded_lines_and_drops_empty_ones() {
        let lines = unfold("DESCRIPTION:a\\nb\r\n  c\n\td\r\n\r\n SUMMARY:s\n:x\n");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].value, "a\nb cd");
        assert_eq!(lines[0].raw, "a\\nb cd");
        assert_eq!(lines[1].name, "SUMMARY");
    }

    #[test]
    fn folds_by_octets_between_characters() {
        assert_eq!(fold(&"x".repeat(73)), "x".repeat(73));
        let long = format!("{}é{}", "x".repeat(72), "y".repeat(100));
        let folded = fold(&long);
        assert!(folded.split("\r\n").all(|line| line.len() <= WIDTH));
        assert_eq!(folded.replace("\r\n ", ""), long);
    }
}
