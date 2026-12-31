// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

use std::collections::BTreeMap;

use buzon_config::tags::Tag;
use buzon_models::{
    assign_folder_roles, exchange_non_mail_folders, ext_of, folder_is_hidden, image_ext,
    is_image_name, label_hue, localize_special_folder_names_with, pills, preview_is_encrypted,
    slashed_leaf, slashed_name, thread_ids, type_bucket, type_keywords, waiting_age, Account,
    Folder, FolderHierarchy, FolderKind, GallerySort, Importance, LeafError, MailboxQuota, Message,
    OutboxItem, PgpSignature, PgpStatus, PgpTrust, Pill, ReceiptMarks, ReceiptStatus, Rsvp,
    SenderCheck, SenderTrust, WaitingAge, ENCRYPTED_PREVIEW, OUTBOX_FOLDER_ID, SLASH_STAND_IN,
};

#[test]
fn stored_enum_codes_stay_pinned() {
    assert_eq!(Importance::Normal.to_i64(), 0);
    assert_eq!(Importance::High.to_i64(), 1);
    assert_eq!(Importance::Low.to_i64(), -1);
    assert_eq!(Importance::from_i64(1), Importance::High);
    assert_eq!(Importance::from_i64(-1), Importance::Low);
    assert_eq!(Importance::from_i64(99), Importance::Normal);

    assert_eq!(SenderTrust::Pass.as_tag(), "pass");
    assert_eq!(SenderTrust::Unverified.as_tag(), "unverified");
    assert_eq!(SenderTrust::Suspicious.as_tag(), "suspicious");
    assert_eq!(SenderTrust::Fail.as_tag(), "fail");
    assert_eq!(SenderTrust::from_tag("pass"), SenderTrust::Pass);
    assert_eq!(SenderTrust::from_tag("unknown"), SenderTrust::Unverified);

    for idx in 0..=9 {
        assert_eq!(GallerySort::from_index(idx).index(), idx);
    }
    assert_eq!(GallerySort::from_index(99), GallerySort::Newest);
}

#[test]
fn importance_header_parsing() {
    assert_eq!(
        Importance::from_header("X-Priority", "1 (Highest)"),
        Importance::High
    );
    assert_eq!(Importance::from_header("x-priority", "2"), Importance::High);
    assert_eq!(
        Importance::from_header("X-Priority", "3"),
        Importance::Normal
    );
    assert_eq!(Importance::from_header("X-Priority", "5"), Importance::Low);
    assert_eq!(
        Importance::from_header("Importance", "High"),
        Importance::High
    );
    assert_eq!(
        Importance::from_header("Priority", "non-urgent"),
        Importance::Low
    );
    assert_eq!(
        Importance::from_headers(|h| match h {
            "X-Priority" => Some("3"),
            "Importance" => Some("High"),
            _ => None,
        }),
        Importance::High
    );
}

#[test]
fn label_hue_and_pills_match_pinned_values() {
    assert_eq!(label_hue("Work"), 0);
    assert_eq!(label_hue("Clients"), 7);
    assert_eq!(label_hue("Newsletters"), 3);

    let tags = vec![
        Tag {
            keyword: "$label1".into(),
            name: "Work".into(),
            color: "#ff0000".into(),
        },
        Tag {
            keyword: "finance".into(),
            name: "Finance".into(),
            color: "#00ff00".into(),
        },
    ];
    let mut msg = Message::with_ids(1, 2, 3);
    msg.keywords = vec!["$LABEL1".into()];
    msg.labels = vec!["Finance".into(), "Projects".into()];

    let resolved = pills(&msg.keywords, &msg.labels, &tags);
    assert_eq!(
        resolved,
        vec![
            Pill::Tag(&tags[0]),
            Pill::Tag(&tags[1]),
            Pill::Label("Projects".into()),
        ]
    );
    assert!(msg.has_tag(&tags[0]));
    assert!(msg.has_tag(&tags[1]));
    assert_eq!(msg.tag_keywords(&tags), vec!["$LABEL1", "finance"]);

    msg.drop_tag(&tags[1]);
    assert!(!msg.has_tag(&tags[1]));
    assert_eq!(msg.labels, vec!["Projects"]);
}

#[test]
fn attachments_classification_and_magic_sniffing() {
    assert!(is_image_name("photo.WEBP"));
    assert!(!is_image_name("doc.pdf"));
    assert_eq!(ext_of("archive.tar.GZ"), "gz");
    assert_eq!(ext_of("noext"), "");
    assert_eq!(ext_of("bad.toolongext"), "");
    assert_eq!(type_bucket("pic.png"), 1);
    assert_eq!(type_bucket("spec.pdf"), 2);
    assert_eq!(type_bucket("notes.md"), 3);
    assert_eq!(type_bucket("bundle.tar"), 4);
    assert_eq!(type_bucket("clip.mp4"), 5);
    assert_eq!(type_bucket("blob.bin"), 6);
    assert_eq!(type_keywords("budget.xlsx"), "excel spreadsheet");
    assert_eq!(type_keywords("unknown.xyz"), "file");
    assert_eq!(image_ext(b"\x89PNG\r\n"), "png");
    assert_eq!(image_ext(b"GIF89a"), "gif");
    assert_eq!(image_ext(b"BM1234"), "bmp");
    assert_eq!(image_ext(b"RIFF\x00\x00\x00\x00WEBP"), "webp");
    assert_eq!(image_ext(b"\xff\xd8\xff"), "jpg");
}

#[test]
fn folders_quota_and_hierarchy_rules() {
    let q = MailboxQuota {
        used: 25,
        limit: 100,
    };
    assert!((q.fraction() - 0.25).abs() < 1e-9);
    assert_eq!(q.free_bytes(), 75);
    assert_eq!(q.free_percent(), 75);
    assert_eq!(MailboxQuota { used: 10, limit: 0 }.fraction(), 0.0);

    let mk = |id, path: &str, name: &str, kind| Folder {
        id,
        account_id: 1,
        name: name.into(),
        path: path.into(),
        kind,
        unread: 0,
        childless: false,
    };
    let mut folders = vec![
        mk(1, "INBOX", "INBOX", FolderKind::Inbox),
        mk(2, "Deleted Items", "Deleted Items", FolderKind::Trash),
        mk(3, "Archive2", "Archive2", FolderKind::Custom),
        mk(4, "Calendar", "Calendar", FolderKind::Custom),
        mk(5, "Contacts", "Contacts", FolderKind::Custom),
        mk(6, "Notes", "Notes", FolderKind::Custom),
    ];
    assert_eq!(
        exchange_non_mail_folders(&folders),
        vec!["Calendar", "Contacts", "Notes"]
    );
    localize_special_folder_names_with(&mut folders, |s| match s {
        "Trash" => "Papelera".into(),
        other => other.into(),
    });
    assert_eq!(folders[0].name, "INBOX");
    assert_eq!(folders[1].name, "Papelera");

    let mut roles = BTreeMap::new();
    roles.insert("trash".into(), "Archive2".into());
    roles.insert("sent".into(), "INBOX".into());
    assign_folder_roles(&roles, &mut folders);
    assert_eq!(folders[0].kind, FolderKind::Inbox);
    assert_eq!(folders[1].kind, FolderKind::Custom);
    assert_eq!(folders[2].kind, FolderKind::Trash);

    assert!(folder_is_hidden("Work/Sub", Some("/"), &["Work".into()]));
    assert!(!folder_is_hidden("Workspace", Some("/"), &["Work".into()]));

    let h = FolderHierarchy::imap(Some('/'), Some("INBOX/".into()));
    assert_eq!(h.parent("INBOX/Work"), "");
    assert_eq!(h.parent("INBOX/Work/Sub"), "INBOX/Work");
    assert_eq!(h.child("", "Work").as_deref(), Some("INBOX/Work"));
    assert_eq!(h.encode_leaf("  "), Err(LeafError::Empty));
    assert_eq!(h.encode_leaf("a/b"), Err(LeafError::ContainsDelimiter('/')));
    let slashed = FolderHierarchy::slashed(true);
    let encoded = slashed.encode_leaf("a/b").unwrap();
    assert_eq!(encoded, format!("a{SLASH_STAND_IN}b"));
    assert_eq!(slashed_name(&slashed_leaf("x/y")), "x/y");
}

#[test]
fn pgp_serde_outbox_receipts_and_thread_ids() {
    let status = PgpStatus {
        encrypted: true,
        decrypted: true,
        signature: PgpSignature::Good {
            signer: "Ada <ada@x>".into(),
            key_id: "ABCD".into(),
            trust: PgpTrust::Marginal,
            from_mismatch: false,
        },
        notes: Vec::new(),
        sender_addr: String::new(),
        autocrypt: None,
        subject: Some("ignored".into()),
    };
    let json = serde_json::to_string(&status).unwrap();
    assert_eq!(
        json,
        r#"{"encrypted":true,"decrypted":true,"signature":{"Good":{"signer":"Ada <ada@x>","key_id":"ABCD","trust":"Marginal"}},"notes":[],"sender_addr":"","autocrypt":null}"#
    );
    assert!(status.signed());
    assert!(status.key_untrusted());
    assert_eq!(status.css_class(), "pgp-warn");
    assert_eq!(Rsvp::from_partstat(" accepted "), Some(Rsvp::Accepted));
    assert_eq!(SenderCheck::default().trust, SenderTrust::Unverified);

    assert!(preview_is_encrypted(ENCRYPTED_PREVIEW));
    assert_eq!(waiting_age(100, 150), WaitingAge::JustNow);
    assert_eq!(waiting_age(0, 300), WaitingAge::Minutes(5));
    assert_eq!(waiting_age(0, 4000), WaitingAge::AnHour);
    assert_eq!(waiting_age(0, 10_000), WaitingAge::Hours(2));
    assert_eq!(waiting_age(0, 100_000), WaitingAge::Yesterday);
    assert_eq!(waiting_age(0, 300_000), WaitingAge::Days(3));

    let item = OutboxItem {
        id: 7,
        account_id: 2,
        from_addr: "me@x".into(),
        rcpts: vec!["a@x".into()],
        recipients: "a@x".into(),
        subject: "".into(),
        preview: "hi".into(),
        raw: vec![],
        sent_path: None,
        queued_at: 1000,
        attempts: 3,
        last_error: "timeout".into(),
        send_at: None,
        forwards: String::new(),
        status: String::new(),
    };
    let projected = item.as_message_with(1050, |_| "sched".into(), |_| "Waiting".into());
    assert_eq!(projected.folder_id, OUTBOX_FOLDER_ID);
    assert_eq!(projected.subject, "(no subject)");
    assert_eq!(
        projected.preview,
        "Waiting \u{b7} 3 attempts \u{b7} timeout"
    );

    let mut marks = ReceiptMarks::default();
    marks.asked.insert("<a@x>".into());
    assert_eq!(marks.status_of("<A@X>"), Some(ReceiptStatus::Pending));
    marks
        .read
        .insert("<a@x>".into(), vec![("bob@x".into(), 123)]);
    assert!(matches!(
        marks.status_of("<A@X>"),
        Some(ReceiptStatus::Read(_))
    ));

    let mut m1 = Message::blank();
    m1.message_id = "<1@x>".into();
    m1.references = "<0@x> <1@x>".into();
    assert_eq!(thread_ids([&m1]), vec!["<1@x>", "<0@x>"]);

    let local = Account {
        id: 1,
        name: "Local".into(),
        email: "local".into(),
        label: String::new(),
        accent: String::new(),
    };
    assert!(local.is_local());
}
