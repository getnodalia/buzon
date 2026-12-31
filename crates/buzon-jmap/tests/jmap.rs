// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use buzon_cache::Cache;
use buzon_config::accounts::blank_account;
use buzon_jmap::{
    crlf_line_endings, fill_template, jmap_auth, jmap_backfill_step_with, jmap_base_url, jmap_call,
    jmap_connect_with, jmap_err, jmap_index_plan, jmap_list_folders, jmap_message,
    jmap_storage_quota, jmap_submit, jmap_sync_folder, origin_of, parse_sse_stream, pick_identity,
    role_kind, text_filter, JmapBackfill, JmapBackfillPhase, JmapBackfillUpdate, JmapSession,
    JmapState, CAP_CORE, CAP_MAIL, JMAP_UNSTEADY, SUBMISSION_REFUSED,
};
use buzon_mail_io::ids::hash_uid;
use buzon_models::{FolderKind, Importance, MailboxQuota, Message, ENCRYPTED_PREVIEW};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
struct RecordedReq {
    #[allow(dead_code)]
    method: String,
    target: String,
    auth: Option<String>,
    body: String,
}

fn spawn_http_server<F>(handler: F) -> (String, Arc<Mutex<Vec<RecordedReq>>>)
where
    F: Fn(&RecordedReq, usize) -> (u16, Vec<(String, String)>, String) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let log_bg = Arc::clone(&log);
    let handler = Arc::new(handler);

    std::thread::spawn(move || {
        let mut count = 0usize;
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            if reader.read_line(&mut first).unwrap_or(0) == 0 {
                continue;
            }
            let parts: Vec<&str> = first.split_whitespace().collect();
            let method = parts.first().copied().unwrap_or("").to_string();
            let target = parts.get(1).copied().unwrap_or("").to_string();
            let mut content_len = 0usize;
            let mut auth = None;
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" || h == "\n" {
                    break;
                }
                if let Some((k, v)) = h.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        content_len = v.trim().parse().unwrap_or(0);
                    } else if k.trim().eq_ignore_ascii_case("authorization") {
                        auth = Some(v.trim().to_string());
                    }
                }
            }
            let mut body_bytes = vec![0u8; content_len];
            if content_len > 0 {
                let _ = reader.read_exact(&mut body_bytes);
            }
            let req = RecordedReq {
                method,
                target,
                auth,
                body: String::from_utf8_lossy(&body_bytes).into_owned(),
            };
            let idx = count;
            count += 1;
            log_bg.lock().unwrap().push(req.clone());
            let (status, headers, resp_body) = handler(&req, idx);
            let reason = match status {
                200 => "OK",
                307 => "Temporary Redirect",
                400 => "Bad Request",
                401 => "Unauthorized",
                404 => "Not Found",
                502 => "Bad Gateway",
                _ => "Status",
            };
            let mut out = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
                resp_body.len()
            );
            for (k, v) in headers {
                out.push_str(&format!("{k}: {v}\r\n"));
            }
            out.push_str("\r\n");
            out.push_str(&resp_body);
            let mut writer = stream;
            let _ = writer.write_all(out.as_bytes());
        }
    });

    (format!("http://127.0.0.1:{}", addr.port()), log)
}

fn session_doc(api_url: &str, download_url: &str, upload_url: &str) -> Value {
    json!({
        "capabilities": {
            "urn:ietf:params:jmap:core": {},
            "urn:ietf:params:jmap:mail": {},
            "urn:ietf:params:jmap:submission": {},
            "urn:ietf:params:jmap:quota": {}
        },
        "accounts": {
            "a1": {
                "accountCapabilities": {
                    "urn:ietf:params:jmap:mail": {
                        "mayCreateTopLevelMailbox": true,
                        "maxMailboxDepth": 2
                    }
                }
            }
        },
        "primaryAccounts": {
            "urn:ietf:params:jmap:mail": "a1"
        },
        "apiUrl": api_url,
        "downloadUrl": download_url,
        "uploadUrl": upload_url,
        "eventSourceUrl": "/jmap/events?types={types}&closeafter={closeafter}&ping={ping}"
    })
}

fn email_obj(id: &str, received_at: &str) -> Value {
    json!({
        "id": id,
        "blobId": format!("B_{id}"),
        "keywords": { "$seen": true, "$flagged": true, "$answered": true, "Work": true, "Off": false },
        "hasAttachment": true,
        "receivedAt": received_at,
        "subject": format!("Sub {id}"),
        "from": [{ "name": "Ada", "email": "ada@example.com" }],
        "replyTo": [{ "email": "ADA@example.com" }],
        "to": [{ "email": "bob@example.com" }, { "email": "carol@example.com" }],
        "cc": [],
        "bcc": [],
        "messageId": ["<Msg1@Example.com>"],
        "inReplyTo": ["<Parent@Example.com>"],
        "references": ["<Parent@Example.com>", "<Root@Example.com>"],
        "preview": "Hello\n   world",
        "header:Importance:asText": "high"
    })
}

fn make_cached_msg(id: &str, ts: i64) -> Message {
    let uid = hash_uid(id);
    Message {
        id: uid,
        uid,
        account_id: 1,
        folder_id: 1,
        subject: format!("Cached {id}"),
        timestamp: ts,
        ..Message::blank()
    }
}

#[test]
fn pure_unit_helpers_roles_auth_urls_templates_crlf_quota_identities_and_messages() {
    // Roles
    assert_eq!(role_kind("inbox"), FolderKind::Inbox);
    assert_eq!(role_kind("sent"), FolderKind::Sent);
    assert_eq!(role_kind("drafts"), FolderKind::Drafts);
    assert_eq!(role_kind("trash"), FolderKind::Trash);
    assert_eq!(role_kind("junk"), FolderKind::Junk);
    assert_eq!(role_kind("archive"), FolderKind::Archive);
    assert_eq!(role_kind("snoozed"), FolderKind::Snoozed);
    assert_eq!(role_kind("flagged"), FolderKind::Custom);
    assert_eq!(role_kind("templates"), FolderKind::Custom);
    assert_eq!(role_kind("Inbox"), FolderKind::Custom);

    // text_filter
    assert_eq!(
        text_filter(&["mario rossi".into(), "4471".into()]),
        json!({
            "operator": "AND",
            "conditions": [{ "text": "mario rossi" }, { "text": "4471" }]
        })
    );

    // crlf_line_endings
    assert!(matches!(crlf_line_endings(b"a\r\nb\r\n"), Cow::Borrowed(_)));
    assert_eq!(
        crlf_line_endings(b"\na\nb\r\nc\n").as_ref(),
        b"\r\na\r\nb\r\nc\r\n"
    );

    // pick_identity
    let ids = vec![
        json!({ "id": "i1", "email": "default@other.example" }),
        json!({ "id": "i2", "email": "*@corp.example" }),
        json!({ "id": "i3", "email": "Ada@Corp.Example" }),
    ];
    assert_eq!(pick_identity(&ids, "ada@corp.example"), Some("i3"));
    assert_eq!(pick_identity(&ids, "bob@CORP.EXAMPLE"), Some("i2"));
    assert_eq!(pick_identity(&ids, "other@elsewhere.example"), Some("i1"));
    assert_eq!(pick_identity(&[], "ada@corp.example"), None);

    // jmap_storage_quota
    let quotas = json!([
        { "resourceType": "count", "scope": "account", "hardLimit": 100, "used": 10 },
        { "resourceType": "octets", "scope": "account", "types": ["Calendar"], "hardLimit": 500, "used": 1 },
        { "resourceType": "octets", "scope": "domain", "types": ["Email"], "hardLimit": 900, "used": 50 },
        { "resourceType": "octets", "scope": "account", "types": ["Email"], "softLimit": 400, "used": 25 }
    ]);
    assert_eq!(
        jmap_storage_quota(&quotas),
        Some(MailboxQuota {
            used: 25,
            limit: 400
        })
    );
    assert_eq!(
        jmap_storage_quota(&json!([{ "resourceType": "octets", "scope": "account", "used": 1 }])),
        None
    );

    // jmap_base_url, origin_of, jmap_auth, fill_template
    let mut acc = blank_account();
    acc.imap_host = "  jmap.example.org ".into();
    acc.imap_port = 443;
    assert_eq!(jmap_base_url(&acc), "https://jmap.example.org");
    acc.imap_port = 0;
    assert_eq!(jmap_base_url(&acc), "https://jmap.example.org");
    acc.imap_port = 8443;
    assert_eq!(jmap_base_url(&acc), "https://jmap.example.org:8443");
    acc.imap_host = "http://127.0.0.1:8080/".into();
    assert_eq!(jmap_base_url(&acc), "http://127.0.0.1:8080");
    assert_eq!(
        origin_of("https://api.fastmail.com/jmap/session"),
        "https://api.fastmail.com"
    );
    assert_eq!(origin_of("/relative/path"), "/relative/path");

    acc.username = "ada".into();
    acc.password = "secret".into();
    acc.jmap_token = false;
    assert!(jmap_auth(&acc).starts_with("Basic "));
    acc.jmap_token = true;
    acc.password = "  fmu1-token\n".into();
    assert_eq!(jmap_auth(&acc), "Bearer fmu1-token");

    assert_eq!(
        fill_template(
            "/dl/{accountId}/{blobId}/{name}?type={type}",
            &[
                ("accountId", "a1"),
                ("blobId", "b9"),
                ("name", "m.eml"),
                ("type", "message%2Frfc822")
            ]
        ),
        "/dl/a1/b9/m.eml?type=message%2Frfc822"
    );

    // jmap_message mapping + PGP preview
    let (m, jid, bid) = jmap_message(&email_obj("M1", "2026-09-21T10:00:00Z"), 1, 2, |_| {
        "lbl".into()
    })
    .unwrap();
    assert_eq!(jid, "M1");
    assert_eq!(bid, "B_M1");
    assert_eq!(m.uid, hash_uid("M1"));
    assert!(!m.unread);
    assert!(m.starred);
    assert!(m.answered);
    assert!(!m.forwarded);
    assert_eq!(m.keywords, vec!["Work"]);
    assert!(m.reply_to.is_empty());
    assert_eq!(m.to, "bob@example.com, carol@example.com");
    assert_eq!(m.message_id, "msg1@example.com");
    assert_eq!(m.references, "parent@example.com root@example.com");
    assert_eq!(m.preview, "Hello world");
    assert_eq!(m.importance, Importance::High);
    assert_eq!(m.timestamp, 1_789_984_800);

    let mut pgp_v = email_obj("M2", "2026-09-21T10:00:00Z");
    pgp_v["preview"] = json!("-----BEGIN PGP MESSAGE-----");
    let (m_pgp, _, _) = jmap_message(&pgp_v, 1, 2, |_| String::new()).unwrap();
    assert_eq!(m_pgp.preview, ENCRYPTED_PREVIEW);

    // jmap_index_plan
    let since = 10_000i64;
    let cached: HashMap<u32, i64> = [
        (hash_uid("GONE"), since - 700),
        (hash_uid("NEW"), since + 10),
        (hash_uid("M1"), since - 2000),
    ]
    .into_iter()
    .collect();
    let ids = vec!["M1".into(), "M2".into(), "M2".into(), "M3".into()];
    let (gone, missing) = jmap_index_plan(&ids, &cached, since, true);
    assert_eq!(gone, vec![hash_uid("GONE")]);
    assert_eq!(missing, vec!["M2".to_string(), "M3".to_string()]);
    let (gone_no_prune, _) = jmap_index_plan(&ids, &cached, since, false);
    assert!(gone_no_prune.is_empty());

    // SSE parser
    let sse = "event: ping\ndata: {}\n\nevent: state\ndata: {\"changed\":{}}\n\nevent: state\ndata: {}\n\n";
    let mut events = 0usize;
    parse_sse_stream(Cursor::new(sse.as_bytes()), || {
        events += 1;
        true
    });
    assert_eq!(events, 2);
}

#[test]
fn jmap_errors_redirects_session_discovery_and_origin_rewriting() {
    let (base, log) = spawn_http_server(|req, _| match req.target.as_str() {
        "/401" => (401, vec![], String::new()),
        "/400-detail" => (
            400,
            vec![],
            r#"{"title":"Bad","detail":"Missing field"}"#.into(),
        ),
        "/400-title" => (400, vec![], r#"{"title":"Bad only"}"#.into()),
        "/502" => (502, vec![], "Bad gateway raw".into()),
        "/jmap/session" => (
            200,
            vec![],
            session_doc(
                "https://internal.local/jmap/api/",
                "https://blobs.example.net/dl/{accountId}/{blobId}/{name}?type={type}",
                "https://internal.local/jmap/upload/{accountId}/",
            )
            .to_string(),
        ),
        "/mail" => (404, vec![], "not found".into()),
        "/mail/.well-known/jmap" => (
            200,
            vec![],
            session_doc("/jmap/api/", "/dl/{accountId}/{blobId}", "/up/{accountId}").to_string(),
        ),
        "/auth401" => (401, vec![], String::new()),
        "/.well-known/jmap" => (
            307,
            vec![("Location".into(), "/redirected-session".into())],
            String::new(),
        ),
        "/redirected-session" => {
            if req.auth.as_deref() != Some("Bearer tok-redir") {
                return (401, vec![], String::new());
            }
            (
                200,
                vec![],
                session_doc("/api", "/dl/{accountId}/{blobId}", "/up/{accountId}").to_string(),
            )
        }
        _ => (404, vec![], String::new()),
    });

    // Error formatting
    let agent = ureq::AgentBuilder::new().build();
    assert!(jmap_err(agent.get(&format!("{base}/401")).call().unwrap_err()).contains("(401)"));
    assert_eq!(
        jmap_err(agent.get(&format!("{base}/400-detail")).call().unwrap_err()),
        "the server returned 400: Missing field"
    );
    assert_eq!(
        jmap_err(agent.get(&format!("{base}/400-title")).call().unwrap_err()),
        "the server returned 400: Bad only"
    );
    assert_eq!(
        jmap_err(agent.get(&format!("{base}/502")).call().unwrap_err()),
        "the server returned 502: Bad gateway raw"
    );

    // Direct session URL + typed-origin rewrite preserving external blob host
    let mut acc = blank_account();
    acc.imap_host = format!("{base}/jmap/session");
    acc.jmap_token = true;
    acc.password = "fmu1-token".into();
    let s = jmap_connect_with(&acc, |_| Ok(String::new())).unwrap();
    assert_eq!(s.account, "a1");
    assert_eq!(s.api_url, format!("{base}/jmap/api/"));
    assert_eq!(s.upload_url, format!("{base}/jmap/upload/{{accountId}}/"));
    assert!(s.download_url.starts_with("https://blobs.example.net/"));

    // Non-session path falls back to /.well-known/jmap
    log.lock().unwrap().clear();
    acc.imap_host = format!("{base}/mail");
    let s2 = jmap_connect_with(&acc, |_| Ok(String::new())).unwrap();
    assert_eq!(s2.api_url, format!("{base}/jmap/api/"));
    let targets: Vec<String> = log
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.target.clone())
        .collect();
    assert_eq!(targets, vec!["/mail", "/mail/.well-known/jmap"]);

    // 401 on direct URL short-circuits without falling back
    log.lock().unwrap().clear();
    acc.imap_host = format!("{base}/auth401");
    assert!(jmap_connect_with(&acc, |_| Ok(String::new()))
        .unwrap_err()
        .contains("(401)"));
    assert_eq!(log.lock().unwrap().len(), 1);

    // 307 redirect preserves Authorization header
    acc.imap_host = base.clone();
    acc.password = "tok-redir".into();
    let s3 = jmap_connect_with(&acc, |_| Ok(String::new())).unwrap();
    assert_eq!(s3.api_url, format!("{base}/api"));
}

#[test]
fn jmap_call_errors_folders_sync_backfill_restarts_and_submit_rollback() {
    let stage = Arc::new(Mutex::new(0usize));
    let stage_bg = Arc::clone(&stage);

    let (base, log) = spawn_http_server(move |req, _| {
        if req.target == "/upload/a1" {
            return (200, vec![], json!({ "blobId": "B_UP" }).to_string());
        }
        let body: Value = serde_json::from_str(&req.body).unwrap_or(Value::Null);
        let calls = body
            .get("methodCalls")
            .and_then(|c| c.as_array())
            .cloned()
            .unwrap_or_default();
        let first_method = calls
            .first()
            .and_then(|c| c.get(0))
            .and_then(|m| m.as_str())
            .unwrap_or("");

        match first_method {
            "Test/error" => (
                200,
                vec![],
                json!({
                    "methodResponses": [
                        ["Test/error", {}, "0"],
                        ["error", { "type": "invalidArguments", "description": "bad filter" }, "1"]
                    ]
                })
                .to_string(),
            ),
            "Mailbox/get" => (
                200,
                vec![],
                json!({
                    "methodResponses": [[
                        "Mailbox/get",
                        {
                            "list": [
                                { "id": "MB_IN", "name": "Inbox", "role": "inbox", "totalEmails": 10, "unreadEmails": 3 },
                                { "id": "MB_DR", "name": "Drafts", "role": "drafts", "totalEmails": 7, "unreadEmails": 1 },
                                { "id": "MB_PAR", "name": "A/B", "totalEmails": 1, "unreadEmails": 0, "myRights": { "mayCreateChild": true } },
                                { "id": "MB_CHD", "name": "Sub", "parentId": "MB_PAR", "totalEmails": 1, "unreadEmails": 0, "myRights": { "mayCreateChild": false } }
                            ]
                        },
                        "0"
                    ]]
                })
                .to_string(),
            ),
            "Email/query" if calls.len() == 2 => (
                200,
                vec![],
                json!({
                    "methodResponses": [
                        ["Email/query", { "ids": ["N1", "N2"], "total": 400 }, "0"],
                        ["Email/get", { "list": [
                            email_obj("N1", "2026-02-02T00:00:00Z"),
                            email_obj("N2", "2026-02-01T00:00:00Z")
                        ] }, "1"]
                    ]
                })
                .to_string(),
            ),
            "Email/query" => {
                let mut st = stage_bg.lock().unwrap();
                *st += 1;
                let s = *st;
                // s=1: pos 0 q1, s=2: pos 2 q2 (triggers restart!), s=3: pos 0 q2, s=4: pos 2 q2 (done!)
                let resp = match s {
                    1 => json!({ "ids": ["M1", "M2"], "queryState": "q1", "total": 4 }),
                    2 => json!({ "ids": ["M3", "M4"], "queryState": "q2", "total": 4 }),
                    3 => json!({ "ids": ["M1", "M2"], "queryState": "q2", "total": 4 }),
                    _ => json!({ "ids": ["M3", "M4"], "queryState": "q2", "total": 4 }),
                };
                (
                    200,
                    vec![],
                    json!({ "methodResponses": [["Email/query", resp, "0"]] }).to_string(),
                )
            }
            "Email/get" => (
                200,
                vec![],
                json!({
                    "methodResponses": [[
                        "Email/get",
                        { "list": [
                            email_obj("M2", "2026-02-02T00:00:00Z"),
                            email_obj("M3", "2026-02-01T00:00:00Z"),
                            email_obj("M4", "2026-01-31T00:00:00Z")
                        ] },
                        "0"
                    ]]
                })
                .to_string(),
            ),
            "Identity/get" => (
                200,
                vec![],
                json!({
                    "methodResponses": [[
                        "Identity/get",
                        { "list": [{ "id": "ID1", "email": "ada@example.com" }] },
                        "0"
                    ]]
                })
                .to_string(),
            ),
            "Email/import" => (
                200,
                vec![],
                json!({
                    "methodResponses": [[
                        "Email/import",
                        { "created": { "m": { "id": "IMP1" } } },
                        "0"
                    ]]
                })
                .to_string(),
            ),
            "EmailSubmission/set" => (
                200,
                vec![],
                json!({
                    "methodResponses": [[
                        "EmailSubmission/set",
                        { "notCreated": { "s": { "type": "forbiddenFrom", "description": "bad sender" } } },
                        "0"
                    ]]
                })
                .to_string(),
            ),
            "Email/set" => (
                200,
                vec![],
                json!({ "methodResponses": [["Email/set", { "destroyed": ["IMP1"] }, "0"]] })
                    .to_string(),
            ),
            _ => (404, vec![], String::new()),
        }
    });

    let session = JmapSession {
        api_url: format!("{base}/api"),
        download_url: format!("{base}/dl/{{accountId}}/{{blobId}}"),
        upload_url: format!("{base}/upload/{{accountId}}"),
        event_source_url: None,
        account: "a1".into(),
        auth: "Bearer tok".into(),
        quota: false,
        top_level: true,
        max_depth: Some(2),
    };

    // Method-level error names the call by positional tag
    let err = jmap_call(
        &session,
        &[CAP_CORE, CAP_MAIL],
        vec![("Test/error", json!({})), ("Email/query", json!({}))],
    )
    .unwrap_err();
    assert_eq!(err, "Email/query: invalidArguments (bad filter)");

    // Mailbox listing with slash stand-in, childless, Drafts chip count
    let folders = jmap_list_folders(&session, 1, &BTreeMap::new()).unwrap();
    let drafts = folders
        .iter()
        .find(|f| f.folder.kind == FolderKind::Drafts)
        .unwrap();
    assert_eq!(drafts.folder.unread, 7);
    let sub = folders
        .iter()
        .find(|f| f.folder.path == "A\u{2215}B/Sub")
        .unwrap();
    assert!(sub.folder.childless);

    // Folder sync over cache (merges, preserves OLD, deletes DEL, returns complete=false)
    let cache = Cache::in_memory().unwrap();
    cache.upsert_messages(
        1,
        "Inbox",
        &[
            make_cached_msg("OLD", 1_000),
            make_cached_msg("DEL", 1_900_000_000),
        ],
    );
    let mut state = JmapState::new(BTreeMap::new(), Vec::new());
    state.folders.insert("Inbox".into(), (1, "MB_IN".into()));
    let (merged, complete) = jmap_sync_folder(
        &session,
        1,
        1,
        "Inbox",
        Some(&cache),
        &mut state,
        10_000,
        |_| String::new(),
    )
    .unwrap();
    assert!(!complete);
    assert!(merged.iter().any(|m| m.uid == hash_uid("OLD")));
    assert!(!merged.iter().any(|m| m.uid == hash_uid("DEL")));

    // Backfill restarts when queryState changes, then fetches missing & prunes GONE
    let bf_cache = Cache::in_memory().unwrap();
    let since = 10_000i64;
    bf_cache.upsert_messages(
        1,
        "Inbox",
        &[
            make_cached_msg("M1", 1_000),
            make_cached_msg("GONE", since - 700),
            make_cached_msg("NEW", since + 10),
        ],
    );
    state.backfill.clear();
    state
        .backfill
        .push_back(JmapBackfill::new("Inbox".into(), false, since));

    let mut kinds = Vec::new();
    for _ in 0..5 {
        for upd in jmap_backfill_step_with(
            &session,
            1,
            Some(&bf_cache),
            &mut state,
            || since,
            |_| String::new(),
        ) {
            match upd {
                JmapBackfillUpdate::Messages { .. } => kinds.push("messages"),
                JmapBackfillUpdate::MessagesAppend { .. } => kinds.push("append"),
                JmapBackfillUpdate::BackfillDone { .. } => kinds.push("done"),
            }
        }
    }
    assert_eq!(kinds, vec!["messages", "append", "done"]);
    assert!(bf_cache
        .load_messages(1, "Inbox", 1)
        .iter()
        .any(|m| m.uid == hash_uid("M4")));
    assert!(!bf_cache
        .load_messages(1, "Inbox", 1)
        .iter()
        .any(|m| m.uid == hash_uid("GONE")));
    assert!(bf_cache
        .load_messages(1, "Inbox", 1)
        .iter()
        .any(|m| m.uid == hash_uid("NEW")));

    // Verify JMAP_UNSTEADY constant exists and matches sentinel contract
    let unsteady = JmapBackfillPhase::Listing {
        ids: Vec::new(),
        query_state: None,
        since: 0,
        restarts: JMAP_UNSTEADY,
    };
    assert!(matches!(
        unsteady,
        JmapBackfillPhase::Listing {
            restarts: JMAP_UNSTEADY,
            ..
        }
    ));

    // jmap_submit rolls back imported email via Email/set destroy on submission refusal
    log.lock().unwrap().clear();
    let sub_err = jmap_submit(
        &session,
        b"From: ada@example.com\r\n\r\nhi",
        "ada@example.com",
        &["bob@example.com".into()],
        "MB_SENT",
    )
    .unwrap_err();
    assert!(sub_err.starts_with(SUBMISSION_REFUSED));
    assert!(log
        .lock()
        .unwrap()
        .iter()
        .any(|r| r.body.contains("Email/set") && r.body.contains("IMP1")));
}
