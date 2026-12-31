// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use buzon_config::accounts::{blank_account, Protocol};
use buzon_contacts::carddav::{self, Account, Status, StatusStrings};
use buzon_contacts::contact_sources::{
    book_used, group_of, parse_switches, serialize_switches, SwitchFile, EDS_LOCAL_ID,
};
use buzon_contacts::directory::{
    connect_error, parse_server, search_sexp, suggestions_from_vcard, Directory, ErrorStrings,
    Security,
};
use buzon_contacts::graph_directory::{
    self, merge, parse_people, parse_users, people_url, quoted, status_failure, usable, users_url,
    Endpoint, Failure, GraphDirectoryState, KEEP,
};
use buzon_contacts::names::{
    contact_name, contact_names_generation, set_contact_names, shown_name, shown_name_or_addr,
};

fn golden_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../src/contacts")
        .join(rel)
}

#[test]
fn carddav_source_key_files_match_goldens() {
    let mut a = Account::empty();
    a.url = "dav.example.org".into();
    a.user = " ann ".into();
    let parsed = carddav::parse_url(&a.url).unwrap();
    assert_eq!(parsed.url, "https://dav.example.org");
    assert_eq!(parsed.host, "dav.example.org");
    assert_eq!(parsed.port, 443);
    assert!(parsed.tls);

    let new_ini = a.to_source(&parsed);
    let expected_new =
        std::fs::read_to_string(golden_path("carddav/testdata/source-new.ini")).unwrap();
    assert_eq!(new_ini, expected_new);

    a.data = "[Data Source]\nDisplayName=Old\nEnabled=true\nParent=\n\n[Collection]\nBackendName=webdav\nCalendarEnabled=true\nX-Kept=1\n".into();
    a.name = "Work".into();
    a.enabled = false;
    let rewritten = a.to_source(&carddav::parse_url("http://127.0.0.1:5232/dav/").unwrap());
    let expected_rewritten =
        std::fs::read_to_string(golden_path("carddav/testdata/source-rewritten.ini")).unwrap();
    assert_eq!(rewritten, expected_rewritten);
}

#[test]
fn carddav_from_source_filters_goa_and_non_webdav() {
    let webdav = "[Data Source]\nDisplayName=Work\nEnabled=true\n\n[Collection]\nBackendName=webdav\nContactsUrl=https://dav.example.org\nIdentity=ann\n";
    let acc = Account::from_source("u1", "/p", webdav, vec!["b1".into()]).unwrap();
    assert_eq!(acc.title(), "Work");
    assert_eq!(acc.user, "ann");

    let goa = format!("{webdav}\n[GNOME Online Accounts]\nAccountId=goa1\n");
    assert!(Account::from_source("u2", "/p", &goa, vec![]).is_none());

    let google = "[Collection]\nBackendName=google\n";
    assert!(Account::from_source("u3", "/p", google, vec![]).is_none());

    assert_eq!(
        carddav::classify_status("rejected", "", "", true, false, StatusStrings::default()),
        Status::Rejected
    );
    assert_eq!(
        carddav::classify_status("required", "", "", false, false, StatusStrings::default()),
        Status::NeedsPassword
    );
    assert_eq!(
        carddav::classify_status("required", "", "", true, false, StatusStrings::default()),
        Status::Connecting
    );
}

#[test]
fn directory_source_key_files_match_goldens() {
    let mut d = Directory::empty();
    d.host = "ldap.example.org".into();
    d.base_dn = "dc=example,dc=org".into();
    let new_ini = d.to_source();
    let expected_new =
        std::fs::read_to_string(golden_path("directory/testdata/source-new.ini")).unwrap();
    assert_eq!(new_ini, expected_new);

    let input = "[Data Source]\nDisplayName=Work\nEnabled=true\nParent=ldap-stub\n\n[Address Book]\nBackendName=ldap\n\n[Authentication]\nHost=ldap.example.org\nPort=636\nUser=cn=me,dc=example,dc=org\nMethod=ldap/simple-binddn\n\n[LDAP Backend]\nRootDn=dc=example,dc=org\nScope=onelevel\nFilter=(ou=staff)\n\n[Security]\nMethod=ldaps\n";
    let mut existing = Directory::from_source("abc", "/p", input).unwrap();
    assert!(!existing.subtree);
    assert_eq!(existing.security, Security::Ldaps);
    existing.subtree = true;
    existing.enabled = false;
    let rewritten = existing.to_source();
    let expected_rewritten =
        std::fs::read_to_string(golden_path("directory/testdata/source-rewritten.ini")).unwrap();
    assert_eq!(rewritten, expected_rewritten);
}

#[test]
fn directory_parsing_legacy_migration_sexp_and_errors() {
    assert_eq!(
        parse_server("ldaps://dir.example:636/dc=x"),
        ("dir.example".into(), Some(Security::Ldaps), Some(636))
    );
    assert_eq!(
        parse_server("LDAP://dir.example"),
        ("dir.example".into(), None, None)
    );
    assert_eq!(parse_server("[::1]:636"), ("::1".into(), None, Some(636)));
    assert_eq!(parse_server("::1"), ("::1".into(), None, None));
    assert_eq!(
        parse_server("dir.example:3890"),
        ("dir.example".into(), None, Some(3890))
    );

    // Legacy SecurityMethod migration
    let legacy = "[Data Source]\nDisplayName=Old\n\n[Address Book]\nBackendName=ldap\n\n[Authentication]\nHost=ldap.example\nPort=636\nMethod=none\n\n[LDAP Backend]\nRootDn=dc=x\nSecurityMethod=ldaps\n";
    let dir = Directory::from_source("id", "/p", legacy).unwrap();
    assert_eq!(dir.security, Security::Ldaps);
    assert!(dir.wants_security_moved());
    let migrated = dir.to_source();
    assert!(!migrated.contains("SecurityMethod"));
    assert!(migrated.contains("[Security]\nMethod=ldaps\n"));

    // S-expr quoting
    let q = search_sexp(r#"a"b\c"#);
    assert!(q.contains(r#""a\"b\\c""#));

    // Suggestions per email
    let vcard =
        "BEGIN:VCARD\r\nFN:Ada\r\nEMAIL:ada@one.example\r\nEMAIL:ada@two.example\r\nEND:VCARD\r\n";
    let found = suggestions_from_vcard(vcard);
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|s| s.from_directory && s.from_contacts));

    // Recorded reason beats fallback error
    let msg = connect_error(
        &dir,
        "rejected",
        "",
        "Not connected",
        ErrorStrings::default(),
    );
    assert!(msg.contains("did not accept the password"));
}

#[test]
fn contacts_toml_format_and_book_grouping() {
    let mut names = BTreeMap::new();
    names.insert("book-1".into(), "Family".into());
    let file = SwitchFile {
        off: vec!["goa1".into(), "eds-local".into()],
        names,
    };
    let rendered = serialize_switches(&file).unwrap();
    assert_eq!(
        rendered,
        "off = [\n    \"eds-local\",\n    \"goa1\",\n]\n\n[names]\nbook-1 = \"Family\"\n"
    );
    assert_eq!(parse_switches(""), SwitchFile::default());

    let mut sources = HashMap::new();
    sources.insert("goa1".into(), "[Collection]\nBackendName=google\n".into());
    sources.insert(
        "book1".into(),
        "[Data Source]\nParent=goa1\n\n[Address Book]\nBackendName=google\n".into(),
    );
    sources.insert("sys".into(), "[Address Book]\nBackendName=local\n".into());
    assert_eq!(group_of("book1", &sources), "goa1");
    assert_eq!(group_of("sys", &sources), EDS_LOCAL_ID);

    let off: HashSet<String> = ["goa1".to_string()].into_iter().collect();
    assert!(!book_used("book1", &sources, &off));
    assert!(book_used("sys", &sources, &off));
}

#[test]
fn graph_directory_escaping_parsing_caching_and_eligibility() {
    assert_eq!(quoted(r#"a"b\c"#), r#""a\"b\\c""#);
    assert!(people_url("ada").contains("/me/people?$search="));
    assert!(users_url("ada").contains("/users?$search="));

    let people_json = serde_json::json!({
        "value": [{
            "displayName": "Ada",
            "scoredEmailAddresses": [
                {"address": "ada@one.example"},
                {"address": "ada@two.example"},
                {"address": "bad address"}
            ]
        }]
    });
    let (p_sugg, p_count) = parse_people(&people_json);
    assert_eq!(p_count, 1);
    assert_eq!(p_sugg.len(), 2);

    let users_json = serde_json::json!({
        "value": [
            {"displayName": "No Mail", "mail": null},
            {"displayName": "Ada Lovelace", "mail": "ADA@one.example"}
        ]
    });
    let (u_sugg, u_count) = parse_users(&users_json);
    assert_eq!(u_count, 2);
    assert_eq!(u_sugg.len(), 1);

    // Deduplication and name upgrade
    let mut merged = vec![graph_directory::suggestion("", "ada@one.example").unwrap()];
    merge(&mut merged, u_sugg);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].name, "Ada Lovelace");

    // Cache prefix narrowing, isolation, incomplete page, TTL
    let mut st = GraphDirectoryState::new();
    let t0 = Instant::now();
    let ada = graph_directory::suggestion("Ada Lovelace", "ada@one.example").unwrap();
    let bob = graph_directory::suggestion("Bob Smith", "bob@one.example").unwrap();
    st.remember(
        "me@corp.example",
        "ad",
        vec![ada.clone(), bob.clone()],
        true,
        t0,
    );
    let narrowed = st.recall("me@corp.example", "ada", t0).unwrap();
    assert_eq!(narrowed.len(), 1);
    assert_eq!(narrowed[0].email, "ada@one.example");
    assert!(st.recall("other@corp.example", "ada", t0).is_none());
    assert!(st
        .recall("me@corp.example", "ada", t0 + KEEP + Duration::from_secs(1))
        .is_none());

    // Incomplete answer does not serve longer queries
    st.remember("me@corp.example", "inc", vec![ada], false, t0);
    assert!(st.recall("me@corp.example", "inc", t0).is_some());
    assert!(st.recall("me@corp.example", "incomp", t0).is_none());

    // Refused endpoints & 400 personal account classification
    assert_eq!(status_failure(403, ""), Failure::Refused);
    assert_eq!(status_failure(404, ""), Failure::Refused);
    assert_eq!(status_failure(400, "{}"), Failure::Refused);
    assert_eq!(
        status_failure(400, r#"{"error":{"code":"BadRequest"}}"#),
        Failure::Failed
    );
    st.mark_refused("me@corp.example", Endpoint::Users);
    assert!(st.is_refused("me@corp.example", Endpoint::Users));
    assert!(!st.is_refused("me@corp.example", Endpoint::People));

    // Eligibility
    let mut acc = blank_account();
    acc.enabled = true;
    acc.protocol = Protocol::Graph;
    acc.graph_directory = true;
    acc.oauth = true;
    acc.goa_id = None;
    assert!(usable(&acc));
    acc.goa_id = Some("goa1".into());
    assert!(!usable(&acc));
}

#[test]
fn saved_names_replace_only_matching_address_and_track_generation() {
    let mut map = HashMap::new();
    map.insert("ada@x.example".into(), "Ada Lovelace".into());
    let g0 = contact_names_generation();
    assert!(set_contact_names(map.clone()));
    let g1 = contact_names_generation();
    assert_eq!(g1, g0.wrapping_add(1));

    // Idempotent set does not bump generation
    assert!(!set_contact_names(map));
    assert_eq!(contact_names_generation(), g1);

    assert_eq!(
        contact_name("ADA@x.example").as_deref(),
        Some("Ada Lovelace")
    );
    assert_eq!(shown_name("Mail Header", "ada@x.example"), "Ada Lovelace");
    assert_eq!(shown_name("Mail Header", "other@x.example"), "Mail Header");
    assert_eq!(
        shown_name_or_addr("   ", "other@x.example"),
        "other@x.example"
    );
    assert_eq!(contact_name(""), None);

    assert!(set_contact_names(HashMap::new()));
    assert_eq!(contact_names_generation(), g1.wrapping_add(1));
}
