// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Percent-encoding (RFC 3986 §2).

/// Everything but the unreserved characters is encoded.
pub fn encode(text: &str) -> String {
    encode_keeping(text, b"")
}

/// The same for a path: the slashes that separate its parts stay.
pub fn encode_path(path: &str) -> String {
    encode_keeping(path, b"/")
}

fn encode_keeping(text: &str, keep: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) || keep.contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    out
}

/// A `%` that does not start two hex digits stands for itself. With
/// `plus_is_space`, as in a form query, a `+` is a space.
pub fn decode(text: &str, plus_is_space: bool) -> String {
    let digit = |b: u8| char::from(b).to_digit(16);
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        rest = tail;
        let escaped = match (first, tail) {
            (b'%', [high, low, after @ ..]) => digit(*high)
                .zip(digit(*low))
                .and_then(|(high, low)| u8::try_from(high * 16 + low).ok())
                .map(|byte| (byte, after)),
            _ => None,
        };
        match escaped {
            Some((byte, after)) => {
                out.push(byte);
                rest = after;
            }
            None if plus_is_space && first == b'+' => out.push(b' '),
            None => out.push(first),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_unreserved_characters() {
        assert_eq!(encode("a b/é~"), "a%20b%2F%C3%A9~");
        assert_eq!(encode_path("a b/é~"), "a%20b/%C3%A9~");
    }

    #[test]
    fn decodes_and_leaves_stray_percents() {
        assert_eq!(decode("a%20b+%C3%A9", false), "a b+é");
        assert_eq!(decode("a%2Bb+c", true), "a+b c");
        assert_eq!(decode("100% %zz%4", false), "100% %zz%4");
    }
}
