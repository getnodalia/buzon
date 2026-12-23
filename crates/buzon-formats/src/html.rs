// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Plain text going into HTML, and the few character references read back out.

/// Tab stops in plain text are this many columns apart.
const TAB: usize = 8;

fn push_escaped(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&apos;"),
        '\0' => out.push(char::REPLACEMENT_CHARACTER),
        c => out.push(c),
    }
}

/// Text made safe for HTML content and quoted attributes.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        push_escaped(&mut out, c);
    }
    out
}

/// Plain text as HTML that keeps its layout: every line break becomes
/// `<br>`, and spaces HTML would fold away become no-break spaces.
pub fn from_plain_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut column = 0;
    // True at the start of a line and after a space, tab or no-break space.
    let mut after_blank = true;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("<br>");
                column = 0;
                after_blank = true;
            }
            ' ' => {
                out.push(if after_blank { '\u{a0}' } else { ' ' });
                column += 1;
                after_blank = true;
            }
            '\t' => {
                let width = TAB - column % TAB;
                out.extend(std::iter::repeat_n('\u{a0}', width));
                column += width;
                after_blank = true;
            }
            c => {
                push_escaped(&mut out, c);
                column += 1;
                after_blank = c == '\u{a0}';
            }
        }
    }
    out
}

/// Reads numeric character references and `&amp;`, `&lt;`, `&gt;`, `&quot;`,
/// `&apos;` and `&nbsp;` (as a plain space, for searching and previews).
/// Anything else stays as written.
pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        // A reference is letters, digits and `#` up to its semicolon.
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '#'))
            .filter(|&end| after[end..].starts_with(';'));
        match end.and_then(|end| Some((reference(&after[..end])?, end))) {
            Some((c, end)) => {
                out.push(c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn reference(name: &str) -> Option<char> {
    let Some(number) = name.strip_prefix('#') else {
        return match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => None,
        };
    };
    let (digits, radix) = match number.strip_prefix(['x', 'X']) {
        Some(hex) => (hex, 16),
        None => (number, 10),
    };
    match u32::from_str_radix(digits, radix).ok()? {
        0 => Some(char::REPLACEMENT_CHARACTER),
        code => char::from_u32(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_markup_and_never_emits_nul() {
        assert_eq!(
            escape("<a b=\"c\">&'"),
            "&lt;a b=&quot;c&quot;&gt;&amp;&apos;"
        );
        assert_eq!(escape("a\0b"), "a\u{fffd}b");
    }

    #[test]
    fn keeps_the_layout_of_plain_text() {
        assert_eq!(
            from_plain_text("a  b\r\n c\rd \n"),
            "a \u{a0}b<br>\u{a0}c<br>d <br>"
        );
        assert_eq!(
            from_plain_text("ab\tc"),
            format!("ab{}c", "\u{a0}".repeat(6))
        );
    }

    #[test]
    fn reads_references_once() {
        assert_eq!(unescape("&amp;lt; &#65;&#x42;&nbsp;&lt;"), "&lt; AB <");
        assert_eq!(
            unescape("& &amp &copy; &#; &#xD800;"),
            "& &amp &copy; &#; &#xD800;"
        );
        assert_eq!(unescape("&#0;"), "\u{fffd}");
    }
}
