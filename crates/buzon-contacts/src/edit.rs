// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure vCard builders, patchers, move sanitizers, and EDS S-expression helpers.

use base64::Engine;
use buzon_mail_io::compose::recipients::format_recipient;

use crate::details::{parse_vcard_fields, ContactDetails, Labeled, Member, Postal};
use crate::vcard::{escape_vcard_text, property_name, split_vcard_line};

/// Minimal blank vCard 3.0 skeleton.
pub const EMPTY_VCARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nEND:VCARD\r\n";

/// Photo mutation requested when editing a contact.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PhotoEdit {
    #[default]
    Keep,
    Remove,
    Set(Vec<u8>),
}

/// Structured fields written by the contact editor.
#[derive(Debug, Clone, Default)]
pub struct ContactEdit {
    pub name: String,
    pub nickname: String,
    pub org: String,
    pub title: String,
    pub note: String,
    pub emails: Vec<Labeled>,
    pub phones: Vec<Labeled>,
    pub urls: Vec<String>,
    pub addresses: Vec<Postal>,
    pub birthday: String,
    pub photo: PhotoEdit,
}

/// Structured fields written by the group editor.
#[derive(Debug, Clone, Default)]
pub struct GroupEdit {
    pub name: String,
    pub members: Vec<Member>,
    pub hide_addresses: bool,
    pub kept: Vec<String>,
}

/// Outcome of adding an email address to an address book via `add_or_merge`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddOutcome {
    Created,
    Merged(String),
    AlreadyPresent(String),
}

fn type_param_for(label: &str) -> &'static str {
    match label {
        "Home" => ";TYPE=HOME",
        "Work" => ";TYPE=WORK",
        "Mobile" => ";TYPE=CELL",
        "Fax" => ";TYPE=FAX",
        _ => "",
    }
}

fn kept_lines_by<F>(original: &str, mut drop_prop: F) -> Vec<String>
where
    F: FnMut(&str) -> bool,
{
    // Each property with its continuation lines. A long one can be folded
    // before its ':' or inside its name, so it is named from the unfolded text.
    let mut properties: Vec<Vec<&str>> = Vec::new();
    for raw_line in original.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        match properties.last_mut() {
            Some(property) if line.starts_with([' ', '\t']) => property.push(line),
            _ => properties.push(vec![line]),
        }
    }

    let mut kept = Vec::new();
    for property in properties {
        let mut unfolded = String::new();
        for (i, line) in property.iter().enumerate() {
            unfolded.push_str(if i == 0 { line } else { &line[1..] });
        }
        if unfolded.trim().eq_ignore_ascii_case("END:VCARD") {
            break;
        }
        let name = split_vcard_line(&unfolded)
            .map(|(p, _)| property_name(p).trim().to_ascii_uppercase())
            .unwrap_or_default();
        if !drop_prop(&name) {
            kept.extend(property.into_iter().map(str::to_string));
        }
    }
    kept
}

fn push_crlf(out: &mut String, line: &str) {
    out.push_str(line);
    out.push_str("\r\n");
}

fn photo_vcard_type(bytes: &[u8]) -> &'static str {
    match buzon_models::image_ext(bytes) {
        "png" => "PNG",
        "gif" => "GIF",
        _ => "JPEG",
    }
}

fn moved_photo_vcard_type(bytes: &[u8]) -> String {
    let upper = buzon_models::image_ext(bytes).to_ascii_uppercase();
    if upper == "JPG" {
        "JPEG".into()
    } else {
        upper
    }
}

/// Patches an existing person vCard with `edit`, preserving unknown properties verbatim.
pub fn patched_vcard(original: &str, edit: &ContactEdit) -> String {
    let drop_photo = edit.photo != PhotoEdit::Keep;
    let kept = kept_lines_by(original, |prop| {
        matches!(
            prop,
            "FN" | "N"
                | "NICKNAME"
                | "ORG"
                | "TITLE"
                | "NOTE"
                | "EMAIL"
                | "TEL"
                | "URL"
                | "ADR"
                | "BDAY"
        ) || (drop_photo && matches!(prop, "PHOTO" | "X-IMAGETYPE" | "X-IMAGEHASH"))
    });

    let mut out = String::new();
    for line in kept {
        push_crlf(&mut out, &line);
    }

    let trimmed_name = edit.name.trim();
    let fn_value = if !trimmed_name.is_empty() {
        trimmed_name.to_string()
    } else if !edit.org.trim().is_empty() {
        edit.org.trim().to_string()
    } else if !edit.nickname.trim().is_empty() {
        edit.nickname.trim().to_string()
    } else if let Some(email) = edit
        .emails
        .iter()
        .map(|e| e.value.trim())
        .find(|v| !v.is_empty())
    {
        email.to_string()
    } else if let Some(phone) = edit
        .phones
        .iter()
        .map(|p| p.value.trim())
        .find(|v| !v.is_empty())
    {
        phone.to_string()
    } else {
        String::new()
    };

    push_crlf(&mut out, &format!("FN:{}", escape_vcard_text(&fn_value)));

    let (family, given) = if trimmed_name.is_empty() {
        (String::new(), String::new())
    } else {
        let words: Vec<&str> = trimmed_name.split_whitespace().collect();
        if words.len() > 1 {
            let fam = words[words.len() - 1].to_string();
            let giv = words[..words.len() - 1].join(" ");
            (fam, giv)
        } else {
            (
                String::new(),
                words.first().copied().unwrap_or("").to_string(),
            )
        }
    };
    push_crlf(
        &mut out,
        &format!(
            "N:{};{};;;",
            escape_vcard_text(&family),
            escape_vcard_text(&given)
        ),
    );

    for addr in &edit.addresses {
        if addr.is_empty() {
            continue;
        }
        let tp = type_param_for(&addr.label);
        push_crlf(
            &mut out,
            &format!(
                "ADR{tp}:{};{};{};{};{};{};{}",
                escape_vcard_text(addr.pobox.trim()),
                escape_vcard_text(addr.extended.trim()),
                escape_vcard_text(addr.street.trim()),
                escape_vcard_text(addr.locality.trim()),
                escape_vcard_text(addr.region.trim()),
                escape_vcard_text(addr.code.trim()),
                escape_vcard_text(addr.country.trim()),
            ),
        );
    }

    let bday = edit.birthday.trim();
    if !bday.is_empty() {
        push_crlf(&mut out, &format!("BDAY:{bday}"));
    }

    if let PhotoEdit::Set(bytes) = &edit.photo {
        let kind = photo_vcard_type(bytes);
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        push_crlf(&mut out, &format!("PHOTO;ENCODING=b;TYPE={kind}:{encoded}"));
    }

    if !edit.nickname.trim().is_empty() {
        push_crlf(
            &mut out,
            &format!("NICKNAME:{}", escape_vcard_text(edit.nickname.trim())),
        );
    }
    if !edit.org.trim().is_empty() {
        push_crlf(
            &mut out,
            &format!("ORG:{};", escape_vcard_text(edit.org.trim())),
        );
    }
    if !edit.title.trim().is_empty() {
        push_crlf(
            &mut out,
            &format!("TITLE:{}", escape_vcard_text(edit.title.trim())),
        );
    }
    if !edit.note.trim().is_empty() {
        push_crlf(
            &mut out,
            &format!("NOTE:{}", escape_vcard_text(edit.note.trim())),
        );
    }
    for email in &edit.emails {
        let val = email.value.trim();
        if !val.is_empty() {
            let tp = type_param_for(&email.label);
            push_crlf(&mut out, &format!("EMAIL{tp}:{}", escape_vcard_text(val)));
        }
    }
    for phone in &edit.phones {
        let val = phone.value.trim();
        if !val.is_empty() {
            let tp = type_param_for(&phone.label);
            push_crlf(&mut out, &format!("TEL{tp}:{}", escape_vcard_text(val)));
        }
    }
    for url in &edit.urls {
        let val = url.trim();
        if !val.is_empty() {
            push_crlf(&mut out, &format!("URL:{}", escape_vcard_text(val)));
        }
    }

    push_crlf(&mut out, "END:VCARD");
    out
}

/// Builds a brand-new person vCard from `edit`.
pub fn new_vcard(edit: &ContactEdit) -> String {
    patched_vcard(EMPTY_VCARD, edit)
}

fn sanitize_param(s: &str) -> String {
    s.chars()
        .filter(|&c| c != '"' && c != '\r' && c != '\n')
        .collect()
}

/// Patches an Evolution contact-list vCard with `edit`.
pub fn patched_group_vcard(original: &str, edit: &GroupEdit) -> String {
    let kept = kept_lines_by(original, |prop| {
        matches!(
            prop,
            "FN" | "N"
                | "X-EVOLUTION-FILE-AS"
                | "X-EVOLUTION-LIST"
                | "X-EVOLUTION-LIST-SHOW-ADDRESSES"
                | "EMAIL"
                | "KIND"
        )
    });

    let mut out = String::new();
    for line in kept {
        push_crlf(&mut out, &line);
    }

    let name_esc = escape_vcard_text(edit.name.trim());
    push_crlf(&mut out, &format!("FN:{name_esc}"));
    push_crlf(&mut out, "N:;;;;");
    push_crlf(&mut out, &format!("X-EVOLUTION-FILE-AS:{name_esc}"));
    push_crlf(&mut out, "X-EVOLUTION-LIST:TRUE");
    push_crlf(
        &mut out,
        if edit.hide_addresses {
            "X-EVOLUTION-LIST-SHOW-ADDRESSES:FALSE"
        } else {
            "X-EVOLUTION-LIST-SHOW-ADDRESSES:TRUE"
        },
    );

    for member in &edit.members {
        if !member.line.is_empty() {
            push_crlf(&mut out, &member.line);
            continue;
        }
        let email = member.email.trim();
        if email.is_empty() {
            continue;
        }
        let name = member.name.trim();
        let email_param = sanitize_param(email);
        let formatted = format_recipient(name, email);
        let value = escape_vcard_text(&formatted);
        if !name.is_empty() {
            let name_param = sanitize_param(name);
            push_crlf(
                &mut out,
                &format!(
                    "EMAIL;X-EVOLUTION-DEST-NAME=\"{name_param}\";X-EVOLUTION-DEST-EMAIL=\"{email_param}\":{value}"
                ),
            );
        } else {
            push_crlf(
                &mut out,
                &format!("EMAIL;X-EVOLUTION-DEST-EMAIL=\"{email_param}\":{value}"),
            );
        }
    }

    push_crlf(&mut out, "END:VCARD");
    out
}

/// Builds a brand-new Evolution contact-list vCard from `edit`.
pub fn new_group_vcard(edit: &GroupEdit) -> String {
    patched_group_vcard(EMPTY_VCARD, edit)
}

/// Patches an Apple / CardDAV group vCard with `edit`.
pub fn patched_apple_group(original: &str, edit: &GroupEdit) -> String {
    let kept = kept_lines_by(original, |prop| {
        matches!(
            prop,
            "FN" | "N"
                | "X-ADDRESSBOOKSERVER-KIND"
                | "X-ADDRESSBOOKSERVER-MEMBER"
                | "X-EVOLUTION-LIST-SHOW-ADDRESSES"
        )
    });

    let mut out = String::new();
    for line in kept {
        push_crlf(&mut out, &line);
    }

    let name_esc = escape_vcard_text(edit.name.trim());
    push_crlf(&mut out, &format!("FN:{name_esc}"));
    push_crlf(&mut out, &format!("N:{name_esc};;;;"));
    push_crlf(&mut out, "X-ADDRESSBOOKSERVER-KIND:group");
    if edit.hide_addresses {
        push_crlf(&mut out, "X-EVOLUTION-LIST-SHOW-ADDRESSES:FALSE");
    }

    for member in &edit.members {
        if !member.line.is_empty() {
            push_crlf(&mut out, &member.line);
        } else if !member.uid.is_empty() {
            push_crlf(
                &mut out,
                &format!("X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:{}", member.uid),
            );
        }
    }
    for extra in &edit.kept {
        push_crlf(&mut out, extra);
    }

    push_crlf(&mut out, "END:VCARD");
    out
}

/// Produces a book-independent copy of `c` ready to insert into another address book.
pub fn moved_vcard(c: &ContactDetails) -> String {
    let kept = kept_lines_by(&c.raw_vcard, |prop| {
        matches!(
            prop,
            "UID" | "REV" | "PHOTO" | "X-IMAGETYPE" | "X-IMAGEHASH"
        ) || prop.starts_with("X-EVOLUTION-WEBDAV")
            || prop.starts_with("X-EVOLUTION-GOOGLE")
            || prop.starts_with("X-EVOLUTION-M365")
    });

    let mut out = String::new();
    for line in kept {
        push_crlf(&mut out, &line);
    }
    if let Some(bytes) = c.photo_bytes() {
        let kind = moved_photo_vcard_type(&bytes);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
        push_crlf(&mut out, &format!("PHOTO;ENCODING=b;TYPE={kind}:{encoded}"));
    }
    push_crlf(&mut out, "END:VCARD");
    out
}

/// Builds a minimal vCard for a single `(name, email)` pair.
pub fn vcard_for(name: &str, email: &str) -> String {
    let shown = if name.trim().is_empty() {
        email.trim()
    } else {
        name.trim()
    };
    let shown_esc = escape_vcard_text(shown);
    let email_esc = escape_vcard_text(email.trim());
    format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:{shown_esc}\r\nN:;{shown_esc};;;\r\nEMAIL;TYPE=INTERNET:{email_esc}\r\nEND:VCARD\r\n"
    )
}

/// Appends `EMAIL;TYPE=INTERNET:{email}` immediately before the last `END:VCARD` marker.
pub fn add_email_to_vcard(vcard: &str, email: &str) -> String {
    let Some(pos) = vcard.rfind("END:VCARD") else {
        return vcard.to_string();
    };
    let head = &vcard[..pos];
    let tail = &vcard[pos..];
    let sep = if head.ends_with('\n') || head.is_empty() {
        ""
    } else {
        "\r\n"
    };
    format!(
        "{head}{sep}EMAIL;TYPE=INTERNET:{}\r\n{tail}",
        escape_vcard_text(email.trim())
    )
}

/// Escapes `\` and `"` inside an Evolution Data Server S-expression string literal.
pub fn sexpr_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Finds the first non-group vCard in `vcards` whose full name matches `name` (case-insensitive).
pub fn merge_target<'a>(vcards: &'a [String], name: &str) -> Option<&'a str> {
    let target = name.trim();
    if target.is_empty() {
        return None;
    }
    vcards.iter().map(String::as_str).find(|card| {
        parse_vcard_fields(card)
            .filter(|c| !c.is_group())
            .is_some_and(|c| c.name.trim().eq_ignore_ascii_case(target))
    })
}
