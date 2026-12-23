// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Base64 as mail carries it (RFC 4648, with the line rules of RFC 2045).

use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::{alphabet, Engine};

/// The longest line MIME allows.
const LINE: usize = 76;

/// Reads bodies as senders really write them: the last group may carry
/// leftover bits, and padding is dealt with before this sees the text.
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

pub fn encode(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

/// Lines of 76 characters, each one ended by `eol`.
pub fn encode_lines(data: &[u8], eol: &str) -> String {
    let text = encode(data);
    let mut out = String::with_capacity(text.len() + (text.len() / LINE + 1) * eol.len());
    let mut rest = text.as_str();
    while !rest.is_empty() {
        // Base64 is ASCII, so any index is a character boundary.
        let (line, tail) = rest.split_at(rest.len().min(LINE));
        out.push_str(line);
        out.push_str(eol);
        rest = tail;
    }
    out
}

/// Line breaks, spaces and padding are ignored wherever they are, and a lone
/// character left at the end is dropped. `None` if anything else is not base64.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let mut clean: Vec<u8> = text
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    if clean.len() % 4 == 1 {
        clean.pop();
    }
    LENIENT.decode(clean).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_76_long_and_all_ended() {
        assert_eq!(encode_lines(b"", "\r\n"), "");
        assert_eq!(encode_lines(b"hi", "\n"), "aGk=\n");
        let two = encode_lines(&[0; 58], "\r\n");
        assert_eq!(two, format!("{}\r\nAA==\r\n", "A".repeat(76)));
    }

    #[test]
    fn reads_what_senders_write() {
        for text in ["aGk=", "aGk", "aG k=\r\n", "aGk===", "aGl="] {
            assert_eq!(decode(text).as_deref(), Some(&b"hi"[..]), "{text:?}");
        }
        assert_eq!(decode("a"), Some(Vec::new()));
        assert_eq!(decode("-_8="), None);
        assert_eq!(decode("a!b"), None);
    }
}
