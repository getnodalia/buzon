// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Outlook `.msg` files, turned into messages (RFC 5322) so that the rest of
//! the app reads them like any other. The layout is Microsoft's published one:
//! a compound file ([MS-CFB]) holding a message as properties ([MS-OXMSG],
//! [MS-OXPROPS]).

use std::collections::HashMap;
use std::io::{Cursor, Read};

use mail_parser::decoders::charsets::map::charset_decoder;

use crate::{mime_base64, percent};

/// How every compound file starts.
const COMPOUND_FILE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
/// How deep messages attached to messages are followed.
const DEPTH: usize = 8;

// Property ids ([MS-OXPROPS]).
const CLIENT_SUBMIT_TIME: u16 = 0x0039;
const SUBJECT: u16 = 0x0037;
const SENT_REPRESENTING_NAME: u16 = 0x0042;
const SENT_REPRESENTING_EMAIL: u16 = 0x0065;
const TRANSPORT_HEADERS: u16 = 0x007D;
const RECIPIENT_TYPE: u16 = 0x0C15;
const SENDER_NAME: u16 = 0x0C1A;
const SENDER_EMAIL: u16 = 0x0C1F;
const DISPLAY_CC: u16 = 0x0E03;
const DISPLAY_TO: u16 = 0x0E04;
const DELIVERY_TIME: u16 = 0x0E06;
const BODY: u16 = 0x1000;
const BODY_HTML: u16 = 0x1013;
const MESSAGE_ID: u16 = 0x1035;
const REFERENCES: u16 = 0x1039;
const IN_REPLY_TO: u16 = 0x1042;
const DISPLAY_NAME: u16 = 0x3001;
const EMAIL: u16 = 0x3003;
const ATTACH_DATA: u16 = 0x3701;
const ATTACH_SHORT_NAME: u16 = 0x3704;
const ATTACH_METHOD: u16 = 0x3705;
const ATTACH_LONG_NAME: u16 = 0x3707;
const ATTACH_MIME: u16 = 0x370E;
const ATTACH_CONTENT_ID: u16 = 0x3712;
const SMTP_ADDRESS: u16 = 0x39FE;
const INTERNET_CODEPAGE: u16 = 0x3FDE;
const MESSAGE_CODEPAGE: u16 = 0x3FFD;
const SENDER_SMTP: u16 = 0x5D01;
const SENT_REPRESENTING_SMTP: u16 = 0x5D02;

/// `PidTagAttachMethod` for a message attached as a message.
const EMBEDDED_MESSAGE: u32 = 5;

/// Whether the bytes are a compound file, which every `.msg` is.
pub fn is_msg(bytes: &[u8]) -> bool {
    bytes.starts_with(&COMPOUND_FILE)
}

/// The message a `.msg` file holds.
pub fn to_eml(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let file = cfb::CompoundFile::open(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    if !file.is_stream("/__properties_version1.0") {
        return Err("not an Outlook message".to_string());
    }
    let mut file = File(file);
    let top = Object::read(&mut file, String::new(), 32);
    let mut out = String::new();
    write_message(&mut file, &top, 0, &mut out);
    Ok(out.into_bytes())
}

struct File<'a>(cfb::CompoundFile<Cursor<&'a [u8]>>);

impl File<'_> {
    fn stream(&mut self, path: &str) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        self.0.open_stream(path).ok()?.read_to_end(&mut data).ok()?;
        Some(data)
    }
}

/// A message, a recipient or an attachment: a storage and its properties.
struct Object {
    path: String,
    /// The values held in the property stream itself, by type and id.
    fixed: HashMap<(u16, u16), [u8; 8]>,
    codepage: Option<u32>,
}

impl Object {
    /// `header` is the length of what precedes the 16 byte entries: 32 for the
    /// message, 24 for an attached message, 8 for the rest ([MS-OXMSG] §2.4).
    fn read(file: &mut File, path: String, header: usize) -> Object {
        let stream = file
            .stream(&format!("{path}/__properties_version1.0"))
            .unwrap_or_default();
        let fixed = stream
            .get(header..)
            .unwrap_or_default()
            .as_chunks::<16>()
            .0
            .iter()
            .map(|entry| {
                let kind = u16::from_le_bytes([entry[0], entry[1]]);
                let id = u16::from_le_bytes([entry[2], entry[3]]);
                let mut value = [0; 8];
                value.copy_from_slice(&entry[8..]);
                ((kind, id), value)
            })
            .collect();
        let mut object = Object {
            path,
            fixed,
            codepage: None,
        };
        object.codepage = object
            .integer(MESSAGE_CODEPAGE)
            .or_else(|| object.integer(INTERNET_CODEPAGE));
        object
    }

    fn integer(&self, id: u16) -> Option<u32> {
        let [a, b, c, d, ..] = *self.fixed.get(&(0x0003, id))?;
        Some(u32::from_le_bytes([a, b, c, d]))
    }

    /// A `PtypTime`: hundreds of nanoseconds since 1601.
    fn time(&self, id: u16) -> Option<u64> {
        self.fixed
            .get(&(0x0040, id))
            .map(|value| u64::from_le_bytes(*value))
            .filter(|&ticks| ticks != 0)
    }

    fn variable(&self, file: &mut File, id: u16, kind: u16) -> Option<Vec<u8>> {
        file.stream(&format!("{}/__substg1.0_{id:04X}{kind:04X}", self.path))
    }

    fn binary(&self, file: &mut File, id: u16) -> Option<Vec<u8>> {
        self.variable(file, id, 0x0102)
    }

    /// A string property, Unicode or in the message's code page, without the
    /// terminator some writers keep.
    fn text(&self, file: &mut File, id: u16) -> Option<String> {
        let mut text = if let Some(data) = self.variable(file, id, 0x001F) {
            let units = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_le_bytes(pair));
            char::decode_utf16(units)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect()
        } else {
            decode(&self.variable(file, id, 0x001E)?, self.codepage)
        };
        let end = text.trim_end_matches('\0').len();
        text.truncate(end);
        Some(text)
    }

    /// A string property that says something.
    fn filled(&self, file: &mut File, id: u16) -> Option<String> {
        self.text(file, id).filter(|text| !text.trim().is_empty())
    }
}

/// The name a Windows code page goes by in mail.
fn charset(codepage: Option<u32>) -> String {
    match codepage {
        Some(65001) => "utf-8".into(),
        Some(page @ (874 | 1250..=1258)) => format!("windows-{page}"),
        Some(page @ 28591..=28606) => format!("iso-8859-{}", page - 28590),
        Some(932) => "shift_jis".into(),
        Some(936) => "gbk".into(),
        Some(949) => "euc-kr".into(),
        Some(950) => "big5".into(),
        Some(20866) => "koi8-r".into(),
        Some(21866) => "koi8-u".into(),
        _ => "windows-1252".into(),
    }
}

/// Eight bit text: UTF-8 when it reads as it, or else the code page's.
fn decode(data: &[u8], codepage: Option<u32>) -> String {
    if let Ok(text) = std::str::from_utf8(data) {
        return text.to_string();
    }
    let decoder =
        charset_decoder(charset(codepage).as_bytes()).or_else(|| charset_decoder(b"windows-1252"));
    match decoder {
        Some(decode) => decode(data),
        None => String::from_utf8_lossy(data).into_owned(),
    }
}

/// A value on one line: nothing in the file may start a header of its own.
fn one_line(value: &str) -> String {
    value
        .split(char::is_control)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Text as a header carries it: as it is, or as encoded words (RFC 2047).
fn words(text: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    // 45 bytes make 60 of base64, within the 75 an encoded word may be.
    let mut chunks = vec![String::new()];
    for c in text.chars() {
        if chunks
            .last()
            .is_some_and(|chunk| chunk.len() + c.len_utf8() > 45)
        {
            chunks.push(String::new());
        }
        if let Some(chunk) = chunks.last_mut() {
            chunk.push(c);
        }
    }
    chunks
        .iter()
        .map(|chunk| format!("=?UTF-8?B?{}?=", mime_base64::encode(chunk.as_bytes())))
        .collect::<Vec<_>>()
        .join("\r\n ")
}

/// One entry of an address list; `None` when there is neither part.
fn mailbox(name: Option<&str>, address: Option<&str>) -> Option<String> {
    // A name that is itself an address, as display lists often are, is one.
    let address = address.filter(|a| a.contains('@')).or_else(|| {
        name.map(str::trim)
            .filter(|n| n.contains('@') && !n.contains(|c: char| c.is_whitespace() || c == '<'))
    });
    let address: Option<String> = address
        .map(|a| {
            a.chars()
                .filter(|&c| !c.is_control() && !c.is_whitespace() && !matches!(c, '<' | '>' | ','))
                .collect::<String>()
        })
        .filter(|a| a.contains('@'));
    let name = name
        .map(|n| one_line(n).trim().to_string())
        .filter(|n| !n.is_empty())
        .filter(|n| {
            !address
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(n))
        })
        .map(|n| {
            if !n.is_ascii() {
                words(&n)
            } else if n.contains(|c| "()<>[]:;@\\,.\"".contains(c)) {
                format!("\"{}\"", n.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                n
            }
        });
    match (name, address) {
        (Some(name), Some(address)) => Some(format!("{name} <{address}>")),
        (None, Some(address)) => Some(format!("<{address}>")),
        (Some(name), None) => Some(name),
        (None, None) => None,
    }
}

fn header(out: &mut String, name: &str, value: &str) {
    if !value.is_empty() {
        out.push_str(name);
        out.push_str(": ");
        out.push_str(value);
        out.push_str("\r\n");
    }
}

/// `PidTagSentRepresenting…` is who the message is from; the sender stands in.
fn from(file: &mut File, message: &Object) -> Option<String> {
    let name = message
        .filled(file, SENT_REPRESENTING_NAME)
        .or_else(|| message.filled(file, SENDER_NAME));
    let address = [
        SENT_REPRESENTING_SMTP,
        SENT_REPRESENTING_EMAIL,
        SENDER_SMTP,
        SENDER_EMAIL,
    ]
    .into_iter()
    .find_map(|id| message.filled(file, id).filter(|a| a.contains('@')));
    mailbox(name.as_deref(), address.as_deref())
}

/// The storages of one kind inside a message, in their order.
fn children(file: &File, message: &Object, prefix: &str) -> Vec<String> {
    let parent = if message.path.is_empty() {
        "/"
    } else {
        &message.path
    };
    let mut names: Vec<String> = file
        .0
        .read_storage(parent)
        .map(|entries| {
            entries
                .filter(|e| e.is_storage() && e.name().starts_with(prefix))
                .map(|e| format!("{}/{}", message.path, e.name()))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// The `To` and `Cc` lists, from the recipients or else from what the message
/// says it showed.
fn recipients(file: &mut File, message: &Object) -> (String, String) {
    let (mut to, mut cc) = (Vec::new(), Vec::new());
    for path in children(file, message, "__recip_version1.0_#") {
        let recipient = Object::read(file, path, 8);
        let name = recipient.filled(file, DISPLAY_NAME);
        let address = [SMTP_ADDRESS, EMAIL]
            .into_iter()
            .find_map(|id| recipient.filled(file, id).filter(|a| a.contains('@')));
        let Some(entry) = mailbox(name.as_deref(), address.as_deref()) else {
            continue;
        };
        // 1 is To and 2 is Cc; 3, Bcc, is not for a header.
        match recipient.integer(RECIPIENT_TYPE) {
            None | Some(1) => to.push(entry),
            Some(2) => cc.push(entry),
            Some(_) => {}
        }
    }
    let mut shown = |list: Vec<String>, id| {
        let list = if list.is_empty() {
            message
                .filled(file, id)
                .unwrap_or_default()
                .split(';')
                .filter_map(|name| mailbox(Some(name), None))
                .collect()
        } else {
            list
        };
        list.join(",\r\n ")
    };
    (shown(to, DISPLAY_TO), shown(cc, DISPLAY_CC))
}

/// The date the message was sent, or else delivered, as RFC 5322 writes it.
fn date(message: &Object) -> Option<String> {
    let ticks = message
        .time(CLIENT_SUBMIT_TIME)
        .or_else(|| message.time(DELIVERY_TIME))?;
    // From 1601 to 1970.
    let seconds = i64::try_from(ticks / 10_000_000).ok()? - 11_644_473_600;
    let date = chrono::DateTime::from_timestamp(seconds, 0)?;
    // RFC 2822 has no room for a fifth digit in the year.
    (chrono::Datelike::year(&date) <= 9999).then(|| date.to_rfc2822())
}

/// The headers the message arrived with, when they were kept, without the
/// ones that described its old layout. `None` unless there is a `From`.
fn transport_headers(file: &mut File, message: &Object) -> Option<(String, bool)> {
    let stored = message.filled(file, TRANSPORT_HEADERS)?;
    let mut out = String::new();
    let (mut from, mut dated, mut keeping) = (false, false, false);
    for line in stored.trim_start().lines() {
        if line.is_empty() {
            break;
        }
        if !line.starts_with([' ', '\t']) {
            keeping = false;
            let Some((name, _)) = line.split_once(':') else {
                continue;
            };
            // `--` would look like a boundary where this message is a part.
            if name.is_empty()
                || name.starts_with("--")
                || !name.bytes().all(|b| b.is_ascii_graphic())
            {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if lower.starts_with("content-") || lower == "mime-version" {
                continue;
            }
            from |= lower == "from";
            dated |= lower == "date";
            keeping = true;
        }
        if keeping {
            out.extend(line.chars().filter(|&c| c == '\t' || !c.is_control()));
            out.push_str("\r\n");
        }
    }
    from.then_some((out, dated))
}

fn write_headers(file: &mut File, message: &Object, out: &mut String) {
    if let Some((headers, dated)) = transport_headers(file, message) {
        out.push_str(&headers);
        if !dated {
            header(out, "Date", &date(message).unwrap_or_default());
        }
        return;
    }
    header(out, "Date", &date(message).unwrap_or_default());
    header(out, "From", &from(file, message).unwrap_or_default());
    let (to, cc) = recipients(file, message);
    header(out, "To", &to);
    header(out, "Cc", &cc);
    let subject = message.text(file, SUBJECT).unwrap_or_default();
    header(out, "Subject", &words(&one_line(&subject)));
    for (name, id) in [
        ("Message-ID", MESSAGE_ID),
        ("In-Reply-To", IN_REPLY_TO),
        ("References", REFERENCES),
    ] {
        let value = message.text(file, id).unwrap_or_default();
        header(out, name, one_line(&value).trim());
    }
}

/// The body as it will be sent: its type, and its bytes.
struct Body {
    html: bool,
    charset: String,
    data: Vec<u8>,
}

/// HTML when the message has it, plain text otherwise.
fn body(file: &mut File, message: &Object) -> Body {
    let html = match message.binary(file, BODY_HTML) {
        Some(data) => {
            let charset = match std::str::from_utf8(&data) {
                Ok(_) => "utf-8".to_string(),
                Err(_) => charset(message.integer(INTERNET_CODEPAGE)),
            };
            Some((charset, data))
        }
        None => message
            .text(file, BODY_HTML)
            .map(|text| ("utf-8".to_string(), text.into_bytes())),
    };
    match html.filter(|(_, data)| !data.is_empty()) {
        Some((charset, data)) => Body {
            html: true,
            charset,
            data,
        },
        None => Body {
            html: false,
            charset: "utf-8".to_string(),
            data: message.text(file, BODY).unwrap_or_default().into_bytes(),
        },
    }
}

struct Attachment {
    name: String,
    mime: String,
    content_id: Option<String>,
    data: Vec<u8>,
}

/// A `type/subtype` that is safe to write, or the one for unknown bytes.
fn mime_type(declared: Option<String>) -> String {
    let token = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
    };
    declared
        .map(|d| d.trim().to_string())
        .filter(|d| d.split_once('/').is_some_and(|(a, b)| token(a) && token(b)))
        .unwrap_or_else(|| "application/octet-stream".to_string())
}

fn attachment_name(file: &mut File, object: &Object) -> Option<String> {
    [ATTACH_LONG_NAME, ATTACH_SHORT_NAME, DISPLAY_NAME]
        .into_iter()
        .find_map(|id| {
            let name = one_line(&object.filled(file, id)?);
            (!name.trim().is_empty()).then_some(name)
        })
}

/// `name="…"`, or the encoded form (RFC 2231) for what is not ASCII.
fn parameter(key: &str, value: &str) -> String {
    if value.is_ascii() {
        format!(
            "{key}=\"{}\"",
            value.replace('\\', "\\\\").replace('"', "\\\"")
        )
    } else {
        format!("{key}*=UTF-8''{}", percent::encode(value))
    }
}

fn write_body(out: &mut String, body: &Body) {
    let subtype = if body.html { "html" } else { "plain" };
    out.push_str(&format!(
        "Content-Type: text/{subtype}; charset={}\r\n",
        body.charset
    ));
    write_data(out, &body.data);
}

/// The rest of a part whose content goes as base64.
fn write_data(out: &mut String, data: &[u8]) {
    out.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
    out.push_str(&mime_base64::encode_lines(data, "\r\n"));
    if !out.ends_with("\r\n") {
        out.push_str("\r\n");
    }
}

fn write_attachment(out: &mut String, attachment: &Attachment, inline: bool) {
    let disposition = if inline { "inline" } else { "attachment" };
    out.push_str(&format!(
        "Content-Type: {}; {}\r\nContent-Disposition: {disposition}; {}\r\n",
        attachment.mime,
        parameter("name", &attachment.name),
        parameter("filename", &attachment.name),
    ));
    if let Some(id) = &attachment.content_id {
        header(out, "Content-ID", &format!("<{id}>"));
    }
    write_data(out, &attachment.data);
}

/// Whether the HTML shows the part with that content id (RFC 2392).
fn refers_to(html: &[u8], id: &str) -> bool {
    html.windows(4)
        .enumerate()
        .filter(|(_, w)| w.eq_ignore_ascii_case(b"cid:"))
        .any(|(at, _)| html[at + 4..].starts_with(id.as_bytes()))
}

fn write_message(file: &mut File, message: &Object, depth: usize, out: &mut String) {
    write_headers(file, message, out);
    let body = body(file, message);

    let (mut inline, mut attached, mut embedded) = (Vec::new(), Vec::new(), Vec::new());
    for path in children(file, message, "__attach_version1.0_#") {
        let object = Object::read(file, path, 8);
        let inner = format!("{}/__substg1.0_3701000D", object.path);
        if object.integer(ATTACH_METHOD) == Some(EMBEDDED_MESSAGE) && file.0.is_storage(&inner) {
            if depth < DEPTH {
                embedded.push((attachment_name(file, &object), inner));
            }
            continue;
        }
        let Some(data) = object.binary(file, ATTACH_DATA) else {
            continue;
        };
        let content_id = object
            .filled(file, ATTACH_CONTENT_ID)
            .map(|id| {
                id.chars()
                    .filter(|&c| !c.is_control() && !c.is_whitespace() && !matches!(c, '<' | '>'))
                    .collect::<String>()
            })
            .filter(|id| !id.is_empty());
        let shown = body.html
            && content_id
                .as_deref()
                .is_some_and(|id| refers_to(&body.data, id));
        let attachment = Attachment {
            name: attachment_name(file, &object).unwrap_or_else(|| "attachment".to_string()),
            mime: mime_type(object.filled(file, ATTACH_MIME)),
            content_id,
            data,
        };
        if shown {
            inline.push(attachment);
        } else {
            attached.push(attachment);
        }
    }

    // A boundary for each depth, so an attached message cannot close its
    // carrier's parts. `_` and `=` never occur together in base64.
    let mixed = format!("=_buzon-msg-{depth}-mixed");
    let related = format!("=_buzon-msg-{depth}-related");
    out.push_str(&format!(
        "MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"{mixed}\"\r\n\r\n--{mixed}\r\n"
    ));
    if inline.is_empty() {
        write_body(out, &body);
    } else {
        out.push_str(&format!(
            "Content-Type: multipart/related; boundary=\"{related}\"\r\n\r\n--{related}\r\n"
        ));
        write_body(out, &body);
        for attachment in &inline {
            out.push_str(&format!("--{related}\r\n"));
            write_attachment(out, attachment, true);
        }
        out.push_str(&format!("--{related}--\r\n"));
    }
    for attachment in &attached {
        out.push_str(&format!("--{mixed}\r\n"));
        write_attachment(out, attachment, false);
    }
    for (name, path) in embedded {
        let inner = Object::read(file, path, 24);
        let subject = inner.filled(file, SUBJECT).map(|s| one_line(&s));
        let name = crate::message_file::attached_message_name(
            None,
            name.as_deref().or(subject.as_deref()),
            attached.len() + 1,
        );
        out.push_str(&format!(
            "--{mixed}\r\nContent-Type: message/rfc822; {}\r\nContent-Disposition: attachment; {}\r\nContent-Transfer-Encoding: 8bit\r\n\r\n",
            parameter("name", &name),
            parameter("filename", &name),
        ));
        write_message(file, &inner, depth + 1, out);
    }
    out.push_str(&format!("--{mixed}--\r\n"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail_parser::{MessageParser, MimeHeaders};
    use std::io::Write;

    enum Prop<'a> {
        Text(u16, &'a str),
        Ansi(u16, &'a [u8]),
        Binary(u16, &'a [u8]),
        Long(u16, u32),
        Time(u16, u64),
    }

    type Compound = cfb::CompoundFile<Cursor<Vec<u8>>>;

    fn storage(file: &mut Compound, path: &str, header: usize, props: &[Prop]) {
        if !path.is_empty() {
            file.create_storage_all(path).unwrap();
        }
        let mut fixed = vec![0; header];
        for prop in props {
            let (kind, id, value, data) = match *prop {
                Prop::Text(id, text) => {
                    let data = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                    (0x1F_u16, id, 0, Some(data))
                }
                Prop::Ansi(id, data) => (0x1E, id, 0, Some(data.to_vec())),
                Prop::Binary(id, data) => (0x102, id, 0, Some(data.to_vec())),
                Prop::Long(id, value) => (3, id, u64::from(value), None),
                Prop::Time(id, value) => (0x40, id, value, None),
            };
            fixed.extend_from_slice(&kind.to_le_bytes());
            fixed.extend_from_slice(&id.to_le_bytes());
            fixed.extend_from_slice(&[0; 4]);
            fixed.extend_from_slice(&value.to_le_bytes());
            if let Some(data) = data {
                let name = format!("{path}/__substg1.0_{id:04X}{kind:04X}");
                file.create_stream(name).unwrap().write_all(&data).unwrap();
            }
        }
        let name = format!("{path}/__properties_version1.0");
        file.create_stream(name).unwrap().write_all(&fixed).unwrap();
    }

    fn msg(build: impl FnOnce(&mut Compound)) -> Vec<u8> {
        let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        build(&mut file);
        file.flush().unwrap();
        file.into_inner().into_inner()
    }

    const ATTACHMENT: &str = "/__attach_version1.0_#00000000";

    fn read(eml: &[u8]) -> mail_parser::Message<'_> {
        MessageParser::default().parse(eml).unwrap()
    }

    #[test]
    fn a_message_keeps_its_people_text_and_date() {
        let file = msg(|f| {
            storage(
                f,
                "",
                32,
                &[
                    Prop::Text(SUBJECT, "Reunión\0"),
                    Prop::Text(SENDER_NAME, "Ana, la de ventas"),
                    Prop::Text(SENDER_EMAIL, "/O=ORG/CN=ANA"),
                    Prop::Text(SENDER_SMTP, "ana@example.com"),
                    Prop::Text(BODY, "Hola"),
                    Prop::Time(CLIENT_SUBMIT_TIME, 133_500_000_000_000_000),
                ],
            );
            for (n, kind, address) in [(0, 1, "to@x.org"), (1, 2, "cc@x.org"), (2, 3, "b@x.org")] {
                let path = format!("/__recip_version1.0_#{n:08X}");
                let props = [Prop::Text(EMAIL, address), Prop::Long(RECIPIENT_TYPE, kind)];
                storage(f, &path, 8, &props);
            }
        });
        assert!(is_msg(&file));
        let eml = to_eml(&file).unwrap();
        let m = read(&eml);
        assert_eq!(m.subject(), Some("Reunión"));
        let from = m.from().unwrap().first().unwrap();
        assert_eq!(from.name(), Some("Ana, la de ventas"));
        assert_eq!(from.address(), Some("ana@example.com"));
        assert_eq!(m.to().unwrap().first().unwrap().address(), Some("to@x.org"));
        assert_eq!(m.cc().unwrap().first().unwrap().address(), Some("cc@x.org"));
        assert!(m.bcc().is_none());
        assert_eq!(m.body_text(0).unwrap(), "Hola");
        assert_eq!(m.date().unwrap().to_rfc3339(), "2024-01-17T21:20:00Z");
    }

    #[test]
    fn nothing_in_the_file_starts_a_header_of_its_own() {
        let file = msg(|f| {
            storage(
                f,
                "",
                32,
                &[
                    Prop::Text(SUBJECT, "a\r\nBcc: evil@x.org"),
                    Prop::Text(SENDER_NAME, "n\r\nX-Evil: 1"),
                    Prop::Text(SENDER_EMAIL, "a@x.org>\r\nX-Evil: 2"),
                    Prop::Text(MESSAGE_ID, "<i@x>\r\nX-Evil: 3"),
                ],
            );
            let props = [
                Prop::Text(ATTACH_LONG_NAME, "a\"\r\nX-Evil: 4"),
                Prop::Text(ATTACH_MIME, "text/plain\r\nX-Evil: 5"),
                Prop::Text(ATTACH_CONTENT_ID, "c>\r\nX-Evil: 6"),
                Prop::Binary(ATTACH_DATA, b"x"),
            ];
            storage(f, ATTACHMENT, 8, &props);
        });
        let eml = String::from_utf8(to_eml(&file).unwrap()).unwrap();
        for line in eml.lines() {
            assert!(
                !line.starts_with("X-Evil") && !line.starts_with("Bcc"),
                "{line}"
            );
        }
        assert!(read(eml.as_bytes()).bcc().is_none());
    }

    #[test]
    fn stored_headers_are_used_without_those_of_the_old_layout() {
        let headers = "Microsoft Mail Internet Headers Version 2.0\r\n\
            From: Real <real@x.org>\r\nSubject: kept\r\n\
            Content-Type: multipart/alternative;\r\n\tboundary=gone\r\n\
            MIME-Version: 1.0\r\nX-Kept: 1\r\n\r\nbody";
        let file = msg(|f| {
            storage(
                f,
                "",
                32,
                &[
                    Prop::Text(TRANSPORT_HEADERS, headers),
                    Prop::Text(SUBJECT, "not this one"),
                    Prop::Time(DELIVERY_TIME, 133_500_000_000_000_000),
                ],
            );
        });
        let eml = String::from_utf8(to_eml(&file).unwrap()).unwrap();
        assert!(eml.starts_with("From: Real <real@x.org>\r\nSubject: kept\r\nX-Kept: 1\r\nDate: "));
        assert!(!eml.contains("gone") && !eml.contains("not this one"));
    }

    #[test]
    fn pictures_the_html_shows_are_inline_and_attached_messages_are_kept() {
        let file = msg(|f| {
            storage(
                f,
                "",
                32,
                &[Prop::Binary(BODY_HTML, b"<img src=\"CID:pic@1\">")],
            );
            let props = [
                Prop::Text(ATTACH_LONG_NAME, "foto ñ.png"),
                Prop::Text(ATTACH_MIME, "image/png"),
                Prop::Text(ATTACH_CONTENT_ID, "<pic@1>"),
                Prop::Binary(ATTACH_DATA, &[1, 2, 3]),
            ];
            storage(f, ATTACHMENT, 8, &props);
            let second = "/__attach_version1.0_#00000001";
            storage(f, second, 8, &[Prop::Long(ATTACH_METHOD, EMBEDDED_MESSAGE)]);
            let inner = format!("{second}/__substg1.0_3701000D");
            let props = [Prop::Text(SUBJECT, "inner"), Prop::Text(BODY, "deep")];
            storage(f, &inner, 24, &props);
        });
        let eml = to_eml(&file).unwrap();
        let m = read(&eml);
        let parts: Vec<_> = m.attachments().collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].attachment_name(), Some("foto ñ.png"));
        assert_eq!(parts[0].content_id(), Some("pic@1"));
        assert_eq!(parts[0].contents(), [1, 2, 3]);
        assert!(String::from_utf8_lossy(&eml).contains("multipart/related"));
        assert_eq!(parts[1].attachment_name(), Some("inner.eml"));
        let inner = parts[1].message().unwrap();
        assert_eq!(inner.subject(), Some("inner"));
        assert_eq!(inner.body_text(0).unwrap(), "deep");
    }

    #[test]
    fn eight_bit_text_follows_the_code_page() {
        let file = msg(|f| {
            let props = [
                Prop::Ansi(SUBJECT, b"\xcf\xf0\xe8\xe2\xe5\xf2"),
                Prop::Long(MESSAGE_CODEPAGE, 1251),
            ];
            storage(f, "", 32, &props);
        });
        assert_eq!(read(&to_eml(&file).unwrap()).subject(), Some("Привет"));
    }

    #[test]
    fn hostile_or_foreign_files_are_answered_not_crashed_on() {
        let far = msg(|f| storage(f, "", 32, &[Prop::Time(CLIENT_SUBMIT_TIME, u64::MAX)]));
        assert!(!String::from_utf8(to_eml(&far).unwrap())
            .unwrap()
            .contains("Date:"));
        let other = msg(|f| {
            f.create_stream("/WordDocument").unwrap();
        });
        assert!(to_eml(&other).is_err());
        assert!(to_eml(&COMPOUND_FILE).is_err());
        assert!(to_eml(b"hello").is_err());
    }
}
