// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Golden-file TOML schema parity tests and behavioral tests for `buzon-config`.

use std::collections::HashSet;
use std::path::PathBuf;

use buzon_config::accounts::{
    blank_account, sender_identity, split_identity, ConfigFile, Protocol,
};
use buzon_config::assistant::{AccountGrant, AssistantCap};
use buzon_config::bundle::{keep_client_secrets, strip_client_secrets, SettingsBundle};
use buzon_config::filters::{
    filter_body_needles_for, forward_start, parse_forward_addresses, FilterCondition, FilterField,
    FilterInput, FilterMatch, FilterRule, FiltersFile,
};
use buzon_config::focus::{FocusMode, FocusPart};
use buzon_config::forwarded::forward_key;
use buzon_config::look::{list_column_widths_from, ListColumn, ListLayout, ReadingPane};
use buzon_config::prefs::{NotificationButton, NotificationButtons, OfflineMail};
use buzon_config::privacy::{apply_new_defaults, PrivacyFile};
use buzon_config::remembered::{InviteAnswerFile, ReadByFile, ReceiptAnswerFile, UnsubscribedFile};
use buzon_config::sections::{SectionPlacement, UnifiedChips, UnifiedKinds};
use buzon_config::smart_folders::{
    new_smart_folder_id, SmartCondition, SmartField, SmartFolder, SmartFoldersFile, SmartInput,
    SmartPrefilter,
};
use buzon_config::sound::{without_id3v2, NewMailSound};
use buzon_config::state::{
    decode_gallery_folder, encode_gallery_folder, fetch_mode_from_name, fetch_mode_name,
    list_share, MergeRate, StateFile,
};
use buzon_config::tags::{tag_css_class, Tag, TagsFile};
use buzon_config::toolbar::{ReaderToolbar, ToolbarFile, ToolbarItem, ToolbarSide};
use buzon_config::window::{SidebarState, WindowFile};
use buzon_config::FolderKind;

fn testdata(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../src/config/testdata")
        .join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn assert_toml_eq(label: &str, actual: &str, expected: &str) {
    if actual != expected {
        let a_lines: Vec<&str> = actual.lines().collect();
        let e_lines: Vec<&str> = expected.lines().collect();
        for (idx, (a, e)) in a_lines.iter().zip(e_lines.iter()).enumerate() {
            if a != e {
                panic!(
                    "{label}: first diff at line {}\n  actual:   {a:?}\n  expected: {e:?}",
                    idx + 1
                );
            }
        }
        panic!(
            "{label}: length mismatch (actual {} lines vs expected {} lines)",
            a_lines.len(),
            e_lines.len()
        );
    }
}

#[test]
fn golden_privacy_default_and_empty_match_byte_for_byte() {
    let def_toml = toml::to_string_pretty(&PrivacyFile::default()).unwrap();
    assert_toml_eq(
        "privacy-default.toml",
        &def_toml,
        &testdata("privacy-default.toml"),
    );

    let empty: PrivacyFile = toml::from_str("").unwrap();
    let empty_toml = toml::to_string_pretty(&empty).unwrap();
    assert_toml_eq(
        "privacy-empty-file.toml",
        &empty_toml,
        &testdata("privacy-empty-file.toml"),
    );

    let def_val: toml::Value = toml::from_str(&def_toml).unwrap();
    let empty_val: toml::Value = toml::from_str(&empty_toml).unwrap();
    let mut diffs = Vec::new();
    if let (Some(dt), Some(et)) = (def_val.as_table(), empty_val.as_table()) {
        for (k, dv) in dt {
            if et.get(k) != Some(dv) {
                diffs.push(k.as_str());
            }
        }
    }
    diffs.sort_unstable();
    let expected_diff_file = testdata("privacy-default-vs-empty.txt");
    for key in &diffs {
        assert!(
            expected_diff_file.contains(key),
            "unexpected default-vs-empty diff key: {key}"
        );
    }
    assert_eq!(
        diffs.len(),
        9,
        "expected exactly 9 diff keys, got {diffs:?}"
    );
}

#[test]
fn golden_sidebar_window_state_toolbar_focus_sound_match_byte_for_byte() {
    assert_toml_eq(
        "sidebar-default.toml",
        &toml::to_string_pretty(&SidebarState::default()).unwrap(),
        &testdata("sidebar-default.toml"),
    );
    let empty_sidebar: SidebarState = toml::from_str("").unwrap();
    assert_toml_eq(
        "sidebar-empty-file.toml",
        &toml::to_string_pretty(&empty_sidebar).unwrap(),
        &testdata("sidebar-empty-file.toml"),
    );
    let sample_sidebar: SidebarState = toml::from_str(&testdata("sidebar.toml")).unwrap();
    assert_toml_eq(
        "sidebar.toml round-trip",
        &toml::to_string_pretty(&sample_sidebar).unwrap(),
        &testdata("sidebar.toml"),
    );

    assert_toml_eq(
        "window-default.toml",
        &toml::to_string_pretty(&WindowFile::default()).unwrap(),
        &testdata("window-default.toml"),
    );
    let sample_window: WindowFile = toml::from_str(&testdata("window.toml")).unwrap();
    assert_toml_eq(
        "window.toml round-trip",
        &toml::to_string_pretty(&sample_window).unwrap(),
        &testdata("window.toml"),
    );

    assert_toml_eq(
        "state-default.toml",
        &toml::to_string_pretty(&StateFile::default()).unwrap(),
        &testdata("state-default.toml"),
    );
    let empty_state: StateFile = toml::from_str("").unwrap();
    assert_toml_eq(
        "state-empty-file.toml",
        &toml::to_string_pretty(&empty_state).unwrap(),
        &testdata("state-empty-file.toml"),
    );
    let sample_state: StateFile = toml::from_str(&testdata("state.toml")).unwrap();
    assert_toml_eq(
        "state.toml round-trip",
        &toml::to_string_pretty(&sample_state).unwrap(),
        &testdata("state.toml"),
    );

    assert_toml_eq(
        "toolbar-default.toml",
        &toml::to_string_pretty(&ToolbarFile::of(&ReaderToolbar::default())).unwrap(),
        &testdata("toolbar-default.toml"),
    );

    assert_toml_eq(
        "focus-default.toml",
        &toml::to_string_pretty(&FocusMode::default()).unwrap(),
        &testdata("focus-default.toml"),
    );

    let sound: NewMailSound = toml::from_str(&testdata("sound.toml")).unwrap();
    assert_toml_eq(
        "sound.toml round-trip",
        &toml::to_string_pretty(&sound).unwrap(),
        &testdata("sound.toml"),
    );
}

#[test]
fn golden_accounts_filters_smart_tags_remembered_bundle_roundtrip_byte_for_byte() {
    let accts: ConfigFile = toml::from_str(&testdata("accounts.toml")).unwrap();
    assert_toml_eq(
        "accounts.toml round-trip",
        &toml::to_string_pretty(&accts).unwrap(),
        &testdata("accounts.toml"),
    );

    let filters: FiltersFile = toml::from_str(&testdata("filters.toml")).unwrap();
    assert_toml_eq(
        "filters.toml round-trip",
        &toml::to_string_pretty(&filters).unwrap(),
        &testdata("filters.toml"),
    );

    let smart: SmartFoldersFile = toml::from_str(&testdata("smart_folders.toml")).unwrap();
    assert_toml_eq(
        "smart_folders.toml round-trip",
        &toml::to_string_pretty(&smart).unwrap(),
        &testdata("smart_folders.toml"),
    );

    let tags: TagsFile = toml::from_str(&testdata("tags.toml")).unwrap();
    assert_toml_eq(
        "tags.toml round-trip",
        &toml::to_string_pretty(&tags).unwrap(),
        &testdata("tags.toml"),
    );

    let unsub: UnsubscribedFile = toml::from_str(&testdata("unsubscribed.toml")).unwrap();
    assert_toml_eq(
        "unsubscribed.toml round-trip",
        &toml::to_string_pretty(&unsub).unwrap(),
        &testdata("unsubscribed.toml"),
    );

    let invites: InviteAnswerFile = toml::from_str(&testdata("invites.toml")).unwrap();
    assert_toml_eq(
        "invites.toml round-trip",
        &toml::to_string_pretty(&invites).unwrap(),
        &testdata("invites.toml"),
    );

    let receipts: ReceiptAnswerFile = toml::from_str(&testdata("receipts.toml")).unwrap();
    assert_toml_eq(
        "receipts.toml round-trip",
        &toml::to_string_pretty(&receipts).unwrap(),
        &testdata("receipts.toml"),
    );

    let read_by: ReadByFile = toml::from_str(&testdata("read_by.toml")).unwrap();
    assert_toml_eq(
        "read_by.toml round-trip",
        &toml::to_string_pretty(&read_by).unwrap(),
        &testdata("read_by.toml"),
    );

    let bundle: SettingsBundle = toml::from_str(&testdata("bundle.toml")).unwrap();
    assert_toml_eq(
        "bundle.toml round-trip",
        &toml::to_string_pretty(&bundle).unwrap(),
        &testdata("bundle.toml"),
    );
}

#[test]
fn behavioral_rules_for_filters_smart_folders_tags_focus_toolbar_and_assistant() {
    // Filters: reply-to fallback, recipients tokenization, contact guards, body hits, draft prefixes.
    let draft = FilterRule::draft_from_message("me@x", " Alice@x ", "Re: Fwd: Fw: Invoice #9 ");
    assert_eq!(draft.value, "Alice@x");
    assert_eq!(draft.more.len(), 1);
    assert_eq!(draft.more[0].value, "Invoice #9");

    let contacts: HashSet<String> = ["ada@example.org".to_owned()].into_iter().collect();
    let in_c = FilterCondition {
        field: FilterField::FromInContacts,
        matcher: FilterMatch::Contains,
        value: String::new(),
    };
    let input_none = FilterInput {
        from_addr: "ada@example.org",
        ..Default::default()
    };
    assert!(!in_c.matches(&input_none));
    let input_some = FilterInput {
        from_addr: "ADA@example.org",
        recipients: "Ann <ann@shop.example>, bob@shop.example",
        body: "plain text",
        body_hits: &["needle".to_owned()],
        contacts: Some(&contacts),
        ..Default::default()
    };
    assert!(in_c.matches(&input_some));
    let recip_eq = FilterCondition {
        field: FilterField::Recipients,
        matcher: FilterMatch::Equals,
        value: "ann@shop.example".to_owned(),
    };
    assert!(recip_eq.matches(&input_some));
    let body_cond = FilterCondition {
        field: FilterField::Body,
        matcher: FilterMatch::Equals,
        value: "other, Needle".to_owned(),
    };
    assert!(body_cond.matches(&input_some));
    assert_eq!(
        parse_forward_addresses("A@x.org, b@y.org, a@x.org").unwrap(),
        vec!["a@x.org", "b@y.org"]
    );
    assert!(parse_forward_addresses("not an email").is_err());
    assert_eq!(
        forward_start(
            Some((100, &["b@x".into(), "a@x".into()])),
            &["A@x".into(), "B@x".into()],
            999
        ),
        100
    );
    assert_eq!(
        forward_key("Me@X", "MID", &["b@x".into(), "a@x".into()]),
        "me@x|MID|a@x,b@x"
    );
    assert_eq!(
        filter_body_needles_for(
            &[FilterRule {
                field: FilterField::Body,
                value: "Beta, alpha, alpha".into(),
                ..draft
            }],
            "ME@X"
        ),
        vec!["alpha", "beta"]
    );

    // Smart folders: prefilter, tag matching, random id length.
    let sf = SmartFolder {
        id: new_smart_folder_id(),
        name: "Focus".into(),
        account_email: String::new(),
        folder: None,
        any: false,
        conditions: vec![
            SmartCondition {
                field: SmartField::Starred,
                matcher: FilterMatch::Contains,
                value: String::new(),
            },
            SmartCondition {
                field: SmartField::Tagged,
                matcher: FilterMatch::Contains,
                value: String::new(),
            },
        ],
    };
    assert_eq!(sf.id.len(), 12);
    assert_eq!(
        sf.prefilter(),
        SmartPrefilter {
            starred: Some(true),
            unread: None,
            attachment: None,
        }
    );
    assert!(sf.matches(&SmartInput {
        text: FilterInput::default(),
        starred: true,
        unread: false,
        attachment: false,
        keywords: &["Work".into()],
        tags: &["work".into()],
    }));
    assert!(!sf.matches(&SmartInput {
        text: FilterInput::default(),
        starred: true,
        unread: false,
        attachment: false,
        keywords: &["$Forwarded".into()],
        tags: &["work".into()],
    }));

    // Tags, Focus, Toolbar migration, Assistant, Misc helpers.
    assert_eq!(Tag::keyword_for("  To Do (1) "), "To_Do_1");
    assert_eq!(tag_css_class("$label1"), "tag-_24label1");
    assert_eq!(Tag::name_for_keyword("$label2"), "Work");
    assert_eq!(Tag::name_for_keyword("project_alpha"), "Project Alpha");

    let empty_focus: FocusMode = toml::from_str("").unwrap();
    assert_eq!(empty_focus.layout, ListLayout::Cards);
    assert!(!empty_focus.hide_subject);
    assert_eq!(empty_focus.preview_line_count(), 0);
    let mut f = FocusMode::default();
    f.set(FocusPart::Enabled, true);
    assert!(f.active(FocusPart::HideSubject));

    let legacy_tb = ToolbarFile {
        left: vec![
            "reply".into(),
            "reply_all".into(),
            "forward".into(),
            "star".into(),
            "archive".into(),
            "delete".into(),
        ],
        right: vec!["spam".into(), "print".into()],
        known: Vec::new(),
        revision: 0,
    };
    let migrated = legacy_tb.layout();
    assert_eq!(migrated.side(ToolbarItem::Spam), Some(ToolbarSide::Left));
    assert_eq!(migrated.side(ToolbarItem::Snooze), Some(ToolbarSide::Right));

    let grant = AccountGrant {
        on: true,
        full: true,
        ..Default::default()
    };
    assert!(grant.allows(AssistantCap::Trash));
    assert!(!grant.allows(AssistantCap::OpenDrafts));
    assert!(grant.folder_allowed_kind("INBOX", FolderKind::Inbox));
    assert!(!grant.folder_allowed_kind("Junk", FolderKind::Junk));

    // Accounts & bundle secrets.
    assert_eq!(
        split_identity("\"Doe, Jane\" <jane@x.org>"),
        ("Doe, Jane".into(), "jane@x.org".into())
    );
    assert_eq!(
        sender_identity("jane@x.org", "Doe, Jane"),
        "\"Doe, Jane\" <jane@x.org>"
    );
    let mut acct = blank_account();
    acct.email = "ada@x.org".into();
    acct.oauth_settings = Some(buzon_config::accounts::OAuthSettings {
        auth_url: "https://a".into(),
        token_url: "https://t".into(),
        client_id: "cid".into(),
        client_secret: "shh".into(),
        scopes: "mail".into(),
        redirect_uri: String::new(),
    });
    let local = vec![acct.clone()];
    let mut exported = local.clone();
    strip_client_secrets(&mut exported);
    assert!(exported[0]
        .oauth_settings
        .as_ref()
        .unwrap()
        .client_secret
        .is_empty());
    keep_client_secrets(&mut exported, &local);
    assert_eq!(
        exported[0].oauth_settings.as_ref().unwrap().client_secret,
        "shh"
    );

    // Look, Prefs, Sound, State, Privacy helpers.
    assert_eq!(
        toml::from_str::<PrivacyFile>("reading_pane = false")
            .unwrap()
            .reading_pane,
        ReadingPane::Off
    );
    assert_eq!(
        ListColumn::from_keys(&["sender".into(), "date".into()]),
        vec![ListColumn::Sender, ListColumn::Subject, ListColumn::Date]
    );
    let widths = list_column_widths_from(&[("date".into(), 9999)].into_iter().collect());
    assert_eq!(widths[&ListColumn::Date], 800);
    assert_eq!(
        NotificationButtons::from_list(&[
            "spam".into(),
            "forward".into(),
            "reply".into(),
            "delete".into()
        ])
        .count(),
        3
    );
    assert!(NotificationButtons::default().get(NotificationButton::Archive));
    assert_eq!(
        OfflineMail::Week.since(1_000_000),
        Some(1_000_000 - 7 * 86_400)
    );
    assert!(UnifiedKinds::default().has_kind(FolderKind::Starred));
    assert!(!UnifiedChips::default().has_kind(FolderKind::Sent));
    assert_eq!(
        without_id3v2(b"ID3\x03\x00\x00\x00\x00\x00\x02abOggS"),
        b"OggS"
    );
    assert_eq!(
        fetch_mode_from_name(fetch_mode_name(false, true)),
        (false, true)
    );
    assert_eq!(
        decode_gallery_folder(&encode_gallery_folder(2, "Work/2026", true)),
        Some((2, "Work/2026".into(), true))
    );
    assert_eq!(list_share(f64::NAN), 0.0);
    assert_eq!(list_share(0.5), 0.5);
    assert!(MergeRate {
        on: true,
        count: 60,
        per_hour: false
    }
    .interval()
    .is_some());

    let mut priv_file: PrivacyFile = toml::from_str("").unwrap();
    assert!(apply_new_defaults(&mut priv_file));
    assert_eq!(priv_file.contacts_placement, SectionPlacement::Footer);
}

#[test]
fn every_protocol_is_read_back_as_itself() {
    for (name, protocol) in [
        ("imap", Protocol::Imap),
        ("pop3", Protocol::Pop3),
        ("graph", Protocol::Graph),
        ("jmap", Protocol::Jmap),
        ("local", Protocol::Local),
        ("ews", Protocol::Imap),
    ] {
        let text = format!(
            "[[accounts]]\nname = \"\"\nemail = \"a@x\"\nimap_host = \"\"\nusername = \"\"\nprotocol = \"{name}\"\n"
        );
        let read: ConfigFile = toml::from_str(&text).expect("parses");
        assert_eq!(read.accounts[0].protocol, protocol, "{name}");
    }
}
