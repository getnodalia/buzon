// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Low-level vCard line unfolding, content-line splitting, photo decoding, and path confinement.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use base64::Engine;

/// Maximum photo payload accepted from embedded vCard data or cached EDS files.
pub const MAX_PHOTO_BYTES: usize = 2_000_000;

/// Escapes a vCard text property value per RFC 6350 / RFC 2426.
pub fn escape_vcard_text(value: &str) -> String {
    buzon_formats::text_value::escape(value)
}

/// Unescapes a vCard text property value per RFC 6350 / RFC 2426.
pub fn unescape_vcard_text(value: &str) -> String {
    buzon_formats::text_value::unescape(value)
}

/// Unfolds RFC 2426 / RFC 6350 continuation lines (`CRLF`/`LF` followed by space or tab).
pub fn unfold_vcard(vcard: &str) -> String {
    vcard
        .replace("\r\n ", "")
        .replace("\r\n\t", "")
        .replace("\n ", "")
        .replace("\n\t", "")
}

/// Returns the bare property name with any `;param` list and Apple `item1.` prefix removed.
pub fn property_name(property: &str) -> &str {
    let head = property.split(';').next().unwrap_or("");
    head.rsplit('.').next().unwrap_or(head)
}

/// Splits a vCard content line into `(property_with_params, value)` at the first `:` outside
/// double-quoted parameter values.
pub fn split_vcard_line(line: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            ':' if !quoted => return Some((&line[..idx], &line[idx + 1..])),
            _ => {}
        }
    }
    None
}

/// Splits `s` on unescaped occurrences of `sep`, leaving escape sequences intact in slices.
pub fn split_unescaped(s: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == sep {
            parts.push(&s[start..idx]);
            start = idx + ch.len_utf8();
        }
    }
    parts.push(&s[start..]);
    parts
}

/// Extracts the first non-empty `FN` display name from a vCard.
///
/// Uses raw `:` splitting (matching historical EDS display-name extraction).
pub fn vcard_display_name(vcard: &str) -> Option<String> {
    let unfolded = unfold_vcard(vcard);
    for raw_line in unfolded.lines() {
        let line = raw_line.trim_end_matches('\r');
        let Some((prop, value)) = line.split_once(':') else {
            continue;
        };
        let name = prop.split(';').next().unwrap_or("").trim();
        if name.eq_ignore_ascii_case("FN") {
            let unescaped = unescape_vcard_text(value);
            let trimmed = unescaped.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Returns `true` when `vcard` represents a contact list / group (Evolution, Apple, or vCard 4).
pub fn is_group_vcard(vcard: &str) -> bool {
    let unfolded = unfold_vcard(vcard);
    for raw_line in unfolded.lines() {
        let line = raw_line.trim_end_matches('\r');
        let Some((prop, value)) = line.split_once(':') else {
            continue;
        };
        let name = property_name(prop).trim();
        let val = value.trim();
        if name.eq_ignore_ascii_case("X-EVOLUTION-LIST") && val.eq_ignore_ascii_case("true") {
            return true;
        }
        if (name.eq_ignore_ascii_case("KIND")
            || name.eq_ignore_ascii_case("X-ADDRESSBOOKSERVER-KIND"))
            && val.eq_ignore_ascii_case("group")
        {
            return true;
        }
    }
    false
}

/// Inserts `line` right after the first `VERSION:` line (or at index 1 if absent), using CRLF.
pub fn insert_after_version(card: &str, line: &str) -> String {
    let mut lines: Vec<&str> = card
        .split("\r\n")
        .flat_map(|segment| segment.split('\n'))
        .collect();
    let pos = lines
        .iter()
        .position(|l| l.len() >= 8 && l[..8].eq_ignore_ascii_case("VERSION:"))
        .map(|i| i + 1)
        .unwrap_or_else(|| 1.min(lines.len()));
    lines.insert(pos, line);
    lines.join("\r\n")
}

/// Extracts an embedded or EDS-cached photo from `vcard` (admitting confined `file://` URIs).
pub fn vcard_photo(vcard: &str) -> Option<Vec<u8>> {
    vcard_photo_with(vcard, true)
}

/// Extracts a photo from `vcard`, optionally allowing `file://` URIs confined to EDS directories.
pub fn vcard_photo_with(vcard: &str, allow_files: bool) -> Option<Vec<u8>> {
    let unfolded = unfold_vcard(vcard);
    for raw_line in unfolded.lines() {
        let line = raw_line.trim_end_matches('\r');
        let Some((prop, raw_val)) = split_vcard_line(line) else {
            continue;
        };
        if !property_name(prop).trim().eq_ignore_ascii_case("PHOTO") {
            continue;
        }
        let cleaned = raw_val.trim().replace("\\;", ";").replace("\\,", ",");
        let lower = cleaned.to_ascii_lowercase();

        // 1. Data URI (Nextcloud / vCard 4)
        if lower.starts_with("data:image/") {
            if let Some((meta, payload)) = cleaned.split_once(',') {
                if meta.to_ascii_lowercase().ends_with(";base64") {
                    if let Some(bytes) = decode_photo_base64(payload) {
                        return Some(bytes);
                    }
                }
            }
            continue;
        }

        // 2. Inline base64 (vCard 3.0)
        let upper_prop = prop.to_ascii_uppercase();
        if upper_prop.contains("ENCODING=B") || upper_prop.contains("ENCODING=BASE64") {
            if let Some(bytes) = decode_photo_base64(&cleaned) {
                return Some(bytes);
            }
            continue;
        }

        // 3. Confined local file URI (EDS cached photos only)
        if allow_files && lower.starts_with("file://") {
            if let Some(bytes) = read_eds_photo_file(&cleaned, MAX_PHOTO_BYTES) {
                return Some(bytes);
            }
        }
    }
    None
}

fn decode_photo_base64(raw: &str) -> Option<Vec<u8>> {
    let compact: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if compact.is_empty() || compact.len() > MAX_PHOTO_BYTES * 4 / 3 + 4 {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(compact.as_bytes())
        .ok()?;
    if bytes.is_empty() || bytes.len() > MAX_PHOTO_BYTES {
        return None;
    }
    Some(bytes)
}

/// Parses a `file://` URI into a local filesystem path, rejecting any non-empty host authority.
pub fn parse_local_file_uri(uri: &str) -> Option<PathBuf> {
    if uri.len() < 7 || !uri[..7].eq_ignore_ascii_case("file://") {
        return None;
    }
    let rest = &uri[7..];
    // Local file URIs with empty authority must start immediately with `/` (i.e. `file:///...`).
    if !rest.starts_with('/') {
        return None;
    }
    let path_part = rest.split(['?', '#']).next().unwrap_or(rest);
    let bytes = percent_decode_bytes(path_part)?;
    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        Some(PathBuf::from(OsString::from_vec(bytes)))
    }
    #[cfg(not(unix))]
    {
        String::from_utf8(bytes).ok().map(PathBuf::from)
    }
}

fn percent_decode_bytes(s: &str) -> Option<Vec<u8>> {
    let raw = s.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            if i + 2 >= raw.len() {
                return None;
            }
            let hi = hex_nibble(raw[i + 1])?;
            let lo = hex_nibble(raw[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(raw[i]);
            i += 1;
        }
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Canonicalizes `path` and admits it only if it lies inside at least one canonical root in `roots`.
pub fn confine_to_roots(path: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    if roots.is_empty() {
        return None;
    }
    let canonical = std::fs::canonicalize(path).ok()?;
    for root in roots {
        if let Ok(canon_root) = std::fs::canonicalize(root) {
            if canonical.starts_with(&canon_root) {
                return Some(canonical);
            }
        }
    }
    None
}

fn eds_photo_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let is_flatpak = Path::new("/.flatpak-info").exists();
    if is_flatpak {
        if let Some(home) = dirs::home_dir() {
            roots.push(home.join(".local/share/evolution/addressbook"));
            roots.push(home.join(".cache/evolution/addressbook"));
        }
    } else {
        if let Some(data) = dirs::data_dir() {
            roots.push(data.join("evolution/addressbook"));
        }
        if let Some(cache) = dirs::cache_dir() {
            roots.push(cache.join("evolution/addressbook"));
        }
    }
    roots
}

/// Reads an EDS-cached `file://` photo URI confined to Evolution's data/cache directories.
pub fn read_eds_photo_file(uri: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let path = parse_local_file_uri(uri)?;
    let confined = confine_to_roots(&path, &eds_photo_roots())?;
    read_bounded_file(&confined, max_bytes)
}

/// Reads at most `max_bytes` from `path`, returning `None` if empty or strictly larger than `max_bytes`.
pub fn read_bounded_file(path: &Path, max_bytes: usize) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(max_bytes as u64 + 1).read_to_end(&mut buf).ok()?;
    if buf.is_empty() || buf.len() > max_bytes {
        return None;
    }
    Some(buf)
}
