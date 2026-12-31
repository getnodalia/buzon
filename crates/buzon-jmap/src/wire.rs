// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! JMAP wire transport (RFC 8620 / RFC 8621 / RFC 9425): session discovery with auth-preserving
//! redirects, typed-origin rewriting, batched RPC calls, blob upload/download, and storage quota.

use std::borrow::Cow;
use std::io::Read;
use std::time::Duration;

use buzon_config::accounts::AccountConfig;
use buzon_models::MailboxQuota;
use serde_json::{json, Value};

/// RFC 8620 Core capability URN.
pub const CAP_CORE: &str = "urn:ietf:params:jmap:core";

/// RFC 8621 Mail capability URN.
pub const CAP_MAIL: &str = "urn:ietf:params:jmap:mail";

/// RFC 8621 Submission capability URN.
pub const CAP_SUBMISSION: &str = "urn:ietf:params:jmap:submission";

/// RFC 9425 Quota capability URN.
pub const CAP_QUOTA: &str = "urn:ietf:params:jmap:quota";

/// Maximum blob download size (64 MiB).
pub const MAX_BLOB_BYTES: u64 = 64 * 1024 * 1024;

/// Maximum redirect hops followed during session discovery.
const MAX_REDIRECTS: usize = 5;

/// Negotiated JMAP session endpoints, primary mail account ID, auth header, and capabilities.
#[derive(Debug, Clone)]
pub struct JmapSession {
    pub api_url: String,
    pub download_url: String,
    pub upload_url: String,
    pub event_source_url: Option<String>,
    pub account: String,
    pub auth: String,
    pub quota: bool,
    pub top_level: bool,
    pub max_depth: Option<usize>,
}

fn jmap_agent(redirects: u32, read_timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(read_timeout)
        .timeout_write(Duration::from_secs(60))
        .redirects(redirects)
        .build()
}

fn standard_agent() -> ureq::Agent {
    jmap_agent(5, Duration::from_secs(60))
}

/// Computes the normalized base URL from `account.imap_host` and `account.imap_port`.
pub fn jmap_base_url(account: &AccountConfig) -> String {
    let trimmed = account.imap_host.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if account.imap_port == 0 || account.imap_port == 443 {
        format!("https://{trimmed}")
    } else {
        format!("https://{trimmed}:{}", account.imap_port)
    }
}

/// Extracts `scheme://host[:port]` from `url`, returning `url` unchanged if no `://` is present.
pub fn origin_of(url: &str) -> &str {
    let Some(scheme_end) = url.find("://") else {
        return url;
    };
    let rest = &url[scheme_end + 3..];
    match rest.find('/') {
        Some(slash) => &url[..scheme_end + 3 + slash],
        None => url,
    }
}

/// Substitutes `{key}` template slots in `template`.
pub fn fill_template(template: &str, slots: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for &(key, val) in slots {
        out = out.replace(&format!("{{{key}}}"), val);
    }
    out
}

/// Builds the `Authorization` header value (`Bearer <token>` or `Basic <base64>`).
pub fn jmap_auth(account: &AccountConfig) -> String {
    if account.jmap_token {
        format!("Bearer {}", account.password.trim())
    } else {
        let user = if account.username.is_empty() {
            account.email.as_str()
        } else {
            account.username.as_str()
        };
        let raw = format!("{user}:{}", account.password);
        let b64 = buzon_formats::mime_base64::encode(raw.as_bytes());
        format!("Basic {b64}")
    }
}

/// Formats a `ureq::Error` into a human-readable diagnostic string, naming HTTP 401 sign-in
/// refusals and surfacing RFC 7807 `detail` / `title` problem fields.
pub fn jmap_err(err: ureq::Error) -> String {
    match err {
        ureq::Error::Status(401, _) => {
            "the server refused the sign-in (401): check the username and password, or the API token"
                .to_string()
        }
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| {
                    v.get("detail")
                        .and_then(|d| d.as_str())
                        .or_else(|| v.get("title").and_then(|t| t.as_str()))
                        .map(str::to_string)
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| body.chars().take(200).collect());
            format!("the server returned {code}: {msg}")
        }
        ureq::Error::Transport(t) => t.to_string(),
    }
}

/// Normalizes bare LF (`\n`) bytes to CRLF (`\r\n`) without allocating when already CRLF-clean.
pub fn crlf_line_endings(raw: &[u8]) -> Cow<'_, [u8]> {
    let bare = raw
        .iter()
        .enumerate()
        .filter(|&(i, &b)| b == b'\n' && (i == 0 || raw[i - 1] != b'\r'))
        .count();
    if bare == 0 {
        return Cow::Borrowed(raw);
    }
    let mut out = Vec::with_capacity(raw.len() + bare);
    for (i, &b) in raw.iter().enumerate() {
        if b == b'\n' && (i == 0 || raw[i - 1] != b'\r') {
            out.push(b'\r');
        }
        out.push(b);
    }
    Cow::Owned(out)
}

/// Fetches a JMAP session resource, manually following up to 5 HTTP 3xx redirects while
/// preserving the `Authorization` header.
pub fn fetch_session(url: &str, origin: &str, auth: &str) -> Result<Value, String> {
    let agent = jmap_agent(0, Duration::from_secs(60));
    let mut current = url.to_string();
    let mut hops = 0usize;

    loop {
        tracing::debug!(target: "buzon::jmap", "> GET session");
        let resp = agent
            .get(&current)
            .set("Authorization", auth)
            .set("Accept", "application/json")
            .call()
            .map_err(|e| {
                let msg = jmap_err(e);
                tracing::warn!(target: "buzon::jmap", "< {msg} (GET session)");
                msg
            })?;
        let status = resp.status();
        if (300..400).contains(&status) {
            let Some(loc) = resp.header("Location").map(str::to_string) else {
                return Err(format!(
                    "the server redirected ({status}) without saying where"
                ));
            };
            hops += 1;
            if hops > MAX_REDIRECTS {
                return Err("the server keeps redirecting the session request".into());
            }
            current = if loc.starts_with("http://") || loc.starts_with("https://") {
                loc
            } else {
                format!("{origin}/{}", loc.trim_start_matches('/'))
            };
            continue;
        }
        tracing::debug!(target: "buzon::jmap", "< OK (GET session)");
        return resp.into_json::<Value>().map_err(|e| e.to_string());
    }
}

/// Discovers and validates a JMAP session, resolving passwords via `resolve_password` when
/// `account.password` is empty.
pub fn jmap_connect_with<F>(
    account: &AccountConfig,
    mut resolve_password: F,
) -> Result<JmapSession, String>
where
    F: FnMut(&AccountConfig) -> Result<String, String>,
{
    let mut resolved = account.clone();
    if resolved.password.is_empty() {
        resolved.password = resolve_password(&resolved)?;
    }
    let auth = jmap_auth(&resolved);
    let base = jmap_base_url(&resolved);
    let origin = origin_of(&base).to_string();
    let well_known = format!("{base}/.well-known/jmap");

    let v = if base.len() > origin.len() {
        match fetch_session(&base, &origin, &auth) {
            Ok(doc) if doc.get("apiUrl").and_then(|u| u.as_str()).is_some() => doc,
            Err(err) if err.contains("(401)") => return Err(err),
            _ => fetch_session(&well_known, &origin, &auth)?,
        }
    } else {
        fetch_session(&well_known, &origin, &auth)?
    };

    let typed_origin = if resolved.imap_host.trim().starts_with("http") {
        Some(origin.as_str())
    } else {
        None
    };
    let advertised = v
        .get("apiUrl")
        .and_then(|u| u.as_str())
        .map(origin_of)
        .unwrap_or("");

    let resolve_url = |raw: &str| -> String {
        if !raw.starts_with("http://") && !raw.starts_with("https://") {
            format!("{origin}/{}", raw.trim_start_matches('/'))
        } else if let Some(mine) = typed_origin {
            if !advertised.is_empty() && origin_of(raw) == advertised {
                format!("{mine}{}", &raw[advertised.len()..])
            } else {
                raw.to_string()
            }
        } else {
            raw.to_string()
        }
    };

    let api_url = v
        .get("apiUrl")
        .and_then(|u| u.as_str())
        .map(&resolve_url)
        .ok_or_else(|| "the session resource has no apiUrl".to_string())?;
    let download_url = v
        .get("downloadUrl")
        .and_then(|u| u.as_str())
        .map(&resolve_url)
        .ok_or_else(|| "the session resource has no downloadUrl".to_string())?;
    let upload_url = v
        .get("uploadUrl")
        .and_then(|u| u.as_str())
        .map(&resolve_url)
        .ok_or_else(|| "the session resource has no uploadUrl".to_string())?;
    let event_source_url = v
        .get("eventSourceUrl")
        .and_then(|u| u.as_str())
        .filter(|s| !s.is_empty())
        .map(&resolve_url);

    let has_mail_cap = v
        .get("capabilities")
        .and_then(|c| c.get(CAP_MAIL))
        .is_some_and(Value::is_object);
    if !has_mail_cap {
        return Err("the server does not offer JMAP for mail".into());
    }

    let account_id = v
        .get("primaryAccounts")
        .and_then(|p| p.get(CAP_MAIL))
        .and_then(|a| a.as_str())
        .map(str::to_string)
        .or_else(|| {
            v.get("accounts")
                .and_then(|a| a.as_object())
                .and_then(|map| {
                    map.iter().find_map(|(id, acct)| {
                        acct.get("accountCapabilities")
                            .and_then(|ac| ac.get(CAP_MAIL))
                            .is_some_and(Value::is_object)
                            .then(|| id.clone())
                    })
                })
        })
        .ok_or_else(|| "the sign-in has no mail account on this server".to_string())?;

    let quota = v
        .get("capabilities")
        .and_then(|c| c.get(CAP_QUOTA))
        .is_some_and(Value::is_object);

    let mail_cap = v
        .get("accounts")
        .and_then(|a| a.get(&account_id))
        .and_then(|a| a.get("accountCapabilities"))
        .and_then(|ac| ac.get(CAP_MAIL));
    let top_level = mail_cap
        .and_then(|c| c.get("mayCreateTopLevelMailbox"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let max_depth = mail_cap
        .and_then(|c| c.get("maxMailboxDepth"))
        .and_then(Value::as_u64)
        .map(|d| d as usize)
        .filter(|&d| d > 0);

    Ok(JmapSession {
        api_url,
        download_url,
        upload_url,
        event_source_url,
        account: account_id,
        auth,
        quota,
        top_level,
        max_depth,
    })
}

/// Sends a batched JMAP RPC call, checking every method response for `["error", ...]`.
pub fn jmap_call(
    s: &JmapSession,
    using: &[&str],
    calls: Vec<(&str, Value)>,
) -> Result<Vec<Value>, String> {
    let names: Vec<&str> = calls.iter().map(|(name, _)| *name).collect();
    let what = names.join(" + ");
    let method_calls: Vec<Value> = calls
        .into_iter()
        .enumerate()
        .map(|(idx, (name, args))| json!([name, args, idx.to_string()]))
        .collect();
    let body = json!({
        "using": using,
        "methodCalls": method_calls,
    });

    tracing::debug!(target: "buzon::jmap", "> {what}");
    let agent = standard_agent();
    let resp = agent
        .post(&s.api_url)
        .set("Authorization", &s.auth)
        .set("Accept", "application/json")
        .send_json(&body)
        .map_err(|e| {
            let msg = jmap_err(e);
            tracing::warn!(target: "buzon::jmap", "< {msg} ({what})");
            msg
        })?;
    let val: Value = resp.into_json().map_err(|e| e.to_string())?;
    let responses = val
        .get("methodResponses")
        .and_then(|r| r.as_array())
        .cloned()
        .ok_or_else(|| "the server's reply has no methodResponses".to_string())?;

    for item in &responses {
        if item.get(0).and_then(|m| m.as_str()) == Some("error") {
            let err_obj = item.get(1).unwrap_or(&Value::Null);
            let kind = err_obj
                .get("type")
                .and_then(|t| t.as_str())
                .unwrap_or("unknown error");
            let desc = err_obj
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or("");
            let tag = item.get(2).and_then(|t| t.as_str()).unwrap_or("");
            let call_name = tag
                .parse::<usize>()
                .ok()
                .and_then(|i| names.get(i).copied())
                .unwrap_or("");
            let msg = if desc.is_empty() {
                format!("{call_name}: {kind}")
            } else {
                format!("{call_name}: {kind} ({desc})")
            };
            tracing::warn!(target: "buzon::jmap", "< {msg} ({what})");
            return Err(msg);
        }
    }

    tracing::debug!(target: "buzon::jmap", "< OK ({what})");
    Ok(responses)
}

/// Extracts the arguments object (`response[1]`) for call index `idx`.
pub fn args(responses: &[Value], idx: usize) -> Value {
    responses
        .get(idx)
        .and_then(|r| r.get(1))
        .cloned()
        .unwrap_or(Value::Null)
}

/// Selects the best storage quota from an RFC 9425 `Quota/get` list (`octets`, Email-scoped,
/// preferring `account` over `domain`, `hardLimit` over `softLimit`).
pub fn jmap_storage_quota(list: &Value) -> Option<MailboxQuota> {
    let items = list.as_array()?;
    items
        .iter()
        .filter_map(|q| {
            if q.get("resourceType").and_then(|v| v.as_str()) != Some("octets") {
                return None;
            }
            if let Some(types) = q.get("types").and_then(|v| v.as_array()) {
                if !types.is_empty() && !types.iter().any(|t| t.as_str() == Some("Email")) {
                    return None;
                }
            }
            let limit = q
                .get("hardLimit")
                .and_then(Value::as_u64)
                .filter(|&n| n > 0)
                .or_else(|| {
                    q.get("softLimit")
                        .and_then(Value::as_u64)
                        .filter(|&n| n > 0)
                })?;
            let used = q.get("used").and_then(Value::as_u64).unwrap_or(0);
            let rank = match q.get("scope").and_then(|v| v.as_str()) {
                Some("account") => 0u8,
                Some("domain") => 1u8,
                _ => 2u8,
            };
            Some((rank, MailboxQuota { used, limit }))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, quota)| quota)
}

/// Queries the account's RFC 9425 storage quota (returns `Ok(None)` when unsupported).
pub fn jmap_query_quota(s: &JmapSession) -> Result<Option<MailboxQuota>, String> {
    if !s.quota {
        return Ok(None);
    }
    let resps = jmap_call(
        s,
        &[CAP_CORE, CAP_QUOTA],
        vec![("Quota/get", json!({ "accountId": s.account, "ids": null }))],
    )?;
    let list = args(&resps, 0).get("list").cloned().unwrap_or(Value::Null);
    Ok(jmap_storage_quota(&list))
}

/// Downloads a blob capped at 64 MiB.
pub fn jmap_download(s: &JmapSession, blob_id: &str) -> Result<Vec<u8>, String> {
    let url = fill_template(
        &s.download_url,
        &[
            ("accountId", &s.account),
            ("blobId", blob_id),
            ("type", "message%2Frfc822"),
            ("name", "message.eml"),
        ],
    );
    tracing::debug!(target: "buzon::jmap", "> GET blob");
    let agent = standard_agent();
    let resp = agent
        .get(&url)
        .set("Authorization", &s.auth)
        .call()
        .map_err(|e| {
            let msg = jmap_err(e);
            tracing::warn!(target: "buzon::jmap", "< {msg} (GET blob)");
            msg
        })?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(MAX_BLOB_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    tracing::debug!(target: "buzon::jmap", "< OK (GET blob)");
    Ok(bytes)
}

/// Uploads raw bytes to the session's `uploadUrl`, normalizing `message/rfc822` bare LFs to CRLF.
pub fn jmap_upload(s: &JmapSession, raw: &[u8], content_type: &str) -> Result<String, String> {
    let payload = if content_type == "message/rfc822" {
        crlf_line_endings(raw)
    } else {
        Cow::Borrowed(raw)
    };
    let url = fill_template(&s.upload_url, &[("accountId", &s.account)]);
    tracing::debug!(target: "buzon::jmap", "> POST upload");
    let agent = standard_agent();
    let resp = agent
        .post(&url)
        .set("Authorization", &s.auth)
        .set("Content-Type", content_type)
        .send_bytes(&payload)
        .map_err(|e| {
            let msg = jmap_err(e);
            tracing::warn!(target: "buzon::jmap", "< {msg} (POST upload)");
            msg
        })?;
    let val: Value = resp.into_json().map_err(|e| e.to_string())?;
    let blob_id = val
        .get("blobId")
        .and_then(|b| b.as_str())
        .map(str::to_string)
        .ok_or_else(|| "the upload reply has no blobId".to_string())?;
    tracing::debug!(target: "buzon::jmap", "< OK (POST upload)");
    Ok(blob_id)
}

/// Tests connectivity and credentials by discovering the JMAP session and listing mailboxes.
pub fn test_jmap_with<F>(account: &AccountConfig, resolve_password: F) -> Result<(), String>
where
    F: FnMut(&AccountConfig) -> Result<String, String>,
{
    let session = jmap_connect_with(account, resolve_password)?;
    let _ = jmap_call(
        &session,
        &[CAP_CORE, CAP_MAIL],
        vec![(
            "Mailbox/get",
            json!({ "accountId": session.account, "ids": null, "properties": ["id"] }),
        )],
    )?;
    Ok(())
}
