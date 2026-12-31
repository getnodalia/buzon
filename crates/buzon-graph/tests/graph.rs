// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use buzon_cache::Cache;
use buzon_formats::percent::decode as percent_decode;
use buzon_graph::{
    build_agent, file_found, graph_backfill_step_with, graph_delete_attachment, graph_due,
    graph_err, graph_find_by_msgid, graph_id_page, graph_index_plan, graph_list_folders,
    graph_message, graph_move_folder, graph_paged_more, graph_post_mime, graph_preset_color,
    graph_sync_folder, graph_throttle_wait, search_param, BackfillUpdate, GraphBackfill,
    GraphState, GRAPH_BACKFILL_CHUNK,
};
use buzon_mail_io::ids::hash_uid;
use buzon_mail_io::sync::{window_gone, IndexQueue};
use buzon_models::{FolderKind, Importance, Message, ENCRYPTED_PREVIEW};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
struct RecordedReq {
    method: String,
    target: String,
    #[allow(dead_code)]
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
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" || h == "\n" {
                    break;
                }
                if let Some((k, v)) = h.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        content_len = v.trim().parse().unwrap_or(0);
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
                body: String::from_utf8_lossy(&body_bytes).into_owned(),
            };
            let idx = count;
            count += 1;
            log_bg.lock().unwrap().push(req.clone());
            let (status, headers, resp_body) = handler(&req, idx);
            let reason = match status {
                200 => "OK",
                202 => "Accepted",
                400 => "Bad Request",
                403 => "Forbidden",
                404 => "Not Found",
                429 => "Too Many Requests",
                500 => "Internal Server Error",
                503 => "Service Unavailable",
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

fn msg_json(id: &str, ts_iso: &str) -> Value {
    json!({
        "id": id,
        "internetMessageId": format!("<{id}@example.com>"),
        "conversationId": "Conv1",
        "subject": format!("Subject {id}"),
        "bodyPreview": "Hello   world",
        "from": { "emailAddress": { "name": "Ada", "address": "ada@example.com" } },
        "replyTo": [{ "emailAddress": { "address": "ADA@example.com" } }],
        "toRecipients": [{ "emailAddress": { "address": "bob@example.com" } }],
        "receivedDateTime": ts_iso,
        "isRead": false,
        "flag": { "flagStatus": "notFlagged" },
        "hasAttachments": false,
        "categories": ["Work"],
        "importance": "high"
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
fn graph_errors_and_throttle_wait_classification() {
    let (base, _) = spawn_http_server(|req, _| match req.target.as_str() {
        "/403" => (
            403,
            vec![("Content-Type".into(), "application/json".into())],
            r#"{"error":{"message":"Access is denied."}}"#.into(),
        ),
        "/500" => (500, vec![], "X".repeat(300)),
        "/429" => (429, vec![], String::new()),
        "/503" => (
            503,
            vec![("Retry-After".into(), "999".into())],
            String::new(),
        ),
        _ => (404, vec![], "nope".into()),
    });

    let agent = build_agent(Duration::from_secs(2));
    let err403 = agent.get(&format!("{base}/403")).call().unwrap_err();
    assert_eq!(
        graph_err(err403),
        "Microsoft Graph returned 403: Access is denied."
    );

    let err500 = agent.get(&format!("{base}/500")).call().unwrap_err();
    let msg500 = graph_err(err500);
    assert!(msg500.starts_with("Microsoft Graph returned 500: "));
    assert_eq!(msg500.len(), "Microsoft Graph returned 500: ".len() + 200);

    let err429 = agent.get(&format!("{base}/429")).call().unwrap_err();
    assert_eq!(graph_throttle_wait(&err429), Some(Duration::from_secs(5)));

    let err503 = agent.get(&format!("{base}/503")).call().unwrap_err();
    assert_eq!(graph_throttle_wait(&err503), Some(Duration::from_secs(120)));

    let err404 = agent.get(&format!("{base}/404")).call().unwrap_err();
    assert_eq!(graph_throttle_wait(&err404), None);
}

#[test]
fn silent_server_and_subsequent_requests_time_out() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for (idx, stream) in listener.incoming().flatten().enumerate() {
            if idx == 0 {
                // First connection answers 200 with keep-alive, second hangs silently
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    line.clear();
                }
                let mut writer = stream;
                let _ = writer.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\n{}",
                );
            } else {
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    });

    let agent = build_agent(Duration::from_millis(250));
    let url = format!("http://127.0.0.1:{}/test", addr.port());
    assert!(agent.get(&url).call().is_ok());

    let start = Instant::now();
    assert!(agent.get(&url).call().is_err());
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn search_param_quotes_phrases_and_strips_control_chars() {
    let terms = vec!["mario rossi".to_string(), "4471".to_string()];
    let encoded = search_param(&terms);
    // The quotes around a phrase are escaped inside the quoted query.
    assert_eq!(percent_decode(&encoded, false), r#""\"mario rossi\" 4471""#);
}

#[test]
fn file_found_filters_sorts_truncates_and_caches() {
    let cache = Cache::in_memory().unwrap();
    let mut folders = HashMap::new();
    folders.insert("Inbox".to_string(), (1u32, "G_INBOX".to_string()));
    folders.insert("Archive".to_string(), (2u32, "G_ARCH".to_string()));

    let mut m1 = msg_json("M1", "2026-01-01T10:00:00Z");
    m1["parentFolderId"] = json!("G_INBOX");
    let mut m2 = msg_json("M2", "2026-01-03T10:00:00Z");
    m2["parentFolderId"] = json!("G_INBOX");
    let mut m3 = msg_json("M3", "2026-01-02T10:00:00Z");
    m3["parentFolderId"] = json!("G_INBOX");
    let mut m_arch = msg_json("M4", "2026-01-04T10:00:00Z");
    m_arch["parentFolderId"] = json!("G_ARCH");
    let mut m_unknown = msg_json("M5", "2026-01-05T10:00:00Z");
    m_unknown["parentFolderId"] = json!("G_UNKNOWN");

    let mut uids = HashMap::new();
    let filed = file_found(
        &[m1, m2, m3, m_arch, m_unknown],
        1,
        &["Inbox".to_string()],
        2,
        &folders,
        &mut uids,
        Some(&cache),
        |_| String::new(),
    );
    assert_eq!(filed.found, 3);
    assert_eq!(filed.hits.len(), 2);
    assert_eq!(filed.hits[0].1, hash_uid("M2"));
    assert_eq!(filed.hits[1].1, hash_uid("M3"));
    assert_eq!(uids.get(&hash_uid("M2")).map(String::as_str), Some("M2"));
    assert_eq!(cache.load_messages(1, "Inbox", 1).len(), 2);
}

#[test]
fn file_found_keeps_the_newest_of_each_folder() {
    let mut folders = HashMap::new();
    folders.insert("Inbox".to_string(), (1u32, "G_INBOX".to_string()));
    folders.insert("Archive".to_string(), (2u32, "G_ARCH".to_string()));
    let items: Vec<_> = [
        ("M1", "2026-01-01T10:00:00Z", "G_INBOX"),
        ("M2", "2026-01-03T10:00:00Z", "G_INBOX"),
        ("M3", "2025-12-01T10:00:00Z", "G_ARCH"),
    ]
    .into_iter()
    .map(|(id, date, folder)| {
        let mut item = msg_json(id, date);
        item["parentFolderId"] = json!(folder);
        item
    })
    .collect();

    let mut uids = HashMap::new();
    let filed = file_found(
        &items,
        1,
        &["Inbox".to_string(), "Archive".to_string()],
        1,
        &folders,
        &mut uids,
        None,
        |_| String::new(),
    );
    let mut hits = filed.hits;
    hits.sort();
    assert_eq!(filed.found, 3);
    assert_eq!(
        hits,
        vec![
            ("Archive".to_string(), hash_uid("M3")),
            ("Inbox".to_string(), hash_uid("M2")),
        ]
    );
}

#[test]
fn last_verb_due_date_pgp_preview_and_preset_colors() {
    for (verb, expected) in [
        (None, (false, false)),
        (Some("102"), (true, false)),
        (Some("103"), (true, false)),
        (Some("104"), (false, true)),
        (Some("0"), (false, false)),
    ] {
        let mut v = msg_json("V1", "2026-01-01T00:00:00Z");
        if let Some(code) = verb {
            v["singleValueExtendedProperties"] = json!([{ "id": "Integer 0x1081", "value": code }]);
        }
        let (m, _) = graph_message(&v, 1, 1, |_| "date".into()).unwrap();
        assert_eq!((m.answered, m.forwarded), expected);
        assert_eq!(m.importance, Importance::High);
        assert!(m.reply_to.is_empty()); // matches from_addr case-insensitively
        assert_eq!(m.references, "graph-conv:conv1");
    }

    let mut pgp = msg_json("PGP", "2026-01-01T00:00:00Z");
    pgp["bodyPreview"] = json!("Version: 1");
    let (m_pgp, _) = graph_message(&pgp, 1, 1, |_| String::new()).unwrap();
    assert_eq!(m_pgp.preview, ENCRYPTED_PREVIEW);

    assert_eq!(
        graph_due(&json!({
            "flagStatus": "flagged",
            "dueDateTime": { "dateTime": "2026-10-05T04:00:00.0000000" }
        })),
        1_791_172_800
    );
    assert_eq!(
        graph_due(&json!({
            "flagStatus": "complete",
            "dueDateTime": { "dateTime": "2026-10-05T04:00:00.0000000" }
        })),
        0
    );
    assert_eq!(graph_due(&json!({ "flagStatus": "notFlagged" })), 0);

    assert_eq!(graph_preset_color("preset0"), Some("#c01c28"));
    assert_eq!(graph_preset_color("PRESET24"), Some("#8f0e5d"));
    assert_eq!(graph_preset_color("none"), None);
}

#[test]
fn index_plan_and_window_reconciliation() {
    let since = 10_000i64;
    let cached: HashMap<u32, i64> = [
        (hash_uid("GONE"), since - 700),
        (hash_uid("NEW"), since + 10),
        (hash_uid("KEEP"), since - 2000),
    ]
    .into_iter()
    .collect();
    let mut server_ids = vec![("KEEP".to_string(), "2026-01-10T00:00:00Z".to_string())];
    for i in 0..(GRAPH_BACKFILL_CHUNK + 5) {
        server_ids.push((format!("M{i}"), format!("2026-01-01T00:00:{:02}Z", i % 60)));
    }
    let (gone, runs) = graph_index_plan(&server_ids, &cached, since);
    assert_eq!(gone, vec![hash_uid("GONE")]);
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].ids.len(), GRAPH_BACKFILL_CHUNK);
    assert_eq!(runs[1].ids.len(), 5);

    let win_cached: HashMap<u32, i64> = [(hash_uid("DEL"), 200), (hash_uid("OLD"), 50)]
        .into_iter()
        .collect();
    let listed = vec![make_cached_msg("CUR", 100)];
    assert_eq!(
        window_gone(&win_cached, &listed, false),
        vec![hash_uid("DEL")]
    );
    let mut both = vec![hash_uid("DEL"), hash_uid("OLD")];
    both.sort_unstable();
    assert_eq!(window_gone(&win_cached, &listed, true), both);
    assert!(window_gone(&win_cached, &[], false).is_empty());
}

#[test]
fn throttled_request_is_retried_and_backfill_fills_and_prunes() {
    let (base, log) = spawn_http_server(|req, idx| {
        if req.target.starts_with("/retry") {
            if idx == 0 {
                return (429, vec![("Retry-After".into(), "0".into())], String::new());
            }
            return (
                200,
                vec![],
                json!({ "value": [{ "id": "R1", "receivedDateTime": "2026-01-01T00:00:00Z" }] })
                    .to_string(),
            );
        }
        if req.target.contains("$select=id,receivedDateTime") && !req.target.contains("page=2") {
            return (
                200,
                vec![],
                json!({
                    "value": [
                        { "id": "M1", "receivedDateTime": "2026-01-05T00:00:00Z" },
                        { "id": "M2", "receivedDateTime": "2026-01-04T00:00:00Z" },
                        { "id": "M3", "receivedDateTime": "2026-01-03T00:00:00Z" }
                    ],
                    "@odata.nextLink": "__BASE__/me/mailFolders/G_INBOX/messages?$select=id,receivedDateTime&page=2"
                })
                .to_string(),
            );
        }
        if req.target.contains("page=2") {
            return (
                200,
                vec![],
                json!({
                    "value": [
                        { "id": "KEEP", "receivedDateTime": "2026-01-02T00:00:00Z" },
                        { "id": "M4", "receivedDateTime": "2026-01-01T02:00:00Z" },
                        { "id": "M5", "receivedDateTime": "2026-01-01T01:00:00Z" }
                    ]
                })
                .to_string(),
            );
        }
        if req.target.contains("$filter=receivedDateTime") {
            return (
                200,
                vec![],
                json!({
                    "value": [
                        msg_json("M1", "2026-01-05T00:00:00Z"),
                        msg_json("M2", "2026-01-04T00:00:00Z"),
                        msg_json("M3", "2026-01-03T00:00:00Z")
                    ]
                })
                .to_string(),
            );
        }
        if req.target.starts_with("/me/messages/M4?") {
            return (404, vec![], r#"{"error":{"message":"Gone"}}"#.into());
        }
        if req.target.starts_with("/me/messages/M5?") {
            return (
                200,
                vec![],
                msg_json("M5", "2026-01-01T01:00:00Z").to_string(),
            );
        }
        (404, vec![], String::new())
    });

    // Retry test
    let (ids, next) = graph_id_page("tok", &format!("{base}/retry")).unwrap();
    assert_eq!(ids.len(), 1);
    assert!(next.is_none());
    assert_eq!(log.lock().unwrap().len(), 2);

    // Full backfill pass with nextLink fixup via dedicated server
    let base_holder = Arc::new(Mutex::new(String::new()));
    let bh = Arc::clone(&base_holder);
    let (bf_base, bf_log) = spawn_http_server(move |req, _| {
        let b = bh.lock().unwrap().clone();
        if req.target.contains("$select=id,receivedDateTime") && !req.target.contains("page=2") {
            return (
                200,
                vec![],
                json!({
                    "value": [
                        { "id": "M1", "receivedDateTime": "2026-01-05T00:00:00Z" },
                        { "id": "M2", "receivedDateTime": "2026-01-04T00:00:00Z" },
                        { "id": "M3", "receivedDateTime": "2026-01-03T00:00:00Z" }
                    ],
                    "@odata.nextLink": format!("{b}/me/mailFolders/G_INBOX/messages?$select=id,receivedDateTime&page=2")
                })
                .to_string(),
            );
        }
        if req.target.contains("page=2") {
            return (
                200,
                vec![],
                json!({
                    "value": [
                        { "id": "KEEP", "receivedDateTime": "2026-01-02T00:00:00Z" },
                        { "id": "M4", "receivedDateTime": "2026-01-01T02:00:00Z" },
                        { "id": "M5", "receivedDateTime": "2026-01-01T01:00:00Z" }
                    ]
                })
                .to_string(),
            );
        }
        if req.target.contains("$filter=receivedDateTime") {
            return (
                200,
                vec![],
                json!({
                    "value": [
                        msg_json("M1", "2026-01-05T00:00:00Z"),
                        msg_json("M2", "2026-01-04T00:00:00Z"),
                        msg_json("M3", "2026-01-03T00:00:00Z")
                    ]
                })
                .to_string(),
            );
        }
        if req.target.starts_with("/me/messages/M4?") {
            return (404, vec![], String::new());
        }
        if req.target.starts_with("/me/messages/M5?") {
            return (
                200,
                vec![],
                msg_json("M5", "2026-01-01T01:00:00Z").to_string(),
            );
        }
        (404, vec![], String::new())
    });
    *base_holder.lock().unwrap() = bf_base.clone();

    let cache = Cache::in_memory().unwrap();
    let since = 10_000i64;
    cache.upsert_messages(
        1,
        "Inbox",
        &[
            make_cached_msg("KEEP", 1_000),
            make_cached_msg("GONE", since - 700),
            make_cached_msg("NEW", since + 50),
        ],
    );

    let mut state = GraphState::new(BTreeMap::new(), Vec::new());
    state.base = bf_base;
    state.folders.insert("Inbox".into(), (1, "G_INBOX".into()));
    state
        .backfill
        .push_back(GraphBackfill::new("Inbox".into(), false, since));

    let mut kinds = Vec::new();
    for _ in 0..4 {
        for upd in graph_backfill_step_with("tok", 1, Some(&cache), &mut state, |_| String::new()) {
            match upd {
                BackfillUpdate::Messages { .. } => kinds.push("messages"),
                BackfillUpdate::MessagesAppend { .. } => kinds.push("append"),
                BackfillUpdate::BackfillDone { .. } => kinds.push("done"),
            }
        }
    }
    assert_eq!(kinds, vec!["messages", "append", "append", "done"]);
    let cached_now = cache.load_messages(1, "Inbox", 1);
    assert!(cached_now.iter().any(|m| m.uid == hash_uid("NEW")));
    assert!(!cached_now.iter().any(|m| m.uid == hash_uid("GONE")));
    assert!(cached_now.iter().any(|m| m.uid == hash_uid("M5")));
    assert!(bf_log
        .lock()
        .unwrap()
        .iter()
        .any(|r| r.target.contains("$filter=receivedDateTime")));
}

#[test]
fn folder_sync_find_by_msgid_move_folder_delete_attachment_and_folders() {
    let base_holder = Arc::new(Mutex::new(String::new()));
    let bh = Arc::clone(&base_holder);
    let (base, log) = spawn_http_server(move |req, _| {
        let b = bh.lock().unwrap().clone();
        if req.target.starts_with("/me/mailFolders/inbox?$select=id") {
            return (200, vec![], json!({ "id": "G_INBOX" }).to_string());
        }
        if req.target.starts_with("/me/mailFolders/drafts?$select=id") {
            return (200, vec![], json!({ "id": "G_DRAFTS" }).to_string());
        }
        if req.target.starts_with("/me/mailFolders/") && req.target.ends_with("?$select=id") {
            return (404, vec![], String::new());
        }
        if req.target.starts_with("/me/mailFolders?$top=100") {
            return (
                200,
                vec![],
                json!({
                    "value": [
                        { "id": "G_INBOX", "displayName": "Inbox", "childFolderCount": 1, "unreadItemCount": 3, "totalItemCount": 10 },
                        { "id": "G_DRAFTS", "displayName": "Drafts", "childFolderCount": 0, "unreadItemCount": 1, "totalItemCount": 7 },
                        { "id": "G_TPL", "displayName": "Templates", "childFolderCount": 0, "unreadItemCount": 0, "totalItemCount": 2 }
                    ]
                })
                .to_string(),
            );
        }
        if req
            .target
            .starts_with("/me/mailFolders/G_INBOX/childFolders")
        {
            return (
                200,
                vec![],
                json!({
                    "value": [
                        { "id": "G_SUB", "displayName": "A/B", "childFolderCount": 0, "unreadItemCount": 0, "totalItemCount": 1 }
                    ]
                })
                .to_string(),
            );
        }
        if req
            .target
            .starts_with("/me/mailFolders/G_INBOX/messages?$top=100")
        {
            let items: Vec<Value> = (0..100)
                .map(|i| msg_json(&format!("P1_{i}"), "2026-01-02T00:00:00Z"))
                .collect();
            return (
                200,
                vec![],
                json!({
                    "value": items,
                    "@odata.nextLink": format!("{b}/sync_p2")
                })
                .to_string(),
            );
        }
        if req.target == "/sync_p2" {
            let items: Vec<Value> = (0..200)
                .map(|i| msg_json(&format!("P2_{i}"), "2026-01-01T12:00:00Z"))
                .collect();
            return (
                200,
                vec![],
                json!({
                    "value": items,
                    "@odata.nextLink": format!("{b}/sync_p3")
                })
                .to_string(),
            );
        }
        if req.target.contains("internetMessageId") {
            return (
                200,
                vec![],
                json!({ "value": [msg_json("M9", "2026-01-01T00:00:00Z")] }).to_string(),
            );
        }
        if req.method == "POST" && req.target == "/me/mailFolders/G1/move" {
            return (200, vec![], json!({ "id": "G9" }).to_string());
        }
        if req.method == "PATCH" && req.target == "/me/mailFolders/G9" {
            return (200, vec![], json!({ "id": "G9" }).to_string());
        }
        if req.method == "POST" && req.target == "/me/mailFolders/GFAIL/move" {
            return (400, vec![], r#"{"error":{"message":"Cannot move"}}"#.into());
        }
        if req.target.contains("/attachments?$select=id,name,size") {
            return (
                200,
                vec![],
                json!({
                    "value": [
                        { "id": "A_FAR", "name": "doc.pdf", "size": 5000 },
                        { "id": "A_NEAR", "name": "doc.pdf", "size": 102 }
                    ]
                })
                .to_string(),
            );
        }
        if req.method == "DELETE" && req.target == "/me/messages/M1/attachments/A_NEAR" {
            return (200, vec![], String::new());
        }
        if req.method == "POST" && req.target == "/me/sendMail" {
            return (202, vec![], String::new());
        }
        if req.target == "/paged_exact" {
            return (
                200,
                vec![],
                json!({ "value": [1, 2], "@odata.nextLink": format!("{b}/paged_more") })
                    .to_string(),
            );
        }
        (404, vec![], String::new())
    });
    *base_holder.lock().unwrap() = base.clone();

    // Folder discovery + child '/' stand-in + Drafts total chip count + Templates role
    let folders = graph_list_folders(&base, "tok", 1, &BTreeMap::new()).unwrap();
    let drafts = folders
        .iter()
        .find(|f| f.folder.kind == FolderKind::Drafts)
        .unwrap();
    assert_eq!(drafts.folder.unread, 7); // totalItemCount for Drafts
    assert!(folders
        .iter()
        .any(|f| f.folder.kind == FolderKind::Templates));
    assert!(folders.iter().any(|f| f.folder.path == "Inbox/A\u{2215}B"));

    // Folder sync over 300-item window with nextLink -> complete=false, preserves OLD, deletes DELETED
    let cache = Cache::in_memory().unwrap();
    cache.upsert_messages(
        1,
        "Inbox",
        &[
            make_cached_msg("OLD", 1_000),
            make_cached_msg("DELETED", 1_800_000_000),
        ],
    );
    let mut state = GraphState::new(BTreeMap::new(), Vec::new());
    state.base = base.clone();
    state.folders.insert("Inbox".into(), (1, "G_INBOX".into()));
    let (merged, complete) = graph_sync_folder(
        "tok",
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
    assert_eq!(merged.len(), 301);
    assert!(!state.index_after_load("Inbox", false, true, 10_000));
    assert!(state.index_after_load("Inbox", true, true, 10_000));

    // Message-ID filter
    let hits = graph_find_by_msgid(&base, "tok", "G_INBOX", "M9@Example.com", 1, 1, |_| {
        String::new()
    })
    .unwrap();
    assert_eq!(hits.len(), 1);
    assert!(log.lock().unwrap().iter().any(|r| r
        .target
        .contains("internetMessageId%20eq%20%27%3CM9%40Example.com%3E%27")));

    // Folder move+rename & failed move stops before PATCH
    let new_id = graph_move_folder(&base, "tok", "G1", Some("msgfolderroot"), Some("New")).unwrap();
    assert_eq!(new_id, "G9");
    assert!(graph_move_folder(&base, "tok", "GFAIL", Some("msgfolderroot"), Some("Bad")).is_err());

    // Attachment deletion picks nearest size
    graph_delete_attachment(&base, "tok", "M1", "doc.pdf", 100).unwrap();

    // Post MIME returns Null on 202 empty body
    assert_eq!(
        graph_post_mime(
            "tok",
            &format!("{base}/me/sendMail"),
            b"From: a@b\r\n\r\nhi"
        )
        .unwrap(),
        Value::Null
    );

    // graph_paged_more boundary
    let (items, more) = graph_paged_more("tok", &format!("{base}/paged_exact"), 2).unwrap();
    assert_eq!(items.len(), 2);
    assert!(more);
}
