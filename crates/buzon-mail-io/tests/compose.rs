// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use buzon_config::accounts::{blank_account, AccountConfig};
use buzon_mail_io::compose::build::{
    alt_of_enclosing_tag, bracketed, build_draft, build_email, draft_message_id,
    extract_data_images,
};
use buzon_mail_io::compose::editable::{editable_from_raw_with, queued_with_bcc, with_bcc};
use buzon_mail_io::compose::{CalendarPart, OutgoingMessage};
use buzon_models::{Attachment, Importance};
use mail_parser::{MessageParser, MimeHeaders};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn test_account() -> AccountConfig {
    let mut acc = blank_account();
    acc.name = "Ada Lovelace".into();
    acc.email = "ada@sender.example".into();
    acc
}

fn blank_outgoing() -> OutgoingMessage {
    OutgoingMessage {
        from_account_id: 1,
        from_alias: None,
        to: "bob@rcpt.example".into(),
        cc: String::new(),
        bcc: String::new(),
        reply_to: String::new(),
        subject: "Hello".into(),
        body: "Plain body".into(),
        html: String::new(),
        attachments: Vec::new(),
        in_reply_to: String::new(),
        references: String::new(),
        forwards: String::new(),
        draft_origin: None,
        outbox_origin: None,
        sign: false,
        encrypt: false,
        send_at: None,
        calendar: None,
        request_receipt: false,
        importance: Importance::Normal,
        receipt_report: None,
        merged: false,
    }
}

fn has_bare_lf(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .enumerate()
        .any(|(i, &b)| b == b'\n' && (i == 0 || bytes[i - 1] != b'\r'))
}

fn temp_file(name: &str, data: &[u8]) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("buzon-compose-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, data).unwrap();
    path
}

#[test]
fn plain_utf8_headers_alias_threading_importance_and_receipt() {
    let acc = test_account();
    let mut msg = blank_outgoing();
    msg.from_alias = Some("Alias Name <alias@other.example>".into());
    msg.reply_to = "r1@x.example, r2@x.example".into();
    msg.in_reply_to = "parent@x.example".into();
    msg.references = "root@x.example graph-conv:ignored parent@x.example".into();
    msg.request_receipt = true;
    msg.importance = Importance::High;
    msg.body = "Caf\u{e9} \u{2615}".into();

    let built = build_email(&acc, &msg).unwrap();
    let raw = built.formatted();
    assert!(!has_bare_lf(&raw));

    let mid = draft_message_id(&built);
    assert!(mid.ends_with("@other.example"));

    let parsed = MessageParser::default().parse(&raw).unwrap();
    assert_eq!(parsed.body_text(0).as_deref(), Some("Caf\u{e9} \u{2615}"));
    assert!(String::from_utf8_lossy(&raw).contains("MIME-Version: 1.0"));
    assert!(String::from_utf8_lossy(&raw)
        .contains("Disposition-Notification-To: <alias@other.example>"));
    assert!(String::from_utf8_lossy(&raw).contains("X-Priority: 1 (Highest)"));
    assert!(!String::from_utf8_lossy(&raw).contains("graph-conv:"));
    assert_eq!(
        Importance::from_headers(|n| parsed.header_raw(n)),
        Importance::High
    );
    assert_eq!(bracketed("a@x <b@x>"), "<a@x> <b@x>");

    let mut normal = blank_outgoing();
    normal.importance = Importance::Normal;
    let raw_norm = String::from_utf8(build_email(&acc, &normal).unwrap().formatted()).unwrap();
    assert!(!raw_norm.contains("X-Priority:"));
    assert!(!raw_norm.contains("Importance:"));
    assert!(!raw_norm.contains("Disposition-Notification-To:"));
}

#[test]
fn mdn_report_and_itip_calendar_parts() {
    let acc = test_account();
    let mut mdn = blank_outgoing();
    mdn.request_receipt = true;
    mdn.receipt_report = Some("Disposition: manual-action/MDN-sent-manually; displayed\r\n".into());
    let raw = build_email(&acc, &mdn).unwrap().formatted();
    let text = String::from_utf8_lossy(&raw);
    assert!(text.contains("multipart/report"));
    assert!(text.contains("report-type=disposition-notification"));
    assert!(text.contains("message/disposition-notification"));
    assert!(!text.contains("Disposition-Notification-To:"));

    let mut cal = blank_outgoing();
    cal.calendar = Some(CalendarPart {
        ics: "BEGIN:VCALENDAR\r\nMETHOD:REPLY\r\nEND:VCALENDAR\r\n".into(),
        method: "REPLY".into(),
    });
    let cal_raw = build_email(&acc, &cal).unwrap().formatted();
    let cal_text = String::from_utf8_lossy(&cal_raw);
    assert!(cal_text.contains("text/calendar"));
    assert!(cal_text.contains("method=REPLY"));
}

#[test]
fn drafts_allow_missing_recipients_and_merge_placeholders_while_send_rejects() {
    let acc = test_account();
    let mut empty = blank_outgoing();
    empty.to.clear();
    assert!(build_draft(&acc, &empty).is_ok());
    assert!(build_email(&acc, &empty).is_err());

    let mut merge = blank_outgoing();
    merge.to = "{{First Name}} <{{Email}}>, ann@example.com".into();
    assert!(build_draft(&acc, &merge).is_ok());
    assert!(build_email(&acc, &merge).is_err());
}

#[test]
fn data_images_alt_sanitization_and_unix_text_attachments() {
    let html_bad = r#"<img alt="../../etc/report.png" src="data:image/png;base64,iVBORw==">"#;
    let (rewritten, imgs) = extract_data_images(html_bad);
    assert!(rewritten.contains("cid:"));
    assert!(!rewritten.contains("data:image/"));
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0].name.as_deref(), Some("report.png"));

    let bad_alts = [
        r#"<img alt="a\b" src="data:image/png;base64,AAAA">"#,
        r#"<img alt=".." src="data:image/png;base64,AAAA">"#,
        r#"<img alt="" src="data:image/png;base64,AAAA">"#,
    ];
    for sample in bad_alts {
        let start = sample.find("data:image/").unwrap();
        let end = sample[start..].find('"').unwrap() + start;
        assert_eq!(alt_of_enclosing_tag(sample, start, end), None);
    }

    let odd = "plain data:image/png;base64,AAAA <img src='data:image/jpeg;base64,AAAA'>";
    let (_, lifted) = extract_data_images(odd);
    assert_eq!(lifted.len(), 1);
    assert_eq!(lifted[0].bytes, vec![0, 0, 0]);

    let acc = test_account();
    let att_path = temp_file("notes, 1.txt", b"line1\nline2\n");
    let mut msg = blank_outgoing();
    msg.html = html_bad.into();
    msg.attachments = vec![att_path.to_string_lossy().into_owned()];
    let raw = build_email(&acc, &msg).unwrap().formatted();
    assert!(!has_bare_lf(&raw));
    let _ = std::fs::remove_dir_all(att_path.parent().unwrap());

    let mut missing = blank_outgoing();
    missing.attachments = vec!["/nonexistent/missing-file.pdf".into()];
    let err = build_email(&acc, &missing).unwrap_err().to_string();
    assert!(err.contains("missing-file.pdf"));
}

#[test]
fn bcc_preservation_and_editable_roundtrip() {
    let acc = test_account();
    let mut msg = blank_outgoing();
    msg.cc = "cc@rcpt.example".into();
    msg.bcc = "secret@rcpt.example".into();
    msg.body = "Line one\n  indented".into();

    let raw = build_email(&acc, &msg).unwrap().formatted();
    let with = with_bcc(&raw, "secret@rcpt.example");
    assert!(with.ends_with(&raw));
    assert!(String::from_utf8_lossy(&with).starts_with("Bcc:"));
    assert_eq!(with_bcc(&raw, ""), raw);

    let queued = queued_with_bcc(
        &raw,
        &[
            "bob@rcpt.example".into(),
            "cc@rcpt.example".into(),
            "secret@rcpt.example".into(),
        ],
    );
    assert!(queued.ends_with(&raw));
    assert!(String::from_utf8_lossy(&queued).contains("secret@rcpt.example"));

    let edited = editable_from_raw_with(
        &raw,
        &["bob@rcpt.example".into(), "secret@rcpt.example".into()],
        |html, _, _, _| html.to_string(),
        |parsed, _| {
            parsed
                .attachments()
                .map(|p| {
                    (
                        p.content_id().map(str::to_string),
                        Attachment {
                            name: p.attachment_name().unwrap_or("att").to_string(),
                            data: p.contents().to_vec(),
                        },
                    )
                })
                .collect()
        },
    );
    assert!(edited.plain);
    assert_eq!(edited.bcc, "secret@rcpt.example");
    assert!(edited.body_html.contains("<div>"));
    assert!(edited.body_html.contains("<br>"));
    assert!(edited.body_html.contains('\u{a0}'));

    let mut seen: HashSet<String> = HashSet::new();
    seen.insert("x".into());
    assert!(!seen.is_empty());
}
