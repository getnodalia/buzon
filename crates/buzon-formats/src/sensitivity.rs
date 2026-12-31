// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Detection of Microsoft Purview (`msip_labels`) and RFC 2156 (`Sensitivity`) labels.

use crate::header_value::unfold;

/// Classification of an RFC 2156 legacy `Sensitivity` header value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacySensitivity {
    Personal,
    Private,
    Confidential,
}

/// Sensitivity label metadata extracted from message headers and persisted in cache.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SensitivityLabel {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tooltip: String,
}

impl SensitivityLabel {
    /// True when this label came from Microsoft Purview (`msip_labels`) with a label GUID.
    pub fn is_purview(&self) -> bool {
        !self.id.is_empty()
    }

    /// Map a legacy RFC 2156 sensitivity name to its structured variant.
    pub fn legacy_kind(&self) -> LegacySensitivity {
        match self.name.as_str() {
            "personal" => LegacySensitivity::Personal,
            "private" => LegacySensitivity::Private,
            _ => LegacySensitivity::Confidential,
        }
    }
}

/// Inspect `parsed` for an active `msip_labels` header, falling back to RFC 2156 `Sensitivity`.
pub fn detect(parsed: &mail_parser::Message<'_>) -> Option<SensitivityLabel> {
    if let Some(raw) = first_header_value(parsed, "msip_labels") {
        if let Some(label) = parse_msip_labels(&raw) {
            return Some(label);
        }
    }

    if let Some(raw) = first_header_value(parsed, "Sensitivity") {
        return parse_rfc2156_sensitivity(&raw);
    }

    None
}

fn first_header_value(parsed: &mail_parser::Message<'_>, target: &str) -> Option<String> {
    let raw_msg = parsed.raw_message();
    for header in parsed.headers() {
        if header.name().eq_ignore_ascii_case(target) {
            let start = header.offset_start() as usize;
            let end = header.offset_end() as usize;
            let slice = raw_msg.get(start..end)?;
            let decoded = String::from_utf8_lossy(slice);
            let unfolded = unfold(&decoded);
            if !unfolded.is_empty() {
                return Some(unfolded);
            }
        }
    }
    None
}

fn parse_msip_labels(value: &str) -> Option<SensitivityLabel> {
    const PREFIX: &str = "MSIP_Label_";
    let mut entries: Vec<(String, bool, String)> = Vec::new();

    for segment in value.split(';') {
        let Some((raw_key, raw_val)) = segment.trim().split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        if key.len() <= PREFIX.len() || !key[..PREFIX.len()].eq_ignore_ascii_case(PREFIX) {
            continue;
        }
        let rest = &key[PREFIX.len()..];
        let Some((raw_id, field)) = rest.rsplit_once('_') else {
            continue;
        };
        let id = raw_id.to_ascii_lowercase();
        let val = raw_val.trim();

        let slot = match entries.iter_mut().find(|(existing, _, _)| *existing == id) {
            Some(found) => found,
            None => {
                entries.push((id, false, String::new()));
                entries.last_mut()?
            }
        };

        if field.eq_ignore_ascii_case("Enabled") {
            slot.1 = val.eq_ignore_ascii_case("true");
        } else if field.eq_ignore_ascii_case("Name") {
            slot.2 = val.to_owned();
        }
    }

    let (id, _, raw_name) = entries.into_iter().find(|(_, enabled, _)| *enabled)?;
    let name = if looks_like_guid(&raw_name) {
        String::new()
    } else {
        raw_name.replace('\\', " / ")
    };

    Some(SensitivityLabel {
        name,
        id,
        color: String::new(),
        tooltip: String::new(),
    })
}

fn parse_rfc2156_sensitivity(value: &str) -> Option<SensitivityLabel> {
    let lower = value.trim().to_ascii_lowercase();
    match lower.as_str() {
        "personal" | "private" | "company-confidential" => Some(SensitivityLabel {
            name: lower,
            id: String::new(),
            color: String::new(),
            tooltip: String::new(),
        }),
        _ => None,
    }
}

fn looks_like_guid(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(idx, &b)| {
        if matches!(idx, 8 | 13 | 18 | 23) {
            b == b'-'
        } else {
            b.is_ascii_hexdigit()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> Option<SensitivityLabel> {
        let msg = mail_parser::MessageParser::default().parse(raw.as_bytes())?;
        detect(&msg)
    }

    #[test]
    fn skips_disabled_msip_label_and_formats_sublabel_path() {
        let raw = concat!(
            "From: a@example.com\r\n",
            "MSIP_Labels: MSIP_Label_11111111-1111-1111-1111-111111111111_Enabled=false;\r\n",
            " MSIP_Label_11111111-1111-1111-1111-111111111111_Name=Old;\r\n",
            " MSIP_Label_AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Enabled=True;\r\n",
            " MSIP_Label_AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Name=Confidential\\Finance;\r\n",
            "\r\nHi\r\n",
        );
        let label = parse(raw).expect("enabled label");
        assert!(label.is_purview());
        assert_eq!(label.id, "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
        assert_eq!(label.name, "Confidential / Finance");
    }

    #[test]
    fn guid_name_in_msip_label_is_cleared_while_id_preserved() {
        let raw = concat!(
            "From: a@example.com\r\n",
            "msip_labels: MSIP_Label_12345678-1234-1234-1234-1234567890ab_Enabled=true;",
            " MSIP_Label_12345678-1234-1234-1234-1234567890ab_Name=12345678-1234-1234-1234-1234567890ab\r\n",
            "\r\nHi\r\n",
        );
        let label = parse(raw).expect("label");
        assert_eq!(label.name, "");
        assert_eq!(label.id, "12345678-1234-1234-1234-1234567890ab");
    }

    #[test]
    fn falls_back_to_rfc2156_and_ignores_normal() {
        let confidential =
            parse("From: a@x.com\r\nSensitivity: Company-Confidential\r\n\r\nHi\r\n")
                .expect("rfc2156");
        assert!(!confidential.is_purview());
        assert_eq!(confidential.name, "company-confidential");
        assert_eq!(confidential.legacy_kind(), LegacySensitivity::Confidential);

        assert!(parse("From: a@x.com\r\nSensitivity: Normal\r\n\r\nHi\r\n").is_none());
    }

    #[test]
    fn serde_json_omits_empty_optional_fields() {
        let label = SensitivityLabel {
            name: "Confidential".into(),
            id: "id-1".into(),
            color: String::new(),
            tooltip: String::new(),
        };
        assert_eq!(
            serde_json::to_string(&label).unwrap(),
            r#"{"name":"Confidential","id":"id-1"}"#
        );
    }
}
