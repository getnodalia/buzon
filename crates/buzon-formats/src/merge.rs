// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Mail-merge CSV decoding, placeholder parsing, field substitution, and draft stand-in encoding.

use std::ops::Range;

use mail_parser::decoders::charsets::map::charset_decoder;

use crate::html::{escape, unescape};

/// Synthetic domain used to store `{{field}}` placeholders in RFC 5322 draft headers.
pub const FIELD_DOMAIN: &str = "buzon.invalid";

const MAX_PLACEHOLDER_RAW_BYTES: usize = 200;
const MAX_LOCAL_PART_BYTES: usize = 64;

/// Tabular recipient dataset for mail merge (columns + equal-width rows).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Template or rendered letter fields participating in mail merge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Letter {
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub reply_to: String,
    pub subject: String,
    pub body: String,
    pub text: String,
}

/// Section of a [`Letter`] where a placeholder was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    To,
    Cc,
    Bcc,
    ReplyTo,
    Subject,
    Text,
}

/// Placeholder referenced by a [`Letter`] that has no matching column in a [`Table`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub name: String,
    pub places: Vec<Place>,
}

/// Localized column headings used when building a merge [`Table`] from a contact group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupColumns<'a> {
    pub name: &'a str,
    pub first_name: &'a str,
    pub last_name: &'a str,
    pub email: &'a str,
}

impl Default for GroupColumns<'static> {
    fn default() -> Self {
        Self {
            name: "Name",
            first_name: "First Name",
            last_name: "Last Name",
            email: "Email",
        }
    }
}

/// Failure modes when parsing a CSV recipient file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CsvError {
    Empty,
    HeaderOnly,
}

impl Letter {
    /// True when the `To` field contains at least one valid `{{placeholder}}`.
    pub fn to_has_field(&self) -> bool {
        !placeholders(&self.to).is_empty()
    }
}

impl Table {
    /// First column index whose normalized key matches `key`.
    pub fn column(&self, key: &str) -> Option<usize> {
        self.columns.iter().position(|col| field_key(col) == key)
    }

    /// Column index with the highest valid-address count, provided at least half of rows match.
    pub fn address_column(&self, is_address: impl Fn(&str) -> bool) -> Option<usize> {
        let min_needed = self.rows.len().max(1);
        let mut best: Option<(usize, usize)> = None;
        for col in 0..self.columns.len() {
            let count = self
                .rows
                .iter()
                .filter(|row| row.get(col).is_some_and(|v| is_address(v.trim())))
                .count();
            if count > 0 && best.is_none_or(|(_, prev)| count > prev) {
                best = Some((col, count));
            }
        }
        best.and_then(|(col, count)| (count * 2 >= min_needed).then_some(col))
    }

    /// All column indices where at least half of rows contain valid addresses.
    pub fn address_columns(&self, is_address: impl Fn(&str) -> bool) -> Vec<usize> {
        if self.rows.is_empty() {
            return Vec::new();
        }
        let mut cols = Vec::new();
        for col in 0..self.columns.len() {
            let count = self
                .rows
                .iter()
                .filter(|row| row.get(col).is_some_and(|v| is_address(v.trim())))
                .count();
            if count > 0 && count * 2 >= self.rows.len() {
                cols.push(col);
            }
        }
        cols
    }

    /// Collect placeholders in `letter` missing from this table, deduplicated by normalized key.
    pub fn missing_fields(&self, letter: &Letter) -> Vec<Missing> {
        let parts = [
            (Place::To, letter.to.as_str()),
            (Place::Cc, letter.cc.as_str()),
            (Place::Bcc, letter.bcc.as_str()),
            (Place::ReplyTo, letter.reply_to.as_str()),
            (Place::Subject, letter.subject.as_str()),
            (Place::Text, letter.body.as_str()),
            (Place::Text, letter.text.as_str()),
        ];

        let mut missing: Vec<Missing> = Vec::new();
        for (place, source) in parts {
            for (range, key) in placeholders(source) {
                if self.column(&key).is_some() {
                    continue;
                }
                if let Some(existing) = missing.iter_mut().find(|m| field_key(&m.name) == key) {
                    if !existing.places.contains(&place) {
                        existing.places.push(place);
                    }
                } else {
                    let inner = &source[range.start + 2..range.end - 2];
                    missing.push(Missing {
                        name: field_text(inner),
                        places: vec![place],
                    });
                }
            }
        }
        missing
    }

    /// Render `letter` for row index `row`, HTML-escaping `body` substitutions when `html_body` is true.
    pub fn letter_for(&self, letter: &Letter, row: usize, html_body: bool, blank: bool) -> Letter {
        Letter {
            to: self.substitute(&letter.to, row, false, blank),
            cc: self.substitute(&letter.cc, row, false, blank),
            bcc: self.substitute(&letter.bcc, row, false, blank),
            reply_to: self.substitute(&letter.reply_to, row, false, blank),
            subject: self.substitute(&letter.subject, row, false, blank),
            body: self.substitute(&letter.body, row, html_body, blank),
            text: self.substitute(&letter.text, row, false, blank),
        }
    }

    fn substitute(&self, input: &str, row: usize, html: bool, blank: bool) -> String {
        let Some(values) = self.rows.get(row) else {
            return input.to_owned();
        };
        let found = placeholders(input);
        if found.is_empty() {
            return input.to_owned();
        }

        let mut out = String::with_capacity(input.len());
        let mut cursor = 0;
        for (range, key) in found {
            out.push_str(&input[cursor..range.start]);
            if let Some(col) = self.column(&key) {
                let val = values.get(col).map(String::as_str).unwrap_or("").trim();
                if html {
                    out.push_str(&escape(val));
                } else {
                    out.push_str(val);
                }
            } else if !blank {
                out.push_str(&input[range.clone()]);
            }
            cursor = range.end;
        }
        out.push_str(&input[cursor..]);
        out
    }
}

/// True when `recipient` contains a valid `{{placeholder}}`.
pub fn is_field(recipient: &str) -> bool {
    !placeholders(recipient).is_empty()
}

/// Strip inline HTML tags, unescape HTML character references, and collapse whitespace (incl. NBSP).
pub fn field_text(raw: &str) -> String {
    let mut plain = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        if in_tag {
            if ch == '>' {
                in_tag = false;
            }
        } else if ch == '<' {
            in_tag = true;
        } else {
            plain.push(ch);
        }
    }
    let decoded = unescape(&plain);
    let words: Vec<&str> = decoded
        .split(|c: char| c.is_whitespace() || c == '\u{a0}')
        .filter(|s| !s.is_empty())
        .collect();
    words.join(" ")
}

/// Canonical alphanumeric lowercase lookup key for a column name or placeholder.
pub fn field_key(raw: &str) -> String {
    let mut out = String::new();
    for ch in field_text(raw).chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
        }
    }
    out
}

/// Locate all valid `{{...}}` placeholders in `text` together with their canonical keys.
pub fn placeholders(text: &str) -> Vec<(Range<usize>, String)> {
    let mut found = Vec::new();
    let mut pos = 0;

    while let Some(rel_open) = text[pos..].find("{{") {
        let mut open = pos + rel_open;
        while text[open + 2..].starts_with('{') {
            open += 1;
        }

        let Some(rel_close) = text[open + 2..].find("}}") else {
            break;
        };
        let close = open + 2 + rel_close;
        let raw = &text[open + 2..close];

        if let Some(again) = raw.rfind("{{") {
            pos = open + 2 + again;
            continue;
        }

        let key = field_key(raw);
        if !key.is_empty() && raw.len() <= MAX_PLACEHOLDER_RAW_BYTES && !raw.contains('\n') {
            found.push((open..close + 2, key));
        }
        pos = close + 2;
    }

    found
}

/// Build a merge [`Table`] from `(display_name, email)` contact group pairs.
pub fn group_table<'a>(
    members: impl IntoIterator<Item = (&'a str, &'a str)>,
    cols: GroupColumns<'_>,
) -> Table {
    let columns = vec![
        cols.name.to_owned(),
        cols.first_name.to_owned(),
        cols.last_name.to_owned(),
        cols.email.to_owned(),
    ];
    let mut rows = Vec::new();
    for (raw_name, raw_email) in members {
        let email = raw_email.trim();
        if email.is_empty() {
            continue;
        }
        let trimmed_name = raw_name.trim();
        let name = if trimmed_name == email {
            ""
        } else {
            trimmed_name
        };
        let (first, last) = match name.split_once(' ') {
            Some((f, l)) => (f, l.trim()),
            None => (name, ""),
        };
        rows.push(vec![
            name.to_owned(),
            first.to_owned(),
            last.to_owned(),
            email.to_owned(),
        ]);
    }
    Table { columns, rows }
}

/// Decode BOM-prefixed UTF-8 / UTF-16 LE / UTF-16 BE or raw UTF-8 with Windows-1252 fallback.
pub fn decode_csv_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let mut units = Vec::with_capacity(rest.len() / 2);
        let mut i = 0;
        while i + 1 < rest.len() {
            units.push(u16::from_le_bytes([rest[i], rest[i + 1]]));
            i += 2;
        }
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let mut units = Vec::with_capacity(rest.len() / 2);
        let mut i = 0;
        while i + 1 < rest.len() {
            units.push(u16::from_be_bytes([rest[i], rest[i + 1]]));
            i += 2;
        }
        return String::from_utf16_lossy(&units);
    }
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.to_owned();
    }
    if let Some(decoder) = charset_decoder(b"windows-1252") {
        return decoder(bytes);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn detect_delimiter(text: &str) -> char {
    let mut quoted = false;
    let mut commas = 0usize;
    let mut semis = 0usize;
    let mut tabs = 0usize;

    for ch in text.chars() {
        if ch == '"' {
            quoted = !quoted;
            continue;
        }
        if !quoted {
            match ch {
                '\n' | '\r' => break,
                ',' => commas += 1,
                ';' => semis += 1,
                '\t' => tabs += 1,
                _ => {}
            }
        }
    }

    if commas == 0 && semis == 0 && tabs == 0 {
        return ',';
    }
    if commas >= semis && commas >= tabs {
        ','
    } else if semis >= tabs {
        ';'
    } else {
        '\t'
    }
}

fn parse_records(text: &str, delim: char) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(ch);
            }
        } else if ch == '"' && field.trim().is_empty() {
            field.clear();
            quoted = true;
        } else if ch == delim {
            row.push(std::mem::take(&mut field));
        } else if ch == '\r' || ch == '\n' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
        } else {
            field.push(ch);
        }
    }

    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }

    rows.into_iter()
        .filter(|r| r.iter().any(|cell| !cell.trim().is_empty()))
        .collect()
}

fn build_column_names(header: &[String], blank_name: impl Fn(usize) -> String) -> Vec<String> {
    header
        .iter()
        .enumerate()
        .map(|(idx, raw)| {
            if raw.trim().is_empty() {
                blank_name(idx + 1)
            } else {
                raw.clone()
            }
        })
        .collect()
}

/// Parse raw CSV bytes into a headered [`Table`] with normalized row lengths.
pub fn parse_csv(bytes: &[u8], blank_name: impl Fn(usize) -> String) -> Result<Table, CsvError> {
    let text = decode_csv_bytes(bytes);
    let delim = detect_delimiter(&text);
    let mut records = parse_records(&text, delim).into_iter();
    let Some(header) = records.next() else {
        return Err(CsvError::Empty);
    };

    let columns = build_column_names(&header, blank_name);
    let width = columns.len();
    let mut rows: Vec<Vec<String>> = records
        .map(|mut r| {
            r.resize(width, String::new());
            r
        })
        .collect();

    if rows.is_empty() {
        return Err(CsvError::HeaderOnly);
    }
    rows.shrink_to_fit();
    Ok(Table { columns, rows })
}

/// Extract column headings (all columns, or only address columns) from a CSV byte prefix.
pub fn csv_columns_from_bytes(
    bytes: &[u8],
    addresses: bool,
    blank_name: impl Fn(usize) -> String,
    is_address: impl Fn(&str) -> bool,
) -> Vec<String> {
    let text = decode_csv_bytes(bytes);
    let delim = detect_delimiter(&text);
    let mut records = parse_records(&text, delim).into_iter();
    let Some(header) = records.next() else {
        return Vec::new();
    };
    let columns = build_column_names(&header, blank_name);
    if !addresses {
        return columns;
    }

    let width = columns.len();
    let rows: Vec<Vec<String>> = records
        .map(|mut r| {
            r.resize(width, String::new());
            r
        })
        .collect();
    let table = Table { columns, rows };
    table
        .address_columns(is_address)
        .into_iter()
        .map(|idx| table.columns[idx].clone())
        .collect()
}

/// Encode a `{{placeholder}}` recipient as a syntactically valid stand-in address for draft storage.
pub fn draft_field_address(written: &str) -> String {
    let mut hex = String::with_capacity(written.len() * 2);
    for &byte in written.as_bytes() {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    if "merge.".len() + hex.len() <= MAX_LOCAL_PART_BYTES {
        format!("merge.{hex}@{FIELD_DOMAIN}")
    } else {
        format!("merge@{FIELD_DOMAIN}")
    }
}

/// Recover the original `{{placeholder}}` from a saved draft `(display_name, addr)` pair.
pub fn field_from_draft(name: &str, addr: &str) -> Option<String> {
    let (local, domain) = addr.rsplit_once('@')?;
    if !domain.eq_ignore_ascii_case(FIELD_DOMAIN) {
        return None;
    }
    if is_field(name) {
        return Some(name.to_owned());
    }
    let hex = local.strip_prefix("merge.")?;
    let bytes = decode_hex(hex)?;
    let decoded = String::from_utf8(bytes).ok()?;
    is_field(&decoded).then_some(decoded)
}

/// Restore saved draft stand-in addresses inside a header value using injected recipient helpers.
pub fn fields_from_draft_with(
    field: &str,
    parse_recipients: impl Fn(&str) -> Vec<(String, String)>,
    format_recipient: impl Fn(&str, &str) -> String,
) -> String {
    if !field.contains(FIELD_DOMAIN) {
        return field.to_owned();
    }
    let restored: Vec<String> = parse_recipients(field)
        .into_iter()
        .map(|(name, addr)| {
            field_from_draft(&name, &addr).unwrap_or_else(|| format_recipient(&name, &addr))
        })
        .collect();
    restored.join(", ")
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i + 1 < bytes.len() {
        let hi = hex_nibble(bytes[i])?;
        let lo = hex_nibble(bytes[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn blank_col(n: usize) -> String {
        format!("Column {n}")
    }

    fn simple_email(s: &str) -> bool {
        let Some((local, dom)) = s.split_once('@') else {
            return false;
        };
        !local.is_empty() && dom.contains('.') && !s.contains(' ')
    }

    #[test]
    fn parses_quoted_commas_newlines_escaped_quotes_and_delimiters() {
        let csv = b"Name,Notes,Email\r\n\"Ada, Lady\",\"Line 1\n\"\"Quoted\"\"\",ada@example.org\r\n,,\r\n";
        let table = parse_csv(csv, blank_col).unwrap();
        assert_eq!(table.columns, vec!["Name", "Notes", "Email"]);
        assert_eq!(table.rows.len(), 1);
        assert_eq!(table.rows[0][0], "Ada, Lady");
        assert_eq!(table.rows[0][1], "Line 1\n\"Quoted\"");
        assert_eq!(table.rows[0][2], "ada@example.org");

        let semi = b"\"Name, Full\";Email\nAda;ada@example.org\n";
        let t2 = parse_csv(semi, blank_col).unwrap();
        assert_eq!(t2.columns, vec!["Name, Full", "Email"]);
        assert_eq!(t2.rows[0], vec!["Ada", "ada@example.org"]);
    }

    #[test]
    fn decodes_boms_windows_1252_and_normalizes_columns() {
        let utf8_bom = b"\xEF\xBB\xBFName,,Email\nAda,x,ada@example.org,extra\nBob\n";
        let t = parse_csv(utf8_bom, blank_col).unwrap();
        assert_eq!(t.columns, vec!["Name", "Column 2", "Email"]);
        assert_eq!(t.rows[0], vec!["Ada", "x", "ada@example.org"]);
        assert_eq!(t.rows[1], vec!["Bob", "", ""]);

        let mut utf16 = vec![0xFF, 0xFE];
        for u in "A,B\n1,2\n".encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(
            parse_csv(&utf16, blank_col).unwrap().rows[0],
            vec!["1", "2"]
        );

        let cp1252 = b"Name\nJos\xE9\n";
        assert_eq!(parse_csv(cp1252, blank_col).unwrap().rows[0][0], "José");

        assert_eq!(parse_csv(b"   \n", blank_col), Err(CsvError::Empty));
        assert_eq!(parse_csv(b"A,B\n", blank_col), Err(CsvError::HeaderOnly));
    }

    #[test]
    fn matching_missing_fields_escaping_and_malformed_braces() {
        let table = Table {
            columns: vec!["First Name".into(), "E-mail".into()],
            rows: vec![vec!["Ada & Co".into(), "ada@example.org".into()]],
        };
        let letter = Letter {
            to: "{{ email }}".into(),
            subject:
                "Hi {{first_name}} {{{Missing}}} {{<b>Company&nbsp;</b>}} {{}} {{ - }} {{unclosed"
                    .into(),
            body: "<p>{{first  name}} — {{Company}}</p>".into(),
            text: "{{first_name}} — {{Company}}".into(),
            ..Letter::default()
        };
        assert!(letter.to_has_field());
        let missing = table.missing_fields(&letter);
        assert_eq!(missing.len(), 2);
        assert_eq!(missing[0].name, "Missing");
        assert_eq!(missing[0].places, vec![Place::Subject]);
        assert_eq!(missing[1].name, "Company");
        assert_eq!(missing[1].places, vec![Place::Subject, Place::Text]);

        let rendered_html = table.letter_for(&letter, 0, true, true);
        assert_eq!(rendered_html.to, "ada@example.org");
        assert_eq!(rendered_html.body, "<p>Ada &amp; Co — </p>");
        assert_eq!(rendered_html.text, "Ada & Co — ");

        let kept = table.letter_for(&letter, 0, false, false);
        assert_eq!(kept.body, "<p>Ada & Co — {{Company}}</p>");
    }

    #[test]
    fn address_columns_group_table_and_draft_round_trip() {
        let table = group_table(
            [
                ("Ann van Dyke", "ann@example.org"),
                ("bob@example.org", "bob@example.org"),
                ("No Email", "   "),
            ],
            GroupColumns::default(),
        );
        assert_eq!(table.rows.len(), 2);
        assert_eq!(
            table.rows[0],
            vec!["Ann van Dyke", "Ann", "van Dyke", "ann@example.org"]
        );
        assert_eq!(table.rows[1], vec!["", "", "", "bob@example.org"]);
        assert_eq!(table.address_column(simple_email), Some(3));
        assert_eq!(table.address_columns(simple_email), vec![3]);

        let addr = draft_field_address("{{Email}}");
        assert!(addr.ends_with("@buzon.invalid"));
        assert_eq!(field_from_draft("", &addr).as_deref(), Some("{{Email}}"));

        let long_field = format!("{{{{{}}}}}", "a".repeat(40));
        let long_addr = draft_field_address(&long_field);
        assert_eq!(long_addr, "merge@buzon.invalid");
        assert_eq!(
            field_from_draft(&long_field, &long_addr).as_deref(),
            Some(long_field.as_str())
        );
    }
}
