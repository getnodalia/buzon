// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

use std::collections::HashMap;

use buzon_cache::{
    body_text, folders_equal, note_msgid_case, Cache, GalleryQuery, MailScope, ScopedFolder,
    SearchQuery,
};
use buzon_config::smart_folders::SmartPrefilter;
use buzon_models::{
    Attachment, AttachmentMeta, Folder, FolderHierarchy, FolderKind, GallerySort, Importance,
    Message,
};

fn mk_folder(path: &str, name: &str, kind: FolderKind) -> Folder {
    Folder {
        id: 0,
        account_id: 1,
        name: name.into(),
        path: path.into(),
        kind,
        unread: 0,
        childless: false,
    }
}

#[test]
fn smart_scan_and_gmail_tag_matching() {
    let cache = Cache::in_memory().unwrap();
    let mut m1 = Message::with_ids(1, 0, 1);
    m1.timestamp = 100;
    m1.starred = true;
    m1.unread = true;
    m1.answered = true;
    m1.forwarded = true;
    m1.bcc = "secret@x".into();
    m1.preview = "first preview".into();
    m1.keywords = vec!["$label1".into()];
    m1.labels = vec![
        "Work/Projects".into(),
        buzon_formats::folder_name::encode("été"),
    ];
    m1.importance = Importance::High;

    let mut m2 = Message::with_ids(1, 0, 2);
    m2.timestamp = 200;
    m2.starred = false;
    m2.message_id = "<m2@x>".into();
    m2.labels = vec!["Work".into()];

    cache.save_messages(1, "INBOX", &[m1.clone(), m2.clone()]);
    cache.set_local_tag(1, "<m2@x>", "localtag", true);

    assert!(cache
        .smart_scan(1, Some(&[]), &[], SmartPrefilter::default(), 10, |_| true)
        .is_empty());
    assert!(cache
        .smart_scan(1, None, &[], SmartPrefilter::default(), 0, |_| true)
        .is_empty());

    let pre = SmartPrefilter {
        starred: Some(true),
        unread: Some(true),
        attachment: None,
    };
    let hits = cache.smart_scan(1, Some(&["INBOX".into()]), &[], pre, 10, |_| true);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].1.uid, 1);
    assert!(hits[0].1.answered);
    assert!(hits[0].1.forwarded);
    assert_eq!(hits[0].1.bcc, "secret@x");
    assert_eq!(hits[0].1.importance, Importance::High);

    // "Work" must NOT match nested "Work/Projects".
    let work_hits = cache.messages_with_keyword(1, "$work", "Work");
    assert_eq!(work_hits.len(), 1);
    assert_eq!(work_hits[0].1.uid, 2);

    // Non-ASCII Gmail label encoded via modified UTF-7 matches case-insensitively on ASCII letters.
    let ete_hits = cache.messages_with_keyword(1, "$ete", "éTé");
    assert_eq!(ete_hits.len(), 1);
    assert_eq!(ete_hits[0].1.uid, 1);

    // Local tag matches too.
    let local_hits = cache.messages_with_keyword(1, "LOCALTAG", "Local");
    assert_eq!(local_hits.len(), 1);
    assert_eq!(local_hits[0].1.uid, 2);
}

#[test]
fn threading_summaries_groups_and_backfill_watermarks() {
    let cache = Cache::in_memory().unwrap();
    cache.save_folders(
        1,
        &[
            mk_folder("INBOX", "Inbox", FolderKind::Inbox),
            mk_folder("Sent", "Sent", FolderKind::Sent),
            mk_folder("Drafts", "Drafts", FolderKind::Drafts),
            mk_folder("Trash", "Trash", FolderKind::Trash),
            mk_folder("All Mail", "All Mail", FolderKind::Archive),
        ],
    );

    let mut root = Message::with_ids(1, 0, 1);
    root.message_id = "<root@x>".into();
    root.from_name = "Alice".into();
    root.timestamp = 100;
    root.subject = "Hello".into();

    let mut reply_sent = Message::with_ids(1, 0, 2);
    reply_sent.message_id = "<r1@x>".into();
    reply_sent.references = "<root@x>".into();
    reply_sent.from_name = "Me".into();
    reply_sent.timestamp = 200;
    reply_sent.subject = "Re: Hello".into();

    // Gmail duplicate copy of reply_sent in All Mail should count once.
    let mut dup = reply_sent.clone();
    dup.uid = 20;

    let mut draft = Message::with_ids(1, 0, 3);
    draft.message_id = "<d1@x>".into();
    draft.references = "<root@x> <r1@x>".into();
    draft.from_name = "DraftMe".into();
    draft.timestamp = 300;
    draft.subject = "Re: Hello".into();

    let mut trashed = Message::with_ids(1, 0, 4);
    trashed.message_id = "<t1@x>".into();
    trashed.references = "<root@x>".into();
    trashed.timestamp = 400;

    // Unrelated message containing account_id digit inside references_ must never match.
    let mut unrelated = Message::with_ids(1, 0, 5);
    unrelated.message_id = "<u@x>".into();
    unrelated.references = "<31337@elsewhere>".into();
    unrelated.timestamp = 500;

    cache.save_messages(1, "INBOX", &[root, unrelated]);
    cache.save_messages(1, "Sent", &[reply_sent]);
    cache.save_messages(1, "All Mail", &[dup]);
    cache.save_messages(1, "Drafts", &[draft]);
    cache.save_messages(1, "Trash", &[trashed]);

    let groups = vec![
        ("g1".to_string(), vec!["<root@x>".to_string()]),
        ("empty".to_string(), vec!["<missing@x>".to_string()]),
    ];
    let summaries = cache.thread_summaries(1, &groups);
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].0, "g1");
    // root + reply_sent (deduped) + draft = 3 (trash excluded)
    assert_eq!(summaries[0].1.count, 3);
    // Draft is newer (300) but unsent, so latest must be reply_sent (200).
    assert_eq!(
        summaries[0].1.latest.as_ref().map(|l| l.timestamp),
        Some(200)
    );

    let single = cache.messages_by_thread_ids(1, &["<root@x>".into()]);
    let ids = vec!["<root@x>".to_string()];
    let empty_ids: Vec<String> = vec!["<missing@x>".to_string()];
    let batched = cache.messages_by_thread_groups(1, &[&ids, &empty_ids]);
    assert_eq!(batched.len(), 2);
    assert_eq!(batched[0], single);
    assert!(batched[1].is_empty());

    assert_eq!(cache.refs_repair_state(1, "INBOX"), (u32::MAX, false));
    cache.set_refs_repair_state(1, "INBOX", 50, true);
    assert_eq!(cache.refs_repair_state(1, "INBOX"), (50, true));

    assert_eq!(cache.label_fill_state(1, "INBOX"), (u32::MAX, false));
    cache.set_label_fill_state(1, "INBOX", 12, true);
    assert_eq!(cache.label_fill_state(1, "INBOX"), (12, true));

    let need = cache.uids_needing_references(1, "Sent", 10, 10);
    assert_eq!(need, vec![(2, "<root@x>".into())]);
    // Already-multi-ref reply in Drafts is NOT returned.
    assert!(cache
        .uids_needing_references(1, "Drafts", 10, 10)
        .is_empty());
}

#[test]
fn fts5_offline_local_copies_drafts_outbox_and_gallery() {
    let cache = Cache::in_memory().unwrap();
    cache.save_folders(
        1,
        &[
            mk_folder("INBOX", "Inbox", FolderKind::Inbox),
            mk_folder("[Gmail]/All Mail", "All Mail", FolderKind::Archive),
        ],
    );
    assert!(folders_equal(
        &cache.load_folders(1),
        &[
            mk_folder("INBOX", "Inbox", FolderKind::Inbox),
            mk_folder("[Gmail]/All Mail", "All Mail", FolderKind::Archive),
        ]
    ));

    let mut m1 = Message::with_ids(1, 0, 1);
    m1.message_id = "<same@x>".into();
    m1.from_name = "Dana".into();
    m1.from_addr = "dana@x".into();
    m1.to = "bob@x, carol@x".into();
    m1.subject = "Budget".into();
    m1.timestamp = 1000;
    m1.has_attachment = true;

    let mut m1_copy = m1.clone();
    m1_copy.uid = 99;

    cache.save_messages(1, "INBOX", &[m1]);
    cache.save_messages(1, "[Gmail]/All Mail", &[m1_copy]);

    // PLACE_ORDER prefers INBOX over All Mail and deduplicates sibling copies.
    let missing = cache.offline_missing(1, Some(500), true, true, &[], 10);
    assert_eq!(missing, vec![("INBOX".into(), 1)]);
    assert_eq!(cache.local_copy_pending(1, &[]), 1);

    // Save body + FTS5 diacritic/phrase matching + overwrite cleanup.
    cache.save_body(
        1,
        "INBOX",
        1,
        "<style>.x{color:red}</style><p>M\u{e1}rio Rossi invoice</p>",
    );
    assert_eq!(body_text("<p>Hi</p><br><p>There</p>"), "Hi\n\nThere");
    assert_eq!(cache.find_body_text("mario", 10).len(), 1);
    assert_eq!(cache.find_body_text("mario rossi", 10).len(), 1);
    assert_eq!(cache.find_body_text("rossi mario", 10).len(), 0);
    assert!(cache.find_body_text("color", 10).is_empty());

    // Sibling copy reads cached body via fallback.
    assert!(cache.load_body(1, "[Gmail]/All Mail", 99).is_some());

    // Overwrite removes old tokens.
    cache.save_body(1, "INBOX", 1, "<p>Replacement body</p>");
    assert!(cache.find_body_text("mario", 10).is_empty());
    assert_eq!(cache.find_body_text("replace", 10).len(), 1);

    // Local copy ledger normalizes by message_id across folder moves.
    cache.note_local_copy(1, &("<same@x>".into(), "INBOX".into(), 1));
    assert!(cache.is_local_copy(1, &("<same@x>".into(), "Other".into(), 777)));
    assert_eq!(cache.local_copy_pending(1, &[]), 0);

    // remove_downloaded_sparing works cleanly even when keep is empty!
    let removed = cache.remove_downloaded_sparing(2000, &[]).unwrap();
    assert_eq!(removed, 1);
    assert!(cache.find_body_text("replace", 10).is_empty());

    // Draft copies exact 5-tuple match & prune.
    cache.save_draft_copy(1, "Drafts", 10, "<d@x>", 500, b"raw-draft");
    cache.save_draft_copy(1, "Drafts", 11, "<d2@x>", 501, b"old-draft");
    assert_eq!(
        cache
            .load_draft_copy(1, "Drafts", 10, "<d@x>", 500)
            .as_deref(),
        Some(b"raw-draft".as_slice())
    );
    assert!(cache
        .load_draft_copy(1, "Drafts", 10, "<d@x>", 999)
        .is_none());
    cache.prune_draft_copies(1, "Drafts", &[10]);
    assert_eq!(cache.draft_copies_in(1, "Drafts").len(), 1);

    // Outbox lifecycle.
    let id = cache
        .queue_outbox_at(
            1,
            "me@x",
            &["to@x".into(), "bcc@x".into()],
            "to@x",
            "Hello",
            "Preview",
            b"MIME",
            Some("Sent"),
            "offline",
            Some(9999),
            100,
        )
        .unwrap();
    cache.set_outbox_forwards(id, "INBOX:1");
    cache.record_outbox_failure(id, "still offline");
    let items = cache.outbox_items(1);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].rcpts, vec!["to@x", "bcc@x"]);
    assert_eq!(items[0].attempts, 2);
    assert_eq!(items[0].last_error, "still offline");
    assert_eq!(items[0].forwards, "INBOX:1");
    cache.delete_outbox(id);
    assert!(cache.outbox_items(1).is_empty());

    // Gallery scan, paging, wildcard escaping, and data_cap.
    assert_eq!(cache.unscanned_attachment_count(1, "INBOX"), 1);
    cache.save_attachment_meta(
        1,
        "INBOX",
        1,
        &[
            AttachmentMeta {
                idx: 0,
                name: "report.pdf".into(),
                mime: "application/pdf".into(),
                size: 500,
                section: "2".into(),
            },
            AttachmentMeta {
                idx: 1,
                name: "100%_budget.xlsx".into(),
                mime: "application/vnd.ms-excel".into(),
                size: 200,
                section: "3".into(),
            },
        ],
    );
    assert_eq!(cache.unscanned_attachment_count(1, "INBOX"), 0);
    cache.save_attachments(
        1,
        "INBOX",
        1,
        &[Attachment {
            name: "report.pdf".into(),
            data: vec![1u8; 50],
        }],
    );

    let tokens = vec!["%".to_string()];
    let pct_query = GalleryQuery {
        folders: &[],
        account_id: Some(1),
        tokens: &tokens,
        bucket: 0,
        sort: GallerySort::Newest,
        limit: 10,
        offset: 0,
        data_cap: 10,
    };
    assert_eq!(cache.gallery_total(&pct_query), 1);
    assert_eq!(cache.gallery_page(&pct_query)[0].name, "100%_budget.xlsx");

    let all_q = GalleryQuery {
        folders: &[],
        account_id: Some(1),
        tokens: &[],
        bucket: 0,
        sort: GallerySort::Largest,
        limit: 10,
        offset: 0,
        data_cap: 10,
    };
    let page = cache.gallery_page(&all_q);
    assert_eq!(page.len(), 2);
    assert_eq!(page[0].name, "report.pdf");
    assert!(page[0].downloaded);
    assert!(page[0].data.is_none()); // exceeds data_cap = 10

    // Address history & account addresses.
    cache.record_addresses(&[("Zoe".into(), "zoe@x".into())]);
    let addrs = cache.account_addresses(1);
    assert!(addrs.contains("dana@x"));
    assert!(addrs.contains("bob@x"));
    assert!(addrs.contains("carol@x"));
    let hist = cache.address_history();
    assert!(hist.iter().any(|(_, e, _)| e == "zoe@x"));
}

#[test]
fn assistant_scope_isolation_and_account_claiming() {
    let cache = Cache::in_memory().unwrap();
    let mut m1 = Message::with_ids(1, 0, 1);
    m1.message_id = "<shared@x>".into();
    m1.subject = "Quarterly".into();
    m1.timestamp = 100;
    let mut m2 = Message::with_ids(2, 0, 1);
    m2.message_id = "<priv@x>".into();
    m2.subject = "Secret".into();
    m2.timestamp = 200;

    cache.save_folders(1, &[mk_folder("INBOX", "Inbox", FolderKind::Inbox)]);
    cache.save_folders(2, &[mk_folder("INBOX", "Inbox", FolderKind::Inbox)]);
    cache.save_messages(1, "INBOX", &[m1]);
    cache.save_messages(2, "INBOX", &[m2]);
    cache.save_body(1, "INBOX", 1, "<p>hiddenneedle</p>");
    cache.save_body(2, "INBOX", 1, "<p>hiddenneedle</p>");

    // Account 1 cannot read bodies; Account 2 can read bodies.
    let scopes = vec![
        MailScope {
            account_id: 1,
            read_bodies: false,
            shared_paths: vec!["INBOX".into()],
            folder: Some(ScopedFolder::Path("INBOX".into())),
        },
        MailScope {
            account_id: 2,
            read_bodies: true,
            shared_paths: vec!["INBOX".into()],
            folder: None,
        },
    ];
    let q = SearchQuery {
        terms: vec!["hiddenneedle".into()],
        ..SearchQuery::default()
    };
    let hits = cache.find_messages(&scopes, &q, 10, 0);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0, 2);

    // Account claiming renumbers accounts cleanly across ACCOUNT_TABLES.
    cache
        .claim_accounts(&[(1, "a@x".into()), (2, "b@x".into())])
        .unwrap();
    cache
        .claim_accounts(&[(1, "b@x".into()), (2, "a@x".into())])
        .unwrap();
    assert_eq!(cache.load_messages(1, "INBOX", 1)[0].subject, "Secret");
    assert_eq!(cache.load_messages(2, "INBOX", 1)[0].subject, "Quarterly");

    // Hierarchy, Message-ID case preservation, preview preservation on upsert.
    let h = FolderHierarchy::imap(Some('.'), Some("INBOX.".into())).unsaid();
    cache.save_imap_hierarchy(1, &h);
    assert_eq!(cache.load_imap_hierarchy(1), Some(h));

    note_msgid_case("<MiXeD@ExAmPlE>");
    let mut updated = cache.load_messages(1, "INBOX", 1)[0].clone();
    updated.preview = "cached preview".into();
    cache.upsert_messages(1, "INBOX", &[updated.clone()]);
    assert_eq!(cache.exact_msgids("<mixed@example>"), "<MiXeD@ExAmPlE>");
    updated.preview = String::new();
    cache.upsert_messages(1, "INBOX", &[updated]);
    assert_eq!(
        cache.load_messages(1, "INBOX", 1)[0].preview,
        "cached preview"
    );

    // Batch Gmail label updates.
    let mut batch = HashMap::new();
    batch.insert(1, vec!["LabelA".into()]);
    assert_eq!(cache.set_gmail_labels(1, "INBOX", &batch), 1);
    assert_eq!(cache.set_gmail_labels(1, "INBOX", &batch), 0);
}
