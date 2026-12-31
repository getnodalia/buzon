// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use buzon_contacts::details::Member;
use buzon_contacts::edit::{new_group_vcard, GroupEdit};
use buzon_contacts::local::{
    content_uid, count_in, create_in, decode_quoted_printable, decode_text, delete_in, emails_in,
    export_to_in, group_vcards_in, import_file_in, insert_uid, list_vcards_in, modify_in, open_at,
    open_read_at, photo_entries_in, split_vcards, upsert_all_in, vcard_by_uid_in, LocalError,
    MAX_VCARD_BYTES,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("buzon-local-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn content_uids_stay_the_same() {
    let crlf = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ada\r\nEND:VCARD\r\n\r\n";
    let lf = "BEGIN:VCARD\nVERSION:3.0\nFN:Ada\nEND:VCARD\n";
    assert_eq!(content_uid(crlf), "buzon-9f293ea101dd5869a7b8b61d");
    assert_eq!(content_uid(lf), "buzon-9f293ea101dd5869a7b8b61d");
}

#[test]
fn reading_the_book_leaves_the_file_untouched() {
    let dir = temp_dir("ro");
    let db = dir.join("local_contacts.db");
    {
        let conn = open_at(&db).unwrap();
        create_in(
            &conn,
            "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ada\r\nEMAIL:ada@x.example\r\nEND:VCARD\r\n",
        )
        .unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&db).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    let before = std::fs::read(&db).unwrap();
    let _w = open_at(&db).unwrap();
    let _r = open_read_at(&db).unwrap().unwrap();
    let after = std::fs::read(&db).unwrap();
    assert_eq!(before, after);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn splitting_vcards_handles_multiple_lf_folding_junk_and_truncation() {
    let multi = "junk before\nBEGIN:VCARD\nVERSION:3.0\nFN:One\nEND:VCARD\nmore junk\nbegin:vcard\r\nFN:Two\r\n  Folded\r\nend:vcard\r\n";
    let (cards, truncated) = split_vcards(multi);
    assert_eq!(truncated, 0);
    assert_eq!(cards.len(), 2);
    assert!(cards[0].contains("\r\n"));
    assert!(cards[1].contains("FN:Two\r\n  Folded\r\n"));

    let trunc_mid = "BEGIN:VCARD\nFN:Cut\nBEGIN:VCARD\nFN:Kept\nEND:VCARD\n";
    let (cards, truncated) = split_vcards(trunc_mid);
    assert_eq!(truncated, 1);
    assert_eq!(cards.len(), 1);
    assert!(cards[0].contains("FN:Kept"));

    let trunc_end = "BEGIN:VCARD\nFN:Ok\nEND:VCARD\nBEGIN:VCARD\nFN:Unclosed";
    let (cards, truncated) = split_vcards(trunc_end);
    assert_eq!(truncated, 1);
    assert_eq!(cards.len(), 1);
}

#[test]
fn decode_text_handles_bom_latin1_utf16_and_binary() {
    let bom_utf8 = b"\xEF\xBB\xBFBEGIN:VCARD\nFN:Caf\xC3\xA9\nEND:VCARD\n";
    assert_eq!(
        decode_text(bom_utf8).unwrap(),
        "BEGIN:VCARD\nFN:Café\nEND:VCARD\n"
    );

    let latin1 = b"BEGIN:VCARD\nFN:Jos\xE9\nEND:VCARD\n";
    assert_eq!(
        decode_text(latin1).unwrap(),
        "BEGIN:VCARD\nFN:José\nEND:VCARD\n"
    );

    assert_eq!(
        decode_text(b"\xFF\xFEB\x00"),
        Err(LocalError::Utf16Unsupported)
    );
    assert_eq!(
        decode_text(b"\xFE\xFF\x00B"),
        Err(LocalError::Utf16Unsupported)
    );
    assert_eq!(decode_text(b"abc\x00def"), Err(LocalError::NotTextFile));
}

#[test]
fn insert_uid_goes_before_end_marker() {
    let card = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ada\r\nEND:VCARD\r\n";
    let with_uid = insert_uid(card, "buzon-123");
    assert_eq!(
        with_uid,
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ada\r\nUID:buzon-123\r\nEND:VCARD\r\n"
    );
}

#[test]
fn quoted_printable_v21_decoding_leaves_v30_untouched() {
    let card21 = "BEGIN:VCARD\r\nVERSION:2.1\r\nFN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Jos=C3=A9 =\r\nGarc=C3=ADa\r\nNOTE;CHARSET=ISO-8859-1;QUOTED-PRINTABLE:Caf=E9=0D=0ALine 2\r\nEND:VCARD\r\n";
    let decoded = decode_quoted_printable(card21);
    assert!(decoded.contains("FN:José García\r\n"), "got: {decoded}");
    assert!(decoded.contains("NOTE:Café\\nLine 2\r\n"), "got: {decoded}");

    let card30 = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Plain=3DText\r\nEND:VCARD\r\n";
    assert_eq!(decode_quoted_printable(card30), card30);
}

#[test]
fn import_crud_groups_photos_export_and_schema_guard() {
    let dir = temp_dir("crud");
    let db = dir.join("local_contacts.db");
    let mut conn = open_at(&db).unwrap();

    // Import adds, updates, and is idempotent; duplicate UID in one batch keeps first
    let c1 =
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ada\r\nEMAIL:ada@x.example\r\nEND:VCARD\r\n".to_string();
    let c_dup1 = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:First\r\nEMAIL:first@x.example\r\nEND:VCARD\r\n".to_string();
    let c_dup2 = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Second\r\nEMAIL:second@x.example\r\nEND:VCARD\r\n".to_string();
    let c_empty = "BEGIN:VCARD\r\nVERSION:3.0\r\nEND:VCARD\r\n".to_string();
    let c_group = new_group_vcard(&GroupEdit {
        name: "Team".into(),
        members: vec![Member {
            name: "Ada".into(),
            email: "ada@x.example".into(),
            ..Member::default()
        }],
        hide_addresses: true,
        kept: Vec::new(),
    });

    let out1 = upsert_all_in(&mut conn, &[c1.clone(), c_dup1, c_dup2, c_empty, c_group]).unwrap();
    assert_eq!(out1.added, 3);
    assert_eq!(out1.updated, 0);
    assert_eq!(out1.skipped, 2);
    assert_eq!(out1.errors, 0);
    assert_eq!(count_in(&conn).unwrap(), 2); // group excluded from people count
    assert_eq!(group_vcards_in(&conn).unwrap().len(), 1);
    assert!(vcard_by_uid_in(&conn, "u1")
        .unwrap()
        .unwrap()
        .contains("FN:First"));

    // Re-importing same card updates cleanly
    let out2 = upsert_all_in(&mut conn, &[c1]).unwrap();
    assert_eq!(out2.added, 0);
    assert_eq!(out2.updated, 1);

    // Oversized card counted as error
    let huge = format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Big\r\nNOTE:{}\r\nEND:VCARD\r\n",
        "x".repeat(MAX_VCARD_BYTES + 10)
    );
    let out_huge = upsert_all_in(&mut conn, &[huge]).unwrap();
    assert_eq!(out_huge.errors, 1);

    // Create rejects empty card
    assert_eq!(
        create_in(&conn, "BEGIN:VCARD\r\nVERSION:3.0\r\nEND:VCARD\r\n"),
        Err(LocalError::MissingFields)
    );

    // Create, modify, delete keep email index in sync + stored UID generated
    let uid = create_in(
        &conn,
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Grace\r\nEMAIL:grace@x.example\r\nPHOTO;ENCODING=b;TYPE=PNG:iVBORw==\r\nEND:VCARD\r\n",
    )
    .unwrap();
    assert!(uid.starts_with("buzon-"));
    let stored = vcard_by_uid_in(&conn, &uid).unwrap().unwrap();
    assert!(stored.contains(&format!("UID:{uid}")));
    assert_eq!(
        photo_entries_in(&conn).unwrap(),
        vec![("grace@x.example".into(), uid.clone())]
    );

    modify_in(
        &conn,
        &format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:Grace Hopper\r\nEMAIL:hopper@x.example\r\nEND:VCARD\r\n"),
    )
    .unwrap();
    let all_emails = emails_in(&conn).unwrap();
    assert!(all_emails.iter().any(|(_, e)| e == "hopper@x.example"));
    assert!(!all_emails.iter().any(|(_, e)| e == "grace@x.example"));

    // Export writes all cards
    let export_path = dir.join("out.vcf");
    let exported = export_to_in(&conn, &export_path).unwrap();
    assert_eq!(exported, list_vcards_in(&conn).unwrap().len());

    delete_in(&conn, &uid).unwrap();
    assert!(vcard_by_uid_in(&conn, &uid).unwrap().is_none());
    assert!(!emails_in(&conn)
        .unwrap()
        .iter()
        .any(|(_, e)| e == "hopper@x.example"));

    // Import from file with a truncated card
    let vcf = dir.join("batch.vcf");
    std::fs::write(
        &vcf,
        "BEGIN:VCARD\nVERSION:3.0\nFN:Linus\nEMAIL:linus@x.example\nEND:VCARD\nBEGIN:VCARD\nFN:Broken",
    )
    .unwrap();
    let file_out = import_file_in(&mut conn, &vcf).unwrap();
    assert_eq!(file_out.added, 1);
    assert_eq!(file_out.errors, 1);

    // Newer schema version is refused
    conn.execute_batch("PRAGMA user_version = 99;").unwrap();
    drop(conn);
    assert_eq!(
        open_at(&db).unwrap_err(),
        LocalError::NewerSchema { version: 99 }
    );
    assert_eq!(
        open_read_at(&db).unwrap_err(),
        LocalError::NewerSchema { version: 99 }
    );

    let _ = std::fs::remove_dir_all(&dir);
}
