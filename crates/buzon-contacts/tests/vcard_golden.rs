// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

use std::collections::HashMap;
use std::path::PathBuf;

use buzon_contacts::details::{
    birthday_parts, birthday_value, default_pretty_birthday, is_valid_calendar_date,
    parse_vcard_fields, parse_vcard_fields_with, resolve_book_members, ContactDetails, GroupFormat,
    Labeled, Member, Postal,
};
use buzon_contacts::edit::{
    add_email_to_vcard, merge_target, moved_vcard, new_group_vcard, new_vcard, patched_apple_group,
    patched_group_vcard, patched_vcard, vcard_for, ContactEdit, GroupEdit, PhotoEdit, EMPTY_VCARD,
};
use buzon_contacts::local::LOCAL_BOOK_UID;
use buzon_contacts::read::{
    details_from_local_vcards, is_auto_collected, is_local_book, prefer_book, source_display_name,
    Book,
};
use buzon_contacts::registry::{
    book_display_name, group_format_for, with_account_name, with_given_name, BookLabels,
};
use buzon_contacts::vcard::{
    confine_to_roots, escape_vcard_text, insert_after_version, is_group_vcard,
    parse_local_file_uri, split_vcard_line, unescape_vcard_text, vcard_display_name, vcard_photo,
};
use buzon_contacts::{group_suggestions, merge_found, Suggestion};

const CORPUS: &[(&str, &str)] = &[
    (
        "person",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:p1\r\nFN:Pat Doe\r\nN:Doe;Pat;;;\r\nNICKNAME:Patty\r\nORG:Acme\\, Inc.;Sales\r\nTITLE:Boss\r\nNOTE:Line one\\nline two\r\nEMAIL;TYPE=WORK:pat@work.example\r\nEMAIL;TYPE=HOME,INTERNET:pat@home.example\r\nTEL;TYPE=CELL:+1 555 0100\r\nTEL;TYPE=FAX:+1 555 0101\r\nURL:https://pat.example\r\nADR;TYPE=HOME:PO 7;Flat 2;1 Main St\\, Rear;Springfield;IL;62701;USA\r\nBDAY:1985-04-12\r\nX-CUSTOM:kept\r\nEND:VCARD\r\n",
    ),
    (
        "grouped-properties",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Grouped\r\nitem1.EMAIL;type=INTERNET:g@x.example\r\nitem1.X-ABLabel:Other\r\nitem2.TEL:+44 20 7946 0000\r\nEND:VCARD\r\n",
    ),
    (
        "quoted-parameters",
        "BEGIN:VCARD\r\nVERSION:4.0\r\nFN;ALTID=\"a:b\":Quoted: Name\r\nEMAIL;PID=\"1:2\";TYPE=work:q@x.example\r\nPHOTO;VALUE=uri:https://remote.example/p.png\r\nEND:VCARD\r\n",
    ),
    (
        "folded",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Folded\r\n  Name\r\nEMAIL:fold@x.exa\r\n mple\r\nBDAY:--04-12\r\nEND:VCARD\r\n",
    ),
    (
        "evolution-list",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:l1\r\nFN:Team\r\nX-EVOLUTION-LIST:TRUE\r\nX-EVOLUTION-LIST-SHOW-ADDRESSES:FALSE\r\nEMAIL;X-EVOLUTION-DEST-CONTACT-UID=p1;X-EVOLUTION-DEST-NAME=Pat Doe:Pat Doe <pat@work.example>\r\nEMAIL;X-EVOLUTION-DEST-EMAIL=ann@x.example;X-EVOLUTION-DEST-NAME=Ann:not an address\r\nEMAIL:bare@x.example\r\nEND:VCARD\r\n",
    ),
    (
        "apple-group",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:g1\r\nFN:Friends\r\nN:Friends\r\nX-ADDRESSBOOKSERVER-KIND:group\r\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:p1\r\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:missing\r\nEND:VCARD\r\n",
    ),
    (
        "kind-group",
        "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:k1\r\nFN:Club\r\nKIND:group\r\nMEMBER:urn:uuid:p1\r\nMEMBER:mailto:club@x.example\r\nEND:VCARD\r\n",
    ),
    (
        "nearly-empty",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nTEL:+1 555 0199\r\nEND:VCARD\r\n",
    ),
    ("not-a-card", "hello"),
];

fn golden_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../src/contacts")
        .join(rel)
}

#[test]
fn the_corpus_parses_as_it_did() {
    let mut out = String::new();
    for (name, card) in CORPUS {
        let parsed = parse_vcard_fields_with(card, default_pretty_birthday);
        out.push_str(&format!(
            "== {name}\ndisplay name: {:?}\ngroup: {}\n{:#?}\n",
            vcard_display_name(card),
            is_group_vcard(card),
            parsed
        ));
    }
    for raw in ["1985-04-12", "--04-12"] {
        let from = format!("birthday: {:?},", default_pretty_birthday(raw));
        let to = format!("birthday: <pretty_birthday({raw:?})>,");
        out = out.replace(&from, &to);
    }
    let expected = std::fs::read_to_string(golden_path("testdata/parsed.txt")).unwrap();
    assert_eq!(out, expected);
}

#[test]
fn the_editors_write_these_cards() {
    let person_edit = ContactEdit {
        name: "Pat Q. Doe".into(),
        nickname: "P, the; one".into(),
        org: "Acme".into(),
        title: "Chief\\Boss".into(),
        note: "Two\nlines\r\n".into(),
        emails: vec![
            Labeled {
                label: "Work".into(),
                value: "pat@work.example".into(),
            },
            Labeled {
                label: "Custom".into(),
                value: "pat@other.example".into(),
            },
        ],
        phones: vec![Labeled {
            label: "Mobile".into(),
            value: "+1 555 0100".into(),
        }],
        urls: vec!["https://pat.example".into()],
        addresses: vec![Postal {
            label: "Home".into(),
            street: "1 Main St, Rear".into(),
            locality: "Shelbyville".into(),
            ..Postal::default()
        }],
        birthday: birthday_value(Some(1985), 4, 12),
        photo: PhotoEdit::Set(vec![0x89, b'P', b'N', b'G']),
    };
    let group = GroupEdit {
        name: "Team, renamed".into(),
        members: vec![
            Member {
                name: "Pat Doe".into(),
                email: "pat@work.example".into(),
                ..Member::default()
            },
            Member {
                name: String::new(),
                email: "new@x.example".into(),
                ..Member::default()
            },
        ],
        hide_addresses: true,
        kept: vec!["EMAIL;X-HIDDEN=1:hidden@x.example".into()],
    };
    let apple = GroupEdit {
        name: "Friends".into(),
        members: vec![Member {
            name: "Pat Doe".into(),
            email: "pat@work.example".into(),
            uid: "p1".into(),
            ..Member::default()
        }],
        hide_addresses: false,
        kept: Vec::new(),
    };

    let sections: Vec<(&str, String)> = vec![
        ("patched person", patched_vcard(CORPUS[0].1, &person_edit)),
        ("new person", new_vcard(&person_edit)),
        ("new group", new_group_vcard(&group)),
        (
            "patched evolution list",
            patched_group_vcard(CORPUS[4].1, &group),
        ),
        (
            "patched apple group",
            patched_apple_group(CORPUS[5].1, &apple),
        ),
        ("person for an address", vcard_for("  ", "who@x.example")),
        ("person with a name", vcard_for(" Ann ", "ann@x.example")),
        (
            "address added",
            add_email_to_vcard(CORPUS[7].1, "added@x.example"),
        ),
        (
            "line after the version",
            insert_after_version(CORPUS[7].1, "UID:new"),
        ),
        (
            "moved card",
            moved_vcard(&parse_vcard_fields(CORPUS[0].1).unwrap()),
        ),
        ("empty card", EMPTY_VCARD.to_string()),
    ];

    let mut out = String::new();
    for (name, card) in sections {
        out.push_str(&format!("== {name}\n{card}"));
    }
    let expected = std::fs::read_to_string(golden_path("testdata/written.txt")).unwrap();
    assert_eq!(out, expected);
}

#[test]
fn values_escape_and_unescape() {
    for sample in [
        "Plain text",
        "Acme, Inc.; Dept\\Team\nLine 2",
        "Trailing\\",
        "",
    ] {
        let escaped = escape_vcard_text(sample);
        assert_eq!(unescape_vcard_text(&escaped), sample);
    }
}

#[test]
fn vcard_line_splitting_and_fn_extraction() {
    assert_eq!(
        split_vcard_line(r#"PHOTO;X-URL="https://a:b/c":payload:rest"#),
        Some((r#"PHOTO;X-URL="https://a:b/c""#, "payload:rest"))
    );
    assert_eq!(
        vcard_display_name("BEGIN:VCARD\r\nFN:Ada Lovelace\r\nEND:VCARD\r\n").as_deref(),
        Some("Ada Lovelace")
    );
    assert_eq!(
        vcard_display_name("BEGIN:VCARD\r\nFN;LANGUAGE=en:Ada\r\nEND:VCARD\r\n").as_deref(),
        Some("Ada")
    );
    assert_eq!(
        vcard_display_name("BEGIN:VCARD\r\nFN:Ada\r\n  Lovelace\r\nEND:VCARD\r\n").as_deref(),
        Some("Ada Lovelace")
    );
    assert_eq!(
        vcard_display_name("BEGIN:VCARD\r\nFN:Lovelace\\, Ada\r\nEND:VCARD\r\n").as_deref(),
        Some("Lovelace, Ada")
    );
    assert_eq!(
        vcard_display_name("BEGIN:VCARD\r\nFN:   \r\nEND:VCARD\r\n"),
        None
    );
    assert_eq!(vcard_display_name("BEGIN:VCARD\r\nEND:VCARD\r\n"), None);
}

#[test]
fn photo_decoding_and_uri_confinement() {
    // Nextcloud data URI
    let data_uri = "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:A\r\nPHOTO:data:image/png;base64,iVBORw==\r\nEND:VCARD\r\n";
    assert_eq!(vcard_photo(data_uri), Some(vec![0x89, b'P', b'N', b'G']));

    // Folded ENCODING=b
    let folded = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\nPHOTO;ENCODING=b;TYPE=PNG:iVBO\r\n Rw==\r\nEND:VCARD\r\n";
    assert_eq!(vcard_photo(folded), Some(vec![0x89, b'P', b'N', b'G']));

    // Never fetches remote http/https URI
    let remote = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\nPHOTO;VALUE=URI:https://127.0.0.1:9/a.png\r\nEND:VCARD\r\n";
    assert_eq!(vcard_photo(remote), None);

    // Rejects host-bearing file URI
    assert_eq!(parse_local_file_uri("file://evil-host/etc/passwd"), None);
    assert_eq!(
        parse_local_file_uri("file:///tmp/my%20photo.png"),
        Some(PathBuf::from("/tmp/my photo.png"))
    );

    // Root confinement: inside, dotdot, symlink escape, sibling lookalike, empty roots
    let base = std::env::temp_dir().join(format!("buzon-confine-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    let evil_sibling = base.join("root-evil");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&evil_sibling).unwrap();

    let inside = root.join("ok.png");
    let outside = evil_sibling.join("secret.png");
    std::fs::write(&inside, b"ok").unwrap();
    std::fs::write(&outside, b"no").unwrap();

    assert!(confine_to_roots(&inside, std::slice::from_ref(&root)).is_some());
    assert!(confine_to_roots(
        &root.join("../root-evil/secret.png"),
        std::slice::from_ref(&root)
    )
    .is_none());
    assert!(confine_to_roots(&outside, std::slice::from_ref(&root)).is_none());
    assert!(confine_to_roots(&inside, &[]).is_none());

    #[cfg(unix)]
    {
        let link = root.join("escape.png");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(confine_to_roots(&link, std::slice::from_ref(&root)).is_none());
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn birthdays_and_calendar_validation() {
    assert_eq!(birthday_parts("1985-04-12"), Some((Some(1985), 4, 12)));
    assert_eq!(
        birthday_parts("19850412T120000Z"),
        Some((Some(1985), 4, 12))
    );
    assert_eq!(birthday_parts("--04-12"), Some((None, 4, 12)));
    assert_eq!(birthday_parts("--0229"), Some((None, 2, 29)));
    assert_eq!(birthday_value(Some(1985), 4, 12), "1985-04-12");
    assert_eq!(birthday_value(None, 4, 12), "--04-12");
    assert!(is_valid_calendar_date(None, 2, 29));
    assert!(!is_valid_calendar_date(Some(1985), 2, 30));
    assert_eq!(default_pretty_birthday("1985-02-30"), "1985-02-30");
}

#[test]
fn groups_resolution_moves_and_suggestions() {
    // Evolution list & fallback parameter parsing
    let evo = parse_vcard_fields(CORPUS[4].1).unwrap();
    assert_eq!(evo.group, Some(GroupFormat::Evolution));
    assert!(evo.hide_addresses);
    assert_eq!(evo.members.len(), 3);
    assert_eq!(evo.members[1].name, "Ann");
    assert_eq!(evo.members[1].email, "ann@x.example");

    // Unnamed group rejected
    assert!(parse_vcard_fields(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nX-EVOLUTION-LIST:TRUE\r\nEND:VCARD\r\n"
    )
    .is_none());

    // Apple & Kind groups resolve members within their book, including people without email
    let person_no_email =
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:p2\r\nFN:No Mail\r\nTEL:123\r\nEND:VCARD\r\n";
    let apple_with_no_mail = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:g2\r\nFN:Close\r\nX-ADDRESSBOOKSERVER-KIND:group\r\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:p1\r\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:p2\r\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:gone\r\nEND:VCARD\r\n";
    let mut cards = vec![
        parse_vcard_fields(CORPUS[0].1).unwrap(),
        parse_vcard_fields(person_no_email).unwrap(),
        parse_vcard_fields(apple_with_no_mail).unwrap(),
        parse_vcard_fields(CORPUS[6].1).unwrap(),
    ];
    resolve_book_members(&mut cards);
    assert_eq!(cards[2].members.len(), 2);
    assert_eq!(cards[2].members[1].name, "No Mail");
    assert!(cards[2].members[1].email.is_empty());
    assert_eq!(
        cards[2].hidden_members,
        vec!["X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:gone"]
    );
    assert_eq!(cards[3].members.len(), 2);

    // Moved card strips book-specific metadata and preserves photo
    let mut detailed = parse_vcard_fields(CORPUS[0].1).unwrap();
    detailed.raw_vcard = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:old-uid\r\nREV:2026\r\nX-EVOLUTION-WEBDAV-HREF:/a\r\nX-EVOLUTION-GOOGLE-ID:1\r\nX-EVOLUTION-M365-ID:2\r\nFN:Pat\r\nEND:VCARD\r\n".to_string();
    detailed.photo = Some(vec![0x89, b'P', b'N', b'G']);
    let moved = moved_vcard(&detailed);
    assert!(!moved.contains("UID:"));
    assert!(!moved.contains("REV:"));
    assert!(!moved.contains("X-EVOLUTION-WEBDAV"));
    assert!(!moved.contains("X-EVOLUTION-GOOGLE"));
    assert!(!moved.contains("X-EVOLUTION-M365"));
    assert!(moved.contains("PHOTO;ENCODING=b;TYPE=PNG:iVBORw=="));

    // Group format per backend
    assert_eq!(group_format_for(None), Some(GroupFormat::Evolution));
    assert_eq!(
        group_format_for(Some("local")),
        Some(GroupFormat::Evolution)
    );
    assert_eq!(group_format_for(Some("webdav")), Some(GroupFormat::Apple));
    assert_eq!(group_format_for(Some("google")), None);
    assert_eq!(group_format_for(Some("microsoft365")), None);
    assert_eq!(group_format_for(Some("ldap")), None);

    // Group suggestions deduplicate and skip empty groups
    let mut g_empty = ContactDetails {
        name: "Empty".into(),
        group: Some(GroupFormat::Evolution),
        ..ContactDetails::default()
    };
    g_empty.members.push(Member {
        name: "No Mail".into(),
        ..Member::default()
    });
    let g_dup1 = evo.clone();
    let g_dup2 = evo.clone();
    let suggested = group_suggestions(vec![g_empty, g_dup1, g_dup2]);
    assert_eq!(suggested.len(), 1);
    assert_eq!(suggested[0].name, "Team");
    assert_eq!(suggested[0].group.as_ref().unwrap().members.len(), 3);
}

#[test]
fn books_naming_filtering_merge_and_local_details() {
    assert!(is_auto_collected("collected-1", "Personal"));
    assert!(is_auto_collected("b1", "Recently Contacted"));
    assert!(is_auto_collected("b1", "Other Contacts"));
    assert!(!is_auto_collected("system-address-book", "Personal"));

    let mut books = vec![
        Book {
            uid: "a".into(),
            name: "A".into(),
            groups: None,
        },
        Book {
            uid: "b".into(),
            name: "B".into(),
            groups: None,
        },
        Book {
            uid: "c".into(),
            name: "C".into(),
            groups: None,
        },
    ];
    prefer_book(&mut books, "b");
    assert_eq!(
        books.iter().map(|b| b.uid.as_str()).collect::<Vec<_>>(),
        vec!["b", "a", "c"]
    );

    assert!(is_local_book(LOCAL_BOOK_UID));
    assert!(!is_local_book("system-address-book"));

    // Custom naming helpers
    assert_eq!(
        with_account_name(
            "CardDAV — ann@dav.example · Personal".into(),
            Some(&"Work".into())
        ),
        "Work · Personal"
    );
    assert_eq!(
        with_given_name(
            "CardDAV — ann@dav.example · Personal".into(),
            Some(&"Team".into())
        ),
        "CardDAV — ann@dav.example · Team"
    );
    assert_eq!(
        with_given_name("Google — ann@gmail.com".into(), Some(&"Main".into())),
        "Google — ann@gmail.com · Main"
    );

    // Source display name & parent chain
    let mut sources: HashMap<String, String> = HashMap::new();
    sources.insert(
        "col1".into(),
        "[Data Source]\nDisplayName=Work\n\n[Collection]\nBackendName=google\nIdentity=ann@gmail.com\n".into(),
    );
    sources.insert(
        "book1".into(),
        "[Data Source]\nDisplayName=Contacts\nParent=col1\n\n[Address Book]\nBackendName=google\n"
            .into(),
    );
    assert_eq!(
        book_display_name(
            sources.get("book1").unwrap(),
            &sources,
            BookLabels::default()
        ),
        "Google — ann@gmail.com · Contacts"
    );

    // EDS source keyfile read from disk
    let tmp = std::env::temp_dir().join(format!("buzon-eds-src-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(
        tmp.join("b1.source"),
        "[Data Source]\nDisplayName=Personal\n",
    )
    .unwrap();
    assert_eq!(source_display_name(&tmp, "b1").as_deref(), Some("Personal"));
    let _ = std::fs::remove_dir_all(&tmp);

    // Local details never load file:// photos
    let local_with_file_photo = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ada\r\nPHOTO:file:///etc/hosts\r\nEND:VCARD\r\n".to_string();
    let local_cards = details_from_local_vcards(
        std::slice::from_ref(&local_with_file_photo),
        "Buzón Address Book",
        default_pretty_birthday,
    );
    assert_eq!(local_cards.len(), 1);
    assert_eq!(local_cards[0].book_uid, LOCAL_BOOK_UID);
    assert_eq!(local_cards[0].raw_vcard, local_with_file_photo);
    assert!(local_cards[0].photo.is_none());

    // merge_target matches case-insensitively and ignores groups
    let vcards = vec![CORPUS[4].1.to_string(), CORPUS[0].1.to_string()];
    assert!(merge_target(&vcards, "team").is_none());
    assert!(merge_target(&vcards, "  pat doe ").is_some());

    // merge_found deduplicates and flags from_directory
    let known = vec![Suggestion {
        name: "Pat".into(),
        email: "pat@work.example".into(),
        from_contacts: true,
        score: 5,
        ..Suggestion::default()
    }];
    let dir = vec![
        Suggestion {
            name: "Pat Doe".into(),
            email: "PAT@work.example".into(),
            from_contacts: true,
            from_directory: true,
            ..Suggestion::default()
        },
        Suggestion {
            name: "New".into(),
            email: "new@work.example".into(),
            from_contacts: true,
            from_directory: true,
            ..Suggestion::default()
        },
    ];
    let merged = merge_found(known, &dir, "pat");
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].email, "pat@work.example");
    assert!(merged[0].from_directory);
    assert_eq!(merged[1].email, "new@work.example");
}
