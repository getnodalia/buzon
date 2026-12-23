// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! IMAP mailbox names: "modified UTF-7" (RFC 3501, section 5.1.3).
//!
//! Printable ASCII stands for itself, except `&`, written `&-`. Anything else
//! goes between `&` and `-` as base64 of its UTF-16BE units, with `,` in place
//! of `/` and no padding.

use base64::alphabet::IMAP_MUTF7;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use base64::Engine as _;

/// The unused bits of the last character must be zero, as the standard asks:
/// otherwise two different names on the server would read the same.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &IMAP_MUTF7,
    GeneralPurposeConfig::new()
        .with_encode_padding(false)
        .with_decode_padding_mode(DecodePaddingMode::RequireNone)
        .with_decode_allow_trailing_bits(false),
);

/// The name as a person reads it. An `&` that does not start a valid shifted
/// run stands for itself and reading goes on after it, so no folder name is
/// ever lost or invented.
pub fn decode(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let shifted = &rest[start + 1..];
        let run = shifted.find('-').map(|end| &shifted[..end]);
        let text = match run {
            Some("") => Some("&".to_owned()),
            Some(run) => decode_run(run),
            None => None,
        };
        match (run, text) {
            (Some(run), Some(text)) => {
                out.push_str(&text);
                rest = &shifted[run.len() + 1..];
            }
            _ => {
                out.push('&');
                rest = shifted;
            }
        }
    }
    out.push_str(rest);
    out
}

fn decode_run(run: &str) -> Option<String> {
    let bytes = BASE64.decode(run).ok()?;
    if bytes.len() % 2 != 0 {
        return None;
    }
    let (pairs, _) = bytes.as_chunks::<2>();
    let units = pairs.iter().map(|&pair| u16::from_be_bytes(pair));
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

/// The name as the server takes it.
pub fn encode(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    // The UTF-16BE bytes waiting to go out as one shifted run.
    let mut pending = Vec::new();
    for c in name.chars() {
        if matches!(c, ' '..='~') {
            flush(&mut out, &mut pending);
            out.push(c);
            if c == '&' {
                out.push('-');
            }
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                pending.extend_from_slice(&unit.to_be_bytes());
            }
        }
    }
    flush(&mut out, &mut pending);
    out
}

fn flush(out: &mut String, pending: &mut Vec<u8>) {
    if pending.is_empty() {
        return;
    }
    out.push('&');
    BASE64.encode_string(&pending, out);
    out.push('-');
    pending.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_ascii_is_itself() {
        for name in ["INBOX", "Sent Messages", "a/b.c", ""] {
            assert_eq!(encode(name), name);
            assert_eq!(decode(name), name);
        }
    }

    #[test]
    fn the_standard_examples() {
        // RFC 3501, section 5.1.3.
        let wire = "~peter/mail/&U,BTFw-/&ZeVnLIqe-";
        let read = "~peter/mail/\u{53f0}\u{5317}/\u{65e5}\u{672c}\u{8a9e}";
        assert_eq!(decode(wire), read);
        assert_eq!(encode(read), wire);
    }

    #[test]
    fn ampersand_and_accents() {
        assert_eq!(encode("R&D"), "R&-D");
        assert_eq!(decode("R&-D"), "R&D");
        assert_eq!(encode("Envíos"), "Env&AO0-os");
        assert_eq!(decode("Env&AO0-os"), "Envíos");
    }

    #[test]
    fn what_is_not_valid_is_kept() {
        for wire in ["A & B", "&", "x&AO0", "&!!!-", "&A-", "&2AA-"] {
            assert_eq!(decode(wire), wire, "{wire}");
        }
    }

    #[test]
    fn every_name_survives_the_round_trip() {
        for name in [
            "Envíos & más",
            "📬 Buzón",
            "a\u{1}b\u{7f}",
            "&-",
            "-&-&",
            "Ω,/+-",
            "\r\n\t",
        ] {
            assert_eq!(decode(&encode(name)), name, "{name:?}");
        }
    }
}
