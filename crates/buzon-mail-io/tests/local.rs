// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use buzon_cache::Cache;
use buzon_config::accounts::blank_account;
use buzon_mail_io::local::copy::{
    append_ledger, copy, forget, ledger_name, local_name, read_ledger, register_at,
};
use buzon_mail_io::local::import::{
    mbox_flags, mbox_folder, message_id_of, plan_maildir, plan_mbox, plan_source, read_item,
    unescape_from,
};
use buzon_mail_io::local::maildir::{decode_name, encode_name, Maildir, INBOX};
use buzon_models::{Folder, FolderKind, Message};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("buzon-local-test-{}-{n}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn maildir_folders_uids_flags_keywords_moves_and_renames() {
    let root = temp_dir("maildir");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let mut store = Maildir::open(root.clone()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&root).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    assert!(store.has_folder(INBOX));
    assert!(store.has_folder("Trash"));

    assert_eq!(encode_name("v1.2_final"), "v1_2E2_5Ffinal");
    assert_eq!(decode_name("v1_2E2_5Ffinal"), "v1.2_final");
    assert_eq!(decode_name("plain_name"), "plain_name");

    store.create_folder("Work/v1.2_final").unwrap();
    assert!(store.create_folder("Work/v1.2_final").is_err());
    assert!(store.create_folder("a//b").is_err());
    assert!(store.create_folder(INBOX).is_err());
    assert!(store
        .folder_paths()
        .contains(&"Work/v1.2_final".to_string()));

    let u1 = store
        .deliver(INBOX, b"Subject: One\r\n\r\nhi", "", &[])
        .unwrap();
    let u2 = store
        .deliver(
            INBOX,
            b"Subject: Two\r\n\r\nhey",
            "S",
            &["$label1".into(), "Work".into()],
        )
        .unwrap();
    assert_eq!((u1, u2), (1, 2));
    assert_eq!(store.counts(INBOX), (2, 1));

    // Reopen preserves UIDs and next UID is 3.
    let mut reopened = Maildir::open(root.clone()).unwrap();
    let u3 = reopened
        .deliver(INBOX, b"Subject: Three\r\n\r\n!", "", &[])
        .unwrap();
    assert_eq!(u3, 3);

    // Flags stay sorted and keywords map cleanly via dovecot-keywords.
    reopened.set_flags(INBOX, 1, "SR", "").unwrap();
    let e1 = reopened.entry(INBOX, 1).unwrap();
    assert_eq!(e1.flags, "RS");
    assert!(reopened.set_keyword(INBOX, 1, "Urgent", true).unwrap());
    assert!(reopened
        .entry(INBOX, 1)
        .unwrap()
        .keywords
        .contains(&"Urgent".to_string()));

    // Moving remaps keyword letters across folders cleanly.
    let moved_uid = reopened.move_to(INBOX, 2, "Dest").unwrap();
    assert_eq!(moved_uid, 1);
    let moved_entry = reopened.entry("Dest", moved_uid).unwrap();
    assert!(moved_entry.has('S'));
    assert!(moved_entry.keywords.contains(&"$label1".to_string()));
    assert!(moved_entry.keywords.contains(&"Work".to_string()));

    // External file put in new/ gets promoted to cur/ and numbered after existing UIDs.
    fs::write(
        root.join("new").join("999999.hand"),
        b"Subject: Hand\r\n\r\n",
    )
    .unwrap();
    let scanned = reopened.scan(INBOX).unwrap();
    assert!(scanned.iter().any(|e| e.uid == 4));

    // Renaming folder takes subfolders along without touching siblings.
    reopened.create_folder("Team").unwrap();
    reopened.create_folder("Team/2025").unwrap();
    reopened.create_folder("Teamwork").unwrap();
    reopened.rename_folder("Team", "Jobs").unwrap();
    let paths = reopened.folder_paths();
    assert!(paths.contains(&"Jobs".to_string()));
    assert!(paths.contains(&"Jobs/2025".to_string()));
    assert!(paths.contains(&"Teamwork".to_string()));
    assert!(!paths.contains(&"Team".to_string()));
    assert!(reopened.rename_folder(INBOX, "Other").is_err());

    // Delete refuses non-empty folder and INBOX; succeeds once empty.
    assert!(reopened.delete_folder(INBOX).is_err());
    assert!(reopened.delete_folder("Dest").is_err());
    reopened.delete("Dest", moved_uid).unwrap();
    assert!(reopened.read("Dest", moved_uid).is_err());
    reopened.delete_folder("Dest").unwrap();

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn copy_ledger_local_name_and_dedup_delivery() {
    assert_eq!(local_name("INBOX", Some(FolderKind::Inbox)), "Inbox");
    assert_eq!(local_name("INBOX.Sent", None), "Sent");
    assert_eq!(local_name("INBOX.Work.2025", None), "Work/2025");
    assert_eq!(local_name("[Gmail]/Sent Mail", None), "[Gmail]/Sent Mail");
    assert_eq!(local_name("Entw&APw-rfe", None), "Entwürfe");

    let root = temp_dir("copy");
    let ledger = root
        .join("buzon-copied")
        .join(ledger_name("ada/1 @x.example"));
    assert!(ledger_name("ada/1 @x.example").ends_with(".txt"));
    append_ledger(&ledger, &("<m1@x>".into(), String::new(), 0)).unwrap();
    append_ledger(&ledger, &(String::new(), "INBOX".into(), 9)).unwrap();
    assert_eq!(read_ledger(&ledger).len(), 2);

    let cache = Cache::in_memory().unwrap();
    cache.save_folders(
        77,
        &[Folder {
            id: 1,
            account_id: 77,
            name: "Inbox".into(),
            path: "INBOX".into(),
            kind: FolderKind::Inbox,
            unread: 0,
            childless: false,
        }],
    );
    let mut msg = Message::with_ids(77, 1, 5);
    msg.message_id = "<copy1@x>".into();
    msg.unread = false;
    cache.save_messages(77, "INBOX", &[msg]);

    let mut acc = blank_account();
    acc.label = Some("Work".into());
    acc.email = "ada@work.example".into();
    acc.copy_to_local = true;

    register_at(77, &acc, root.clone());
    copy(&cache, 77, "INBOX", 5, b"Subject: Hi\r\n\r\nbody");
    copy(&cache, 77, "INBOX", 5, b"Subject: Hi\r\n\r\nbody");
    forget(77);

    let store = Maildir::open(root.clone()).unwrap();
    assert!(store.has_folder("Work"));
    assert!(store.has_folder("Work/Inbox"));
    assert_eq!(store.counts("Work/Inbox"), (1, 0));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mbox_and_maildir_import_planning_and_flags() {
    let dir = temp_dir("import");
    let sbd = dir.join("Work.sbd").join("Projects.sbd");
    fs::create_dir_all(&sbd).unwrap();
    let mbox_path = sbd.join("Old.mbox");
    assert_eq!(mbox_folder(&mbox_path), "Work/Projects/Old");
    assert_eq!(mbox_folder(&dir.join("Inbox")), "INBOX");

    let mbox_content = concat!(
        "From a@x Mon Jan 1 00:00:00 2026\n",
        "Message-ID: <one@x>\n",
        "Status: RO\n",
        "Subject: First\n\n",
        ">From someone\n",
        ">>From nested\n\n",
        "From b@x Mon Jan 1 00:01:00 2026\n",
        "X-Mozilla-Status: 0005\n",
        "Subject: Second\n\n",
        "body\n\n",
        "From c@x Mon Jan 1 00:02:00 2026\n",
        "X-Mozilla-Status: 0009\n",
        "Subject: Expunged\n\n",
        "gone\n"
    );
    fs::write(&mbox_path, mbox_content).unwrap();

    let items = plan_mbox(&mbox_path).unwrap();
    assert_eq!(items.len(), 3);
    let (raw0, flags0, _) = read_item(&items[0]).unwrap().unwrap();
    assert_eq!(flags0, "S");
    assert!(String::from_utf8_lossy(&raw0).contains("From someone\n>From nested"));
    assert_eq!(message_id_of(&raw0).as_deref(), Some("one@x"));

    let (_, flags1, _) = read_item(&items[1]).unwrap().unwrap();
    assert_eq!(flags1, "FS");
    assert!(read_item(&items[2]).unwrap().is_none());

    assert_eq!(unescape_from(b">From a\nNormal\n"), b"From a\nNormal\n");
    assert_eq!(mbox_flags(b"X-Status: D\r\n\r\n"), None);

    // Maildir import skips trashed messages and refuses self-import.
    let src_md = dir.join("src_md");
    let mut md = Maildir::open(src_md.clone()).unwrap();
    md.deliver(INBOX, b"Message-ID: <k@x>\r\n\r\nhi", "S", &["Tag1".into()])
        .unwrap();
    md.deliver(INBOX, b"Message-ID: <t@x>\r\n\r\ntrash", "T", &[])
        .unwrap();

    let planned = plan_maildir(&src_md).unwrap();
    assert_eq!(planned.len(), 1);
    assert_eq!(planned[0].keywords, vec!["Tag1"]);
    assert!(plan_source(&src_md, &src_md).unwrap().is_empty());

    let mut seen: HashSet<String> = HashSet::new();
    seen.insert("k@x".into());
    assert!(seen.contains("k@x"));

    let _ = fs::remove_dir_all(&dir);
}
