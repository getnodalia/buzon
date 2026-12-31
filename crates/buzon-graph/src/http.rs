// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! HTTP transport, bearer auth, `429`/`503` Retry-After backoff, error extraction,
//! and `@odata.nextLink` pagination for Microsoft Graph Mail v1.0.

use std::io::Read;
use std::time::Duration;

use serde_json::Value;

/// Microsoft Graph v1.0 base URL.
pub const GRAPH_BASE: &str = "https://graph.microsoft.com/v1.0";

/// TCP connect timeout for Graph requests.
pub const GRAPH_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// Default socket read/write timeout for Graph requests.
pub const GRAPH_IO_TIMEOUT: Duration = Duration::from_secs(60);

/// Maximum retries on HTTP 429/503 for GET requests (up to 5 total attempts).
pub const GRAPH_THROTTLE_TRIES: usize = 4;

/// Maximum raw RFC 822 MIME download size (64 MiB).
pub const MAX_MIME_BYTES: u64 = 64 * 1024 * 1024;

/// Formats an HTTP `Authorization` header value for a Graph bearer token.
pub fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

/// Builds a `ureq::Agent` with connect timeout 20s, read/write timeout `io`, and zero idle pooling
/// so socket deadlines survive OS suspend/resume.
pub fn build_agent(io: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(GRAPH_CONNECT_TIMEOUT)
        .timeout_read(io)
        .timeout_write(io)
        .max_idle_connections(0)
        .build()
}

/// Default Graph HTTP agent (20s connect, 60s read/write, no idle pooling).
pub fn graph_agent() -> ureq::Agent {
    build_agent(GRAPH_IO_TIMEOUT)
}

fn log_path(url: &str) -> &str {
    url.strip_prefix(GRAPH_BASE).unwrap_or(url)
}

/// Formats a `ureq::Error` into a human-readable diagnostic string, extracting Graph's nested
/// `error.message` or falling back to the first 200 Unicode scalar values of the body.
pub fn graph_err(err: ureq::Error) -> String {
    match err {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| {
                    v.get("error")
                        .and_then(|e| e.get("message"))
                        .and_then(|m| m.as_str())
                        .map(str::to_string)
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| body.chars().take(200).collect());
            format!("Microsoft Graph returned {code}: {msg}")
        }
        ureq::Error::Transport(t) => t.to_string(),
    }
}

/// Returns the backoff delay for HTTP `429` or `503` responses (default 5s, clamped to 120s),
/// or `None` for any other error.
pub fn graph_throttle_wait(err: &ureq::Error) -> Option<Duration> {
    let ureq::Error::Status(code @ (429 | 503), resp) = err else {
        return None;
    };
    let _ = code;
    let secs = resp
        .header("Retry-After")
        .and_then(|h| h.trim().parse::<u64>().ok())
        .unwrap_or(5)
        .min(120);
    Some(Duration::from_secs(secs))
}

fn get_with_retry(agent: &ureq::Agent, token: &str, url: &str) -> Result<ureq::Response, String> {
    let path = log_path(url);
    let auth = bearer(token);
    for attempt in 0..=GRAPH_THROTTLE_TRIES {
        tracing::debug!(target: "buzon::graph", "> GET {path}");
        match agent.get(url).set("Authorization", &auth).call() {
            Ok(resp) => {
                tracing::debug!(target: "buzon::graph", "< OK (GET {path})");
                return Ok(resp);
            }
            Err(err) => {
                if attempt < GRAPH_THROTTLE_TRIES {
                    if let Some(wait) = graph_throttle_wait(&err) {
                        tracing::info!(
                            target: "buzon::graph",
                            "throttled, waiting {} s",
                            wait.as_secs()
                        );
                        if !wait.is_zero() {
                            std::thread::sleep(wait);
                        }
                        continue;
                    }
                }
                let formatted = graph_err(err);
                tracing::warn!(target: "buzon::graph", "< {formatted} (GET {path})");
                return Err(formatted);
            }
        }
    }
    unreachable!()
}

/// Sends a `GET` request expecting JSON, retrying up to 4 times on `429`/`503`.
pub fn graph_get_json(token: &str, url: &str) -> Result<Value, String> {
    let agent = graph_agent();
    let resp = get_with_retry(&agent, token, url)?;
    resp.into_json::<Value>().map_err(|e| e.to_string())
}

/// Like [`graph_get_json`], returning `Ok(None)` when Microsoft Graph responds with `404`.
pub fn graph_get_json_opt(token: &str, url: &str) -> Result<Option<Value>, String> {
    match graph_get_json(token, url) {
        Ok(val) => Ok(Some(val)),
        Err(err) if err.starts_with("Microsoft Graph returned 404") => Ok(None),
        Err(err) => Err(err),
    }
}

/// Downloads raw bytes (capped at 64 MiB), retrying up to 4 times on `429`/`503`.
pub fn graph_get_bytes(token: &str, url: &str) -> Result<Vec<u8>, String> {
    let agent = graph_agent();
    let resp = get_with_retry(&agent, token, url)?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(MAX_MIME_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// Sends a `POST` or `PATCH` with a JSON body, returning `Value::Null` on empty/non-JSON responses.
pub fn graph_send_json(
    method: &str,
    token: &str,
    url: &str,
    body: &Value,
) -> Result<Value, String> {
    let path = log_path(url);
    tracing::debug!(target: "buzon::graph", "> {method} {path}");
    let agent = graph_agent();
    let auth = bearer(token);
    let resp = agent
        .request(method, url)
        .set("Authorization", &auth)
        .send_json(body)
        .map_err(|e| {
            let formatted = graph_err(e);
            tracing::warn!(target: "buzon::graph", "< {formatted} ({method} {path})");
            formatted
        })?;
    tracing::debug!(target: "buzon::graph", "< OK ({method} {path})");
    let text = resp.into_string().unwrap_or_default();
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// Sends raw RFC 5322 MIME bytes as base64 `text/plain` via `POST` (`/me/sendMail` or `/me/messages`).
pub fn graph_post_mime(token: &str, url: &str, raw_mime: &[u8]) -> Result<Value, String> {
    let path = log_path(url);
    tracing::debug!(target: "buzon::graph", "> POST {path}");
    let encoded = buzon_formats::mime_base64::encode(raw_mime);
    let agent = graph_agent();
    let auth = bearer(token);
    let resp = agent
        .post(url)
        .set("Authorization", &auth)
        .set("Content-Type", "text/plain")
        .send_string(&encoded)
        .map_err(|e| {
            let formatted = graph_err(e);
            tracing::warn!(target: "buzon::graph", "< {formatted} (POST {path})");
            formatted
        })?;
    tracing::debug!(target: "buzon::graph", "< OK (POST {path})");
    let text = resp.into_string().unwrap_or_default();
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// Sends an HTTP `DELETE` request.
pub fn graph_delete(token: &str, url: &str) -> Result<(), String> {
    let path = log_path(url);
    tracing::debug!(target: "buzon::graph", "> DELETE {path}");
    let agent = graph_agent();
    let auth = bearer(token);
    agent
        .delete(url)
        .set("Authorization", &auth)
        .call()
        .map_err(|e| {
            let formatted = graph_err(e);
            tracing::warn!(target: "buzon::graph", "< {formatted} (DELETE {path})");
            formatted
        })?;
    tracing::debug!(target: "buzon::graph", "< OK (DELETE {path})");
    Ok(())
}

/// Follows `@odata.nextLink` up to `cap` items, returning `(items, has_more)`.
pub fn graph_paged_more(
    token: &str,
    first_url: &str,
    cap: usize,
) -> Result<(Vec<Value>, bool), String> {
    let mut out = Vec::new();
    let mut url = first_url.to_string();
    loop {
        let page = graph_get_json(token, &url)?;
        if let Some(items) = page.get("value").and_then(|v| v.as_array()) {
            out.extend(items.iter().cloned());
        }
        let next = page
            .get("@odata.nextLink")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        if out.len() >= cap {
            let more = out.len() > cap || next.is_some();
            out.truncate(cap);
            return Ok((out, more));
        }
        match next {
            Some(next_url) => url = next_url,
            None => return Ok((out, false)),
        }
    }
}

/// Follows `@odata.nextLink` up to `cap` items, discarding the `has_more` flag.
pub fn graph_paged(token: &str, first_url: &str, cap: usize) -> Result<Vec<Value>, String> {
    graph_paged_more(token, first_url, cap).map(|(items, _)| items)
}
