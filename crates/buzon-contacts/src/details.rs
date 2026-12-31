// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Structured contact details, group formats, birthday helpers, and full vCard field parsing.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use buzon_mail_io::compose::recipients::{format_recipient, parse_recipients};

use crate::local::LOCAL_BOOK_UID;
use crate::vcard::{
    property_name, split_unescaped, split_vcard_line, unescape_vcard_text, unfold_vcard,
    vcard_photo_with,
};

/// A single structured vCard `ADR` postal address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Postal {
    pub label: String,
    pub pobox: String,
    pub extended: String,
    pub street: String,
    pub locality: String,
    pub region: String,
    pub code: String,
    pub country: String,
}

impl Postal {
    /// Returns `true` when every address component (excluding `label`) is blank.
    pub fn is_empty(&self) -> bool {
        [
            &self.pobox,
            &self.extended,
            &self.street,
            &self.locality,
            &self.region,
            &self.code,
            &self.country,
        ]
        .iter()
        .all(|part| part.trim().is_empty())
    }

    /// Parses a raw vCard `ADR` value into structured components.
    pub fn from_adr(label: String, raw: &str) -> Self {
        let parts = split_unescaped(raw, ';');
        let get = |idx: usize| -> String {
            parts
                .get(idx)
                .map(|p| unescape_vcard_text(p).trim().to_string())
                .unwrap_or_default()
        };
        Self {
            label,
            pobox: get(0),
            extended: get(1),
            street: get(2),
            locality: get(3),
            region: get(4),
            code: get(5),
            country: get(6),
        }
    }
}

/// A value paired with an optional human label (`Work`, `Home`, `Mobile`, `Fax`, or empty).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Labeled {
    pub label: String,
    pub value: String,
}

/// Representation used to store a contact group in an address book.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupFormat {
    /// Evolution contact list (`X-EVOLUTION-LIST:TRUE` + `EMAIL` member lines).
    Evolution,
    /// Apple/CardDAV group (`X-ADDRESSBOOKSERVER-KIND:group` + `X-ADDRESSBOOKSERVER-MEMBER`).
    Apple,
    /// RFC 6350 vCard 4 group (`KIND:group` + `MEMBER`, read-only in Buzón).
    Kind,
}

/// A single member of a contact group.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub email: String,
    /// Unfolded raw vCard line preserved for round-trip edits.
    pub line: String,
    /// Same-book member contact UID (Apple/CardDAV groups).
    pub uid: String,
    /// Copied `moved_vcard` payload when pulling a cross-book contact into an Apple group.
    pub card: String,
    /// Origin `(book_uid, contact_uid)` when known.
    pub source: Option<(String, String)>,
}

impl Member {
    /// Returns `true` when two members refer to the same person/card.
    pub fn same(&self, other: &Member) -> bool {
        (!self.uid.is_empty() && self.uid == other.uid)
            || (!self.email.is_empty() && self.email.eq_ignore_ascii_case(&other.email))
            || (self.source.is_some() && self.source == other.source)
    }

    /// Stable identifier for this member's card inside `book_uid`, if it has a `uid`.
    pub fn card_key(&self, book_uid: &str) -> Option<String> {
        if self.uid.is_empty() {
            None
        } else {
            Some(format!("card:{book_uid}:{}", self.uid))
        }
    }
}

/// Full parsed details of a person or contact group.
///
/// Field declaration order is pinned by the `Debug` golden fixture `testdata/parsed.txt`.
#[derive(Debug, Clone, Default)]
pub struct ContactDetails {
    pub name: String,
    pub nickname: String,
    pub org: String,
    pub title: String,
    pub birthday: String,
    pub note: String,
    pub emails: Vec<Labeled>,
    pub phones: Vec<Labeled>,
    pub addresses: Vec<Labeled>,
    pub postal: Vec<Postal>,
    pub birthday_raw: String,
    pub urls: Vec<String>,
    pub photo: Option<Vec<u8>>,
    pub photo_key: u64,
    pub book_uid: String,
    pub book_name: String,
    pub eds_uid: String,
    pub raw_vcard: String,
    pub group: Option<GroupFormat>,
    pub members: Vec<Member>,
    pub member_refs: Vec<(String, String)>,
    pub hidden_members: Vec<String>,
    pub hide_addresses: bool,
}

impl ContactDetails {
    /// Returns `true` if a photo is loaded or flagged as present via `photo_key`.
    pub fn has_photo(&self) -> bool {
        self.photo.is_some() || self.photo_key != 0
    }

    /// Returns cached photo bytes, or lazily decodes them from `raw_vcard`.
    pub fn photo_bytes(&self) -> Option<Vec<u8>> {
        if self.photo.is_some() || self.photo_key == 0 {
            return self.photo.clone();
        }
        vcard_photo_with(&self.raw_vcard, self.book_uid != LOCAL_BOOK_UID)
    }

    /// Primary email address, if any.
    pub fn primary_email(&self) -> Option<&str> {
        self.emails.first().map(|e| e.value.as_str())
    }

    /// Returns `true` when this entry represents a contact group.
    pub fn is_group(&self) -> bool {
        self.group.is_some()
    }

    /// Returns `true` when Buzón supports editing this group format.
    pub fn group_editable(&self) -> bool {
        matches!(
            self.group,
            Some(GroupFormat::Evolution | GroupFormat::Apple)
        )
    }

    /// Unique key identifying this card across books.
    pub fn grouped_key(&self) -> String {
        format!("card:{}:{}", self.book_uid, self.eds_uid)
    }

    /// Iterator over group members that have a non-empty email address.
    pub fn reachable(&self) -> impl Iterator<Item = &Member> {
        self.members.iter().filter(|m| !m.email.is_empty())
    }

    /// Formatted RFC 5322 recipient list for all reachable members.
    pub fn members_field(&self) -> String {
        self.reachable()
            .map(|m| format_recipient(&m.name, &m.email))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Stable non-zero content hash for a photo byte slice (`0` means "no photo").
pub fn photo_key(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish().max(1)
}

/// Parses a vCard `BDAY` value (`YYYY-MM-DD`, `YYYYMMDD`, `--MM-DD`, `--MMDD`, with optional
/// `T...` time suffix) into `(optional_year, month, day)`.
pub fn birthday_parts(raw: &str) -> Option<(Option<i32>, u32, u32)> {
    let date_part = raw.split('T').next().unwrap_or(raw).trim();
    let digits: String = date_part.chars().filter(|c| c.is_ascii_digit()).collect();
    if date_part.starts_with("--") && digits.len() == 4 {
        let month: u32 = digits[0..2].parse().ok()?;
        let day: u32 = digits[2..4].parse().ok()?;
        if (1..=12).contains(&month) && (1..=31).contains(&day) {
            return Some((None, month, day));
        }
        return None;
    }
    if digits.len() == 8 {
        let year: i32 = digits[0..4].parse().ok()?;
        let month: u32 = digits[4..6].parse().ok()?;
        let day: u32 = digits[6..8].parse().ok()?;
        if (1..=12).contains(&month) && (1..=31).contains(&day) {
            return Some((Some(year), month, day));
        }
    }
    None
}

/// Formats birthday parts back to RFC 6350 `BDAY` syntax (`YYYY-MM-DD` or `--MM-DD`).
pub fn birthday_value(year: Option<i32>, month: u32, day: u32) -> String {
    match year {
        Some(y) => format!("{y:04}-{month:02}-{day:02}"),
        None => format!("--{month:02}-{day:02}"),
    }
}

/// Returns `true` when `(year, month, day)` is a valid Gregorian calendar date.
/// When `year` is `None`, leap year `2000` is used so `--02-29` is valid.
pub fn is_valid_calendar_date(year: Option<i32>, month: u32, day: u32) -> bool {
    let y = year.unwrap_or(2000);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0) {
                29
            } else {
                28
            }
        }
        _ => return false,
    };
    (1..=max_day).contains(&day)
}

/// Default pure-Rust fallback birthday formatter (returns ISO form when valid, raw otherwise).
pub fn default_pretty_birthday(raw: &str) -> String {
    let Some((year, month, day)) = birthday_parts(raw) else {
        return raw.to_string();
    };
    if !is_valid_calendar_date(year, month, day) {
        return raw.to_string();
    }
    birthday_value(year, month, day)
}

/// Maps vCard property parameters to Buzón's display label in fixed priority order.
pub fn vcard_type_label(params: &[&str]) -> String {
    let joined = params.join(";").to_ascii_uppercase();
    if joined.contains("CELL") {
        "Mobile".into()
    } else if joined.contains("HOME") {
        "Home".into()
    } else if joined.contains("WORK") {
        "Work".into()
    } else if joined.contains("FAX") {
        "Fax".into()
    } else {
        String::new()
    }
}

/// Parses a vCard into [`ContactDetails`] using `default_pretty_birthday` for `BDAY`.
pub fn parse_vcard_fields(vcard: &str) -> Option<ContactDetails> {
    parse_vcard_fields_with(vcard, default_pretty_birthday)
}

/// Parses a vCard into [`ContactDetails`], formatting `BDAY` via `format_birthday`.
pub fn parse_vcard_fields_with<F>(vcard: &str, mut format_birthday: F) -> Option<ContactDetails>
where
    F: FnMut(&str) -> String,
{
    let unfolded = unfold_vcard(vcard);
    let mut c = ContactDetails::default();
    let mut show_addresses: Option<bool> = None;
    let mut email_lines: Vec<(String, Vec<String>, String)> = Vec::new();

    for raw_line in unfolded.lines() {
        let line = raw_line.trim_end_matches('\r');
        let Some((prop, raw_val)) = split_vcard_line(line) else {
            continue;
        };
        let prop_upper = property_name(prop).trim().to_ascii_uppercase();
        let params: Vec<&str> = prop.split(';').skip(1).collect();
        let value = unescape_vcard_text(raw_val.trim());
        if value.is_empty() {
            continue;
        }

        match prop_upper.as_str() {
            "X-EVOLUTION-LIST" => {
                if value.eq_ignore_ascii_case("true") {
                    c.group = Some(GroupFormat::Evolution);
                }
            }
            "X-EVOLUTION-LIST-SHOW-ADDRESSES" => {
                show_addresses = Some(value.eq_ignore_ascii_case("true"));
            }
            "X-ADDRESSBOOKSERVER-KIND" => {
                if value.eq_ignore_ascii_case("group") {
                    c.group.get_or_insert(GroupFormat::Apple);
                }
            }
            "KIND" => {
                if value.eq_ignore_ascii_case("group") {
                    c.group.get_or_insert(GroupFormat::Kind);
                }
            }
            "MEMBER" | "X-ADDRESSBOOKSERVER-MEMBER" => {
                if value.len() >= 7 && value[..7].eq_ignore_ascii_case("mailto:") {
                    let email = value[7..].trim();
                    if email.contains('@')
                        && !c
                            .members
                            .iter()
                            .any(|m| m.email.eq_ignore_ascii_case(email))
                    {
                        c.members.push(Member {
                            name: String::new(),
                            email: email.to_string(),
                            line: line.to_string(),
                            ..Member::default()
                        });
                    }
                } else {
                    let uid = if value.len() >= 9 && value[..9].eq_ignore_ascii_case("urn:uuid:") {
                        value[9..].trim()
                    } else {
                        value.trim()
                    };
                    if !uid.is_empty() {
                        c.member_refs.push((uid.to_string(), line.to_string()));
                    }
                }
            }
            "UID" => {
                if c.eds_uid.is_empty() {
                    c.eds_uid = value;
                }
            }
            "FN" => {
                c.name = value;
            }
            "NICKNAME" => {
                if c.nickname.is_empty() {
                    c.nickname = value;
                }
            }
            "ORG" => {
                let org = value.split(';').next().unwrap_or("").trim();
                if !org.is_empty() {
                    c.org = org.to_string();
                }
            }
            "TITLE" => {
                if c.title.is_empty() {
                    c.title = value;
                }
            }
            "BDAY" => {
                c.birthday = format_birthday(&value);
                c.birthday_raw = value;
            }
            "NOTE" => {
                if c.note.is_empty() {
                    c.note = value;
                }
            }
            "EMAIL" => {
                email_lines.push((
                    line.to_string(),
                    params.iter().map(|p| (*p).to_string()).collect(),
                    value.clone(),
                ));
                if value.contains('@') && !c.emails.iter().any(|e| e.value == value) {
                    c.emails.push(Labeled {
                        label: vcard_type_label(&params),
                        value,
                    });
                }
            }
            "TEL" => {
                if !c.phones.iter().any(|p| p.value == value) {
                    c.phones.push(Labeled {
                        label: vcard_type_label(&params),
                        value,
                    });
                }
            }
            "URL" => {
                if !c.urls.iter().any(|u| u == &value) {
                    c.urls.push(value);
                }
            }
            "ADR" => {
                let display = raw_val
                    .trim()
                    .split(';')
                    .map(|p| unescape_vcard_text(p).trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
                if !display.is_empty() && !c.addresses.iter().any(|a| a.value == display) {
                    let label = vcard_type_label(&params);
                    c.addresses.push(Labeled {
                        label: label.clone(),
                        value: display,
                    });
                    c.postal.push(Postal::from_adr(label, raw_val.trim()));
                }
            }
            _ => {}
        }
    }

    if let Some(format) = c.group {
        if c.name.trim().is_empty() {
            return None;
        }
        match format {
            GroupFormat::Evolution => {
                c.hide_addresses = show_addresses != Some(true);
                for (line, params, value) in email_lines {
                    if let Some(member) = evolution_member(&line, &params, &value) {
                        if !c
                            .members
                            .iter()
                            .any(|m| m.email.eq_ignore_ascii_case(&member.email))
                        {
                            c.members.push(member);
                        }
                    }
                }
            }
            GroupFormat::Apple | GroupFormat::Kind => {
                c.hide_addresses = show_addresses == Some(false);
            }
        }
        c.emails.clear();
        return Some(c);
    }

    if c.name.trim().is_empty() {
        c.name = c
            .primary_email()
            .map(str::to_string)
            .or_else(|| (!c.nickname.is_empty()).then(|| c.nickname.clone()))
            .or_else(|| (!c.org.is_empty()).then(|| c.org.clone()))
            .or_else(|| c.phones.first().map(|p| p.value.clone()))
            .unwrap_or_default();
        if c.name.trim().is_empty() {
            return None;
        }
    }

    Some(c)
}

fn evolution_member(line: &str, params: &[String], value: &str) -> Option<Member> {
    if let Some((name, email)) = parse_recipients(value)
        .into_iter()
        .find(|(_, addr)| addr.contains('@'))
    {
        return Some(Member {
            name,
            email,
            line: line.to_string(),
            ..Member::default()
        });
    }
    let mut dest_email = String::new();
    let mut dest_name = String::new();
    for param in params {
        if let Some((k, v)) = param.split_once('=') {
            let unquoted = unescape_vcard_text(v.trim().trim_matches('"'));
            if k.trim().eq_ignore_ascii_case("X-EVOLUTION-DEST-EMAIL") {
                dest_email = unquoted;
            } else if k.trim().eq_ignore_ascii_case("X-EVOLUTION-DEST-NAME") {
                dest_name = unquoted;
            }
        }
    }
    if dest_email.contains('@') {
        Some(Member {
            name: dest_name,
            email: dest_email,
            line: line.to_string(),
            ..Member::default()
        })
    } else {
        None
    }
}

/// Resolves UID-based `member_refs` using `lookup(uid) -> Option<(name, email)>`.
/// Unmatched or duplicate lines are preserved in `hidden_members`.
pub fn resolve_members<F>(c: &mut ContactDetails, mut lookup: F)
where
    F: FnMut(&str) -> Option<(String, String)>,
{
    let refs = std::mem::take(&mut c.member_refs);
    for (uid, line) in refs {
        if let Some((name, email)) = lookup(&uid) {
            let email_dup = !email.is_empty()
                && c.members
                    .iter()
                    .any(|m| m.email.eq_ignore_ascii_case(&email));
            let uid_dup = c.members.iter().any(|m| m.uid == uid);
            if !email_dup && !uid_dup {
                c.members.push(Member {
                    name,
                    email,
                    line,
                    uid,
                    ..Member::default()
                });
                continue;
            }
        }
        c.hidden_members.push(line);
    }
}

/// Resolves UID-based group members within a single address book's parsed cards.
pub fn resolve_book_members(cards: &mut [ContactDetails]) {
    let people: std::collections::HashMap<String, (String, String)> = cards
        .iter()
        .filter(|c| !c.is_group() && !c.eds_uid.is_empty())
        .map(|c| {
            (
                c.eds_uid.clone(),
                (
                    c.name.clone(),
                    c.primary_email().unwrap_or_default().to_string(),
                ),
            )
        })
        .collect();
    for card in cards.iter_mut() {
        if card.is_group() && !card.member_refs.is_empty() {
            resolve_members(card, |uid| people.get(uid).cloned());
        }
    }
}

/// Parses a person (non-group) vCard and returns `(name, primary_email)`.
pub fn person_address(vcard: &str) -> Option<(String, String)> {
    parse_vcard_fields(vcard)
        .filter(|c| !c.is_group())
        .map(|c| {
            (
                c.name.clone(),
                c.primary_email().unwrap_or_default().to_string(),
            )
        })
}
