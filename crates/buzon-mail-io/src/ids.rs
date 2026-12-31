// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Stable 31-bit UID hashing (SipHash-1-3 with zero keys) and RFC 5322 Message-ID normalization.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use siphasher::sip::SipHasher13;

/// Derives a stable 31-bit non-negative UID from a string server ID (POP3 UIDL, JMAP, Graph).
/// Pinned to SipHash-1-3 with zero keys (`k0 = 0, k1 = 0`) for on-disk cache compatibility.
pub fn hash_uid(uid: &str) -> u32 {
    let mut hasher = SipHasher13::new();
    uid.hash(&mut hasher);
    (hasher.finish() & 0x7fff_ffff) as u32
}

fn clean_single_token(token: &str) -> String {
    let stripped = token.trim().trim_matches(|c| c == '<' || c == '>').trim();
    if stripped.is_empty() {
        return String::new();
    }
    buzon_cache::note_msgid_case(stripped);
    stripped.to_ascii_lowercase()
}

/// Normalizes a single raw Message-ID header value (strips angle brackets, notes case, lowercases).
pub fn normalize_msgid(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    clean_single_token(&text)
}

/// Normalizes a whitespace-separated list of Message-IDs (e.g. `References` / `In-Reply-To`).
pub fn normalize_msgids(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut out = Vec::new();
    for token in text.split_whitespace() {
        let cleaned = clean_single_token(token);
        if !cleaned.is_empty() {
            out.push(cleaned);
        }
    }
    out.join(" ")
}

/// Returns the first normalized Message-ID from a whitespace-separated list, if any.
pub fn first_msgid(ids: &str) -> Option<String> {
    ids.split_whitespace()
        .map(clean_single_token)
        .find(|id| !id.is_empty())
}

/// Merges two whitespace-separated Message-ID lists preserving first-seen order without duplicates.
pub fn merge_msgids(first: &str, second: &str) -> String {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for token in first.split_whitespace().chain(second.split_whitespace()) {
        let cleaned = clean_single_token(token);
        if !cleaned.is_empty() && seen.insert(cleaned.clone()) {
            out.push(cleaned);
        }
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_match_the_ones_already_stored() {
        assert_eq!(hash_uid(""), 600_129_007);
        assert_eq!(hash_uid("0000001a4f2c"), 673_950_292);
        assert_eq!(hash_uid("M1b2c3d4e5f6@x"), 531_181_911);
        assert_eq!(hash_uid("AAMkAGI2TG93AAA="), 581_220_562);
    }

    #[test]
    fn references_and_in_reply_to_merge_without_duplicates() {
        assert_eq!(merge_msgids("a@x b@y", "b@y c@z a@x"), "a@x b@y c@z");
        assert_eq!(normalize_msgids(b"<A@x>\r\n <b@Y>\r\n"), "a@x b@y");
    }

    #[test]
    fn first_msgid_is_lowercased_without_brackets() {
        assert_eq!(
            first_msgid(" <ABC@Example.COM> <second@x>"),
            Some("abc@example.com".into())
        );
        assert_eq!(first_msgid("   "), None);
    }
}
