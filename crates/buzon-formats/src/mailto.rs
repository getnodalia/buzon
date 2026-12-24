// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! `mailto:` URIs (RFC 6068), as far as writing to one needs them.

use crate::percent;

/// The message a `mailto:` URI asks to have written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mailto {
    /// The addresses of the path, `to` and `cc`, comma separated.
    pub to: String,
    pub subject: String,
    pub body: String,
}

fn strip_scheme(uri: &str) -> Option<&str> {
    let (scheme, rest) = uri.split_once(':')?;
    scheme.eq_ignore_ascii_case("mailto").then_some(rest)
}

/// One percent-decoded address; anything without an `@` is not one.
fn address(decoded: &str) -> Option<String> {
    let address: String = decoded.chars().filter(|c| !c.is_control()).collect();
    let address = address.trim();
    address.contains('@').then(|| address.to_string())
}

/// A header value on one line: a URI must not be able to start another.
fn one_line(value: &str) -> String {
    value
        .split(char::is_control)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Reads a `mailto:` URI; `None` when it names no address.
///
/// Without a subject the message is titled `default_subject`, and without a
/// body it says what the subject says. A `bcc` is not taken: a link must not
/// add recipients the writer cannot see.
pub fn parse(uri: &str, default_subject: &str) -> Option<Mailto> {
    let rest = strip_scheme(uri.trim())?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    // In the path a comma separates addresses and `%2C` is part of one; in a
    // field the list is written encoded (§2, "to" hfields).
    let mut to: Vec<String> = path
        .split(',')
        .filter_map(|part| address(&percent::decode(part, false)))
        .collect();
    let (mut subject, mut body) = (String::new(), String::new());
    for field in query.split('&') {
        let (name, value) = field.split_once('=').unwrap_or((field, ""));
        if name.eq_ignore_ascii_case("to") || name.eq_ignore_ascii_case("cc") {
            to.extend(percent::decode(value, false).split(',').filter_map(address));
        } else if name.eq_ignore_ascii_case("subject") {
            subject = one_line(&percent::decode(value, false));
        } else if name.eq_ignore_ascii_case("body") {
            body = percent::decode(value, false);
        }
    }
    if to.is_empty() {
        return None;
    }
    if subject.trim().is_empty() {
        subject = default_subject.to_string();
    }
    if body.trim().is_empty() {
        body = subject.clone();
    }
    Some(Mailto {
        to: to.join(", "),
        subject,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(uri: &str) -> Option<(String, String, String)> {
        parse(uri, "Unsubscribe").map(|m| (m.to, m.subject, m.body))
    }

    fn got(to: &str, subject: &str, body: &str) -> Option<(String, String, String)> {
        Some((to.into(), subject.into(), body.into()))
    }

    #[test]
    fn addresses_come_from_the_path_to_and_cc() {
        assert_eq!(
            read(" MailTo:a+b@c.com,junk,d%40e.com?cc=f@g%2Ch@i&bcc=x@y&To=j@k"),
            got(
                "a+b@c.com, d@e.com, f@g, h@i, j@k",
                "Unsubscribe",
                "Unsubscribe"
            )
        );
        assert_eq!(
            read("mailto:?to=a@b"),
            got("a@b", "Unsubscribe", "Unsubscribe")
        );
        for none in ["mailto:", "mailto:nobody", "a@b.com", "https://a@b"] {
            assert_eq!(read(none), None, "{none}");
        }
    }

    #[test]
    fn subject_and_body_are_percent_decoded_and_plus_is_a_plus() {
        assert_eq!(
            read("mailto:a@b?Subject=leave+x%3D%20y&BODY=1%0A2"),
            got("a@b", "leave+x= y", "1\n2")
        );
        assert_eq!(read("mailto:a@b?subject=s"), got("a@b", "s", "s"));
        assert_eq!(
            read("mailto:a@b?subject=%20&body="),
            got("a@b", "Unsubscribe", "Unsubscribe")
        );
    }

    #[test]
    fn a_uri_cannot_add_a_header_line() {
        let m = parse("mailto:a%0D%0A@b?subject=x%0D%0ABcc:%20c@d", "U").unwrap();
        assert_eq!((m.to.as_str(), m.subject.as_str()), ("a@b", "x Bcc: c@d"));
    }
}
