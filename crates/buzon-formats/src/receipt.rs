// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Read receipts: message disposition notifications (RFC 8098). Both ends of
//! them: the request a message carries, the report that answers it, and the
//! report that comes back for a message of ours.

use mail_parser::{HeaderValue, Message, MessageParser, MessagePart, MimeHeaders};

/// A sender asking to be told that their message was read.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReceiptRequest {
    /// Where the report goes, comma separated if there are several addresses.
    pub to: String,
    /// The one address asked for is the one the message was sent from. When it
    /// is not, RFC 8098 §2.1 forbids answering without asking the reader.
    #[serde(default)]
    pub matches_return_path: bool,
    /// The `Original-Recipient` header, to be quoted in the report.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub original_recipient: String,
    /// The `Message-ID` of the message asking, without angle brackets.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message_id: String,
}

/// A report saying that one of our messages was shown to somebody.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadReport {
    /// The message that was read, without angle brackets.
    pub message_id: String,
    /// Who read it.
    pub by: String,
    /// When the report says it was written, in Unix seconds; 0 if it does not.
    pub at: i64,
}

/// The request in `message`, if it carries one.
pub fn detect(message: &Message<'_>) -> Option<ReceiptRequest> {
    let wanted = addresses(&header(message, "Disposition-Notification-To")?);
    if wanted.is_empty() {
        return None;
    }
    let return_path = header(message, "Return-Path").map(|path| addresses(&path));
    let matches_return_path = matches!(
        (wanted.as_slice(), return_path.as_deref()),
        ([only], Some([path, ..])) if only.eq_ignore_ascii_case(path)
    );
    Some(ReceiptRequest {
        to: wanted.join(", "),
        matches_return_path,
        original_recipient: header(message, "Original-Recipient").unwrap_or_default(),
        message_id: message.message_id().unwrap_or_default().to_string(),
    })
}

/// The read receipt in `message`, if it is one saying a message was displayed.
/// A report of anything else, such as a deletion unread, is not one.
pub fn read_report(message: &Message<'_>) -> Option<ReadReport> {
    let part = message.parts.iter().find(|part| is_report_part(part))?;
    let fields = fields(&String::from_utf8_lossy(part.contents()));
    let field = |name: &str| {
        fields
            .iter()
            .find(|(field, _)| field.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    };

    // `action-mode/sending-mode; disposition-type/modifier`
    let (_mode, kind) = field("Disposition")?.split_once(';')?;
    let kind = kind.split('/').next().unwrap_or_default().trim();
    if !kind.eq_ignore_ascii_case("displayed") {
        return None;
    }

    let message_id = field("Original-Message-ID")
        .map(bare)
        .filter(|id| !id.is_empty())
        .or_else(|| match message.in_reply_to() {
            HeaderValue::Text(id) => Some(id.as_ref()),
            HeaderValue::TextList(ids) => ids.first().map(AsRef::as_ref),
            _ => None,
        })?
        .to_string();

    // `address-type; address`
    let by = field("Final-Recipient")
        .map(|value| bare(value.split_once(';').map_or(value, |(_, address)| address)))
        .filter(|address| !address.is_empty())
        .or_else(|| message.from()?.first()?.address())
        .unwrap_or_default()
        .to_string();

    Some(ReadReport {
        message_id,
        by,
        at: message.date().map_or(0, |date| date.to_timestamp()),
    })
}

/// The `message/disposition-notification` part that answers `request`.
/// `recipient` is the reader's address; `automatic` says the report goes out
/// without the reader having been asked.
pub fn report_fields(
    recipient: &str,
    request: &ReceiptRequest,
    message_id: &str,
    automatic: bool,
) -> String {
    let mut out = String::from("Reporting-UA: Buzon\r\n");
    let mut field = |name: &str, value: &str| {
        out.push_str(name);
        out.push_str(": ");
        // A value from a message must not be able to start a field of its own.
        out.extend(value.chars().filter(|c| !matches!(c, '\r' | '\n' | '\0')));
        out.push_str("\r\n");
    };
    if !request.original_recipient.is_empty() {
        field("Original-Recipient", &request.original_recipient);
    }
    field("Final-Recipient", &format!("rfc822;{recipient}"));
    let id = bare(message_id);
    if !id.is_empty() {
        field("Original-Message-ID", &format!("<{id}>"));
    }
    let sending = if automatic {
        "MDN-sent-automatically"
    } else {
        "MDN-sent-manually"
    };
    field(
        "Disposition",
        &format!("manual-action/{sending}; displayed"),
    );
    out
}

/// Whether a MIME part is the machine-readable half of a receipt, which is not
/// something to offer as an attachment.
pub fn is_report_part(part: &MessagePart<'_>) -> bool {
    part.content_type().is_some_and(|content| {
        content.ctype().eq_ignore_ascii_case("message")
            && content
                .subtype()
                .is_some_and(|subtype| subtype.eq_ignore_ascii_case("disposition-notification"))
    })
}

/// The first header of that name, unfolded.
fn header(message: &Message<'_>, name: &str) -> Option<String> {
    let (_, value) = message
        .headers_raw()
        .find(|(header, _)| header.eq_ignore_ascii_case(name))?;
    Some(unfold(value).trim().to_string())
}

/// Folded lines put back together (RFC 5322 §2.2.3).
fn unfold(value: &str) -> String {
    value
        .chars()
        .filter(|c| !matches!(c, '\r' | '\n'))
        .collect()
}

/// The addresses in an address list, whatever names and comments surround them.
fn addresses(value: &str) -> Vec<String> {
    let as_header = format!("To: {value}\r\n\r\n");
    let Some(parsed) = MessageParser::default().parse(as_header.as_bytes()) else {
        return Vec::new();
    };
    parsed
        .to()
        .into_iter()
        .flat_map(|list| list.iter())
        .filter_map(|address| address.address())
        .filter(|address| address.contains('@'))
        .map(str::to_string)
        .collect()
}

/// A message id or address without its angle brackets. Of several, the first.
fn bare(value: &str) -> &str {
    let value = value.trim();
    match value.strip_prefix('<') {
        Some(inner) => inner.split('>').next().unwrap_or(inner).trim(),
        None => value,
    }
}

/// The `Name: value` fields of the first block that has any.
fn fields(body: &str) -> Vec<(String, String)> {
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in body.lines() {
        if line.trim().is_empty() {
            if fields.is_empty() {
                continue;
            }
            break;
        }
        match fields.last_mut() {
            Some((_, value)) if line.starts_with([' ', '\t']) => value.push_str(line),
            _ => {
                if let Some((name, value)) = line.split_once(':') {
                    fields.push((name.trim().to_string(), value.to_string()));
                }
            }
        }
    }
    for (_, value) in &mut fields {
        *value = value.trim().to_string();
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> Message<'_> {
        MessageParser::default().parse(raw.as_bytes()).unwrap()
    }

    fn request(headers: &str) -> Option<ReceiptRequest> {
        detect(&parse(&format!(
            "Message-ID: <id1@x.org>\r\n{headers}\r\nbody\r\n"
        )))
    }

    fn report(headers: &str, fields: &str) -> Option<ReadReport> {
        let raw = format!(
            "From: Reader <r@y.org>\r\n{headers}Content-Type: multipart/report; \
             report-type=disposition-notification; boundary=b\r\n\r\n--b\r\n\
             Content-Type: text/plain\r\n\r\nread\r\n--b\r\n\
             Content-Type: message/disposition-notification\r\n\r\n{fields}\r\n--b--\r\n"
        );
        read_report(&parse(&raw))
    }

    const DISPLAYED: &str = "Disposition: manual-action/MDN-sent-manually; displayed";

    #[test]
    fn a_request_says_where_the_report_goes() {
        let asked = request(
            "Disposition-Notification-To:\r\n \"Bob, B.\" <b@y.org>\r\n\
             Return-Path: <B@Y.org>\r\n",
        )
        .unwrap();
        assert_eq!(asked.to, "b@y.org");
        assert_eq!(asked.message_id, "id1@x.org");
        assert!(asked.matches_return_path);
    }

    #[test]
    fn only_the_sender_alone_matches_the_return_path() {
        for headers in [
            "Disposition-Notification-To: b@y.org\r\n",
            "Disposition-Notification-To: b@y.org\r\nReturn-Path: <>\r\n",
            "Disposition-Notification-To: b@y.org\r\nReturn-Path: <z@y.org>\r\n",
            "Disposition-Notification-To: b@y.org, c@y.org\r\nReturn-Path: <b@y.org>\r\n",
        ] {
            assert!(!request(headers).unwrap().matches_return_path, "{headers}");
        }
    }

    #[test]
    fn no_address_is_no_request() {
        for value in ["", "<>", "nobody", "undisclosed:;"] {
            let headers = format!("Disposition-Notification-To: {value}\r\n");
            assert_eq!(request(&headers), None, "{value:?}");
        }
        let group = request("Disposition-Notification-To: g: a@y.org, b@y.org;\r\n");
        assert_eq!(group.unwrap().to, "a@y.org, b@y.org");
    }

    #[test]
    fn a_report_names_the_message_and_the_reader() {
        let fields = format!(
            "Final-Recipient: rfc822; <f@y.org>\r\nOriginal-Message-ID:\r\n <m1@x.org>\r\n{DISPLAYED}"
        );
        let read = report("Date: Tue, 22 Dec 2026 10:00:00 +0000\r\n", &fields).unwrap();
        assert_eq!(read.message_id, "m1@x.org");
        assert_eq!(read.by, "f@y.org");
        assert_eq!(read.at, 1_797_933_600);
    }

    #[test]
    fn what_the_report_leaves_out_comes_from_its_headers() {
        let read = report("In-Reply-To: <m2@x.org> <m3@x.org>\r\n", DISPLAYED).unwrap();
        assert_eq!(read.message_id, "m2@x.org");
        assert_eq!(read.by, "r@y.org");
        assert_eq!(report("", DISPLAYED), None);
    }

    #[test]
    fn only_a_message_displayed_was_read() {
        for disposition in [
            "Disposition: manual-action/MDN-sent-manually; deleted",
            "Disposition: displayed",
            "Final-Recipient: rfc822;f@y.org",
        ] {
            assert_eq!(report("In-Reply-To: <m@x>\r\n", disposition), None);
        }
    }

    #[test]
    fn our_report_reads_back_and_takes_no_injected_field() {
        let asked = ReceiptRequest {
            original_recipient: "rfc822;orig@y.org".into(),
            ..Default::default()
        };
        let fields = report_fields("me@z.org", &asked, "<id1@x.org>", false);
        assert_eq!(
            fields,
            "Reporting-UA: Buzon\r\nOriginal-Recipient: rfc822;orig@y.org\r\n\
             Final-Recipient: rfc822;me@z.org\r\nOriginal-Message-ID: <id1@x.org>\r\n\
             Disposition: manual-action/MDN-sent-manually; displayed\r\n"
        );
        assert_eq!(report("", &fields).unwrap().message_id, "id1@x.org");
        let forged = report_fields("a\r\nBcc: x@y", &Default::default(), "", true);
        assert!(!forged.contains("\r\nBcc"), "{forged}");
    }
}
