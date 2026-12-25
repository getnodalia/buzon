// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Finds the addresses written out in running text, so they can be made into links.

/// What an address needs in front of it to become a link.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UrlKind {
    /// Carries its own scheme.
    Web,
    /// `www.` with no scheme.
    Bare,
    /// A mail address.
    Mail,
}

/// Whether a web address may begin after `previous`.
fn opens_web_address(previous: Option<char>) -> bool {
    previous.is_none_or(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '(' | '<' | '['))
}

fn ends_web_address(c: char) -> bool {
    c.is_whitespace() || matches!(c, '<' | '>')
}

/// What stands between a mail address and the text around it.
fn ends_mail_address(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '(' | ')' | ',' | ';' | '<' | '>' | '[' | ']'
        )
}

/// `text` up to the first character that `ends` it.
fn until(text: &str, ends: fn(char) -> bool) -> &str {
    &text[..text.find(ends).unwrap_or(text.len())]
}

/// A web address without the punctuation of the sentence it stands in. A closing parenthesis is
/// part of it only when it closes one inside it.
fn without_punctuation(mut url: &str) -> &str {
    let count = |wanted| url.bytes().filter(|b| *b == wanted).count();
    let (open, mut close) = (count(b'('), count(b')'));
    loop {
        match url.as_bytes().last() {
            Some(b'!' | b'"' | b'\'' | b'*' | b',' | b'.' | b':' | b';' | b'?' | b'_') => {}
            Some(b')') if close > open => close -= 1,
            _ => return url,
        }
        url = &url[..url.len() - 1];
    }
}

/// Whether a word is a mail address: something, an `@`, and a domain with a dot inside.
fn is_mail_address(word: &str) -> bool {
    !word.contains("://")
        && word.match_indices('@').any(|(at, _)| {
            let domain = &word[at + 1..];
            at > 0 && !domain.starts_with('.') && domain.contains('.')
        })
}

/// The length and kind of the address that `rest`, the start of a word, begins with.
fn address_at(rest: &str, previous: Option<char>) -> Option<(usize, UrlKind)> {
    let web = if rest.starts_with("http://") || rest.starts_with("https://") {
        Some(UrlKind::Web)
    } else if rest.starts_with("www.") {
        Some(UrlKind::Bare)
    } else {
        None
    };
    if let Some(kind) = web.filter(|_| opens_web_address(previous)) {
        let url = without_punctuation(until(rest, ends_web_address));
        return Some((url.len(), kind));
    }
    let word = until(rest, ends_mail_address).trim_end_matches(['!', '*', '.', ':', '?', '_']);
    let kind = if word.starts_with("mailto:") {
        UrlKind::Web
    } else {
        UrlKind::Mail
    };
    is_mail_address(word).then_some((word.len(), kind))
}

/// The addresses in `text`, in order, as byte ranges.
pub fn find_urls(text: &str) -> Vec<(usize, usize, UrlKind)> {
    let mut found = Vec::new();
    let mut taken = 0;
    let mut previous = None;
    for (at, c) in text.char_indices() {
        // A word is read once, from its start: no address begins in the middle of one.
        if at >= taken && previous.is_none_or(ends_mail_address) {
            if let Some((length, kind)) = address_at(&text[at..], previous) {
                found.push((at, at + length, kind));
                taken = at + length;
            }
        }
        previous = Some(c);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::{find_urls, UrlKind};

    fn found(text: &str) -> Vec<(&str, UrlKind)> {
        find_urls(text)
            .into_iter()
            .map(|(start, end, kind)| (&text[start..end], kind))
            .collect()
    }

    #[test]
    fn web_addresses_are_found_without_the_sentence_around_them() {
        assert_eq!(
            found("See (http://a.example/x_(y)), or www.b.example."),
            [
                ("http://a.example/x_(y)", UrlKind::Web),
                ("www.b.example", UrlKind::Bare)
            ]
        );
        assert_eq!(
            found("https://a.example/?q=(1),(2)!"),
            [("https://a.example/?q=(1),(2)", UrlKind::Web)]
        );
        assert_eq!(found("xhttp://a.example key=www.a.example"), []);
    }

    #[test]
    fn mail_addresses_are_told_from_other_words() {
        assert_eq!(
            found("a.b+c@d.example, <e@f.example>: @g.example h@i"),
            [
                ("a.b+c@d.example", UrlKind::Mail),
                ("e@f.example", UrlKind::Mail)
            ]
        );
        assert_eq!(
            found("mailto:a@b.example ftp://a@b.example"),
            [("mailto:a@b.example", UrlKind::Web)]
        );
    }

    #[test]
    fn a_long_run_of_parentheses_is_quick() {
        let text = format!("http://a.example{}", ")".repeat(200_000));
        assert_eq!(found(&text), [("http://a.example", UrlKind::Web)]);
    }
}
