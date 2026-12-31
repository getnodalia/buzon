// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure Microsoft Graph `/me/people` + `/users` directory search client with prefix-narrowing
//! answer cache, per-endpoint session refusal, 429 throttling, and 401 refresh-once retry.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use buzon_config::accounts::{AccountConfig, Protocol};
use buzon_formats::percent::encode as percent_encode;

use crate::directory::{MAX_QUERY_BYTES, MIN_QUERY};
use crate::Suggestion;

/// Microsoft Graph v1.0 base URL.
pub const GRAPH_BASE: &str = "https://graph.microsoft.com/v1.0";

/// Maximum entries requested per Graph directory endpoint.
pub const TOP: usize = 10;

/// Answer cache time-to-live (5 minutes).
pub const KEEP: Duration = Duration::from_secs(5 * 60);

/// HTTP timeout for Graph directory queries.
pub const TIMEOUT: Duration = Duration::from_secs(4);

/// Default backoff duration when a `429 Too Many Requests` omits `Retry-After`.
pub const DEFAULT_RETRY_AFTER: Duration = Duration::from_secs(30);

/// Microsoft Graph directory endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Endpoint {
    People,
    Users,
}

/// Classification of a failed Graph HTTP response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// Endpoint is unavailable or disallowed for this account; do not ask again this session.
    Refused,
    /// Transient or unknown error.
    Failed,
}

#[derive(Debug, Clone)]
pub struct Answer {
    pub at: Instant,
    pub found: Vec<Suggestion>,
    pub complete: bool,
}

/// Mutable cache, throttling, and refusal state for Microsoft Graph directory searches.
#[derive(Default)]
pub struct GraphDirectoryState {
    cache: HashMap<(String, String), Answer>,
    refused: HashSet<(String, Endpoint)>,
    paused: HashMap<String, Instant>,
}

impl GraphDirectoryState {
    /// Creates an empty state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Looks up a fresh exact or complete-prefix cached answer for `(account_email, query)` at `now`.
    pub fn recall(
        &mut self,
        account_email: &str,
        query_lower: &str,
        now: Instant,
    ) -> Option<Vec<Suggestion>> {
        self.cache
            .retain(|_, answer| now.saturating_duration_since(answer.at) < KEEP);
        let acct = account_email.to_lowercase();

        if let Some(exact) = self.cache.get(&(acct.clone(), query_lower.to_string())) {
            return Some(exact.found.clone());
        }

        let mut best: Option<(&str, &Answer)> = None;
        for ((a, q), ans) in &self.cache {
            if a == &acct
                && ans.complete
                && query_lower.starts_with(q.as_str())
                && best.is_none_or(|(prev, _)| q.len() > prev.len())
            {
                best = Some((q.as_str(), ans));
            }
        }

        best.map(|(_, ans)| {
            ans.found
                .iter()
                .filter(|s| still_matches(s, query_lower))
                .cloned()
                .collect()
        })
    }

    /// Stores a query answer in the cache.
    pub fn remember(
        &mut self,
        account_email: &str,
        query_lower: &str,
        found: Vec<Suggestion>,
        complete: bool,
        now: Instant,
    ) {
        self.cache.insert(
            (account_email.to_lowercase(), query_lower.to_string()),
            Answer {
                at: now,
                found,
                complete,
            },
        );
    }

    /// Marks `(account_email, endpoint)` as refused for the rest of the session.
    pub fn mark_refused(&mut self, account_email: &str, endpoint: Endpoint) {
        self.refused
            .insert((account_email.to_lowercase(), endpoint));
    }

    /// Returns `true` if `(account_email, endpoint)` was already refused this session.
    pub fn is_refused(&self, account_email: &str, endpoint: Endpoint) -> bool {
        self.refused
            .contains(&(account_email.to_lowercase(), endpoint))
    }

    /// Pauses queries against `account_email` until `until`.
    pub fn pause_until(&mut self, account_email: &str, until: Instant) {
        self.paused.insert(account_email.to_lowercase(), until);
    }

    /// Returns `true` while `account_email` is paused due to rate limiting.
    pub fn is_paused(&self, account_email: &str, now: Instant) -> bool {
        self.paused
            .get(&account_email.to_lowercase())
            .is_some_and(|&until| now < until)
    }
}

static STATE: OnceLock<Mutex<GraphDirectoryState>> = OnceLock::new();

fn global_state() -> &'static Mutex<GraphDirectoryState> {
    STATE.get_or_init(|| Mutex::new(GraphDirectoryState::new()))
}

/// Returns `true` when `account` is eligible for Microsoft Graph directory searches.
pub fn usable(account: &AccountConfig) -> bool {
    account.enabled
        && account.protocol == Protocol::Graph
        && account.graph_directory
        && account.oauth
        && account.goa_id.is_none()
}

/// Filters `accounts` to those eligible for Microsoft Graph directory searches.
pub fn usable_accounts(accounts: &[AccountConfig]) -> Vec<AccountConfig> {
    accounts.iter().filter(|a| usable(a)).cloned().collect()
}

/// Wraps `text` in escaped double quotes for Graph `$search`.
pub fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Builds the `/me/people` search URL for `typed`.
pub fn people_url(typed: &str) -> String {
    let encoded = percent_encode(&quoted(typed));
    format!(
        "{GRAPH_BASE}/me/people?$search={encoded}&$top={TOP}&$select=displayName,scoredEmailAddresses"
    )
}

/// Builds the `/users` search URL for `typed`.
pub fn users_url(typed: &str) -> String {
    let term = format!(
        "{} OR {}",
        quoted(&format!("displayName:{typed}")),
        quoted(&format!("mail:{typed}"))
    );
    let encoded = percent_encode(&term);
    format!("{GRAPH_BASE}/users?$search={encoded}&$select=displayName,mail&$top={TOP}")
}

/// Validates and builds a directory [`Suggestion`] from `(name, address)`.
pub fn suggestion(name: &str, address: &str) -> Option<Suggestion> {
    let addr = address.trim();
    if !addr.contains('@') || addr.contains(['\r', '\n', ' ']) {
        return None;
    }
    let trimmed_name = name.trim();
    Some(Suggestion {
        name: if trimmed_name.is_empty() {
            addr.to_string()
        } else {
            trimmed_name.to_string()
        },
        email: addr.to_string(),
        from_contacts: true,
        from_directory: true,
        score: 0,
        own: false,
        group: None,
    })
}

/// Parses a `/me/people` JSON response into `(suggestions, raw_value_count)`.
pub fn parse_people(body: &serde_json::Value) -> (Vec<Suggestion>, usize) {
    let Some(items) = body.get("value").and_then(|v| v.as_array()) else {
        return (Vec::new(), 0);
    };
    let mut out = Vec::new();
    for item in items {
        let name = item
            .get("displayName")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let Some(addrs) = item.get("scoredEmailAddresses").and_then(|v| v.as_array()) else {
            continue;
        };
        for entry in addrs {
            if let Some(addr) = entry.get("address").and_then(|v| v.as_str()) {
                if let Some(s) = suggestion(name, addr) {
                    out.push(s);
                }
            }
        }
    }
    (out, items.len())
}

/// Parses a `/users` JSON response into `(suggestions, raw_value_count)`.
pub fn parse_users(body: &serde_json::Value) -> (Vec<Suggestion>, usize) {
    let Some(items) = body.get("value").and_then(|v| v.as_array()) else {
        return (Vec::new(), 0);
    };
    let mut out = Vec::new();
    for item in items {
        let name = item
            .get("displayName")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if let Some(mail) = item.get("mail").and_then(|v| v.as_str()) {
            if let Some(s) = suggestion(name, mail) {
                out.push(s);
            }
        }
    }
    (out, items.len())
}

/// Merges `more` into `into` deduplicating case-insensitively by email while preserving order
/// and upgrading bare-email names when a display name becomes available.
pub fn merge(into: &mut Vec<Suggestion>, more: Vec<Suggestion>) {
    for s in more {
        if let Some(existing) = into
            .iter_mut()
            .find(|t| t.email.eq_ignore_ascii_case(&s.email))
        {
            if existing.name == existing.email && s.name != s.email {
                existing.name = s.name;
            }
        } else {
            into.push(s);
        }
    }
}

/// Returns `true` when every whitespace-separated word of `query_lower` appears in
/// `s.name` or `s.email` (case-insensitive).
pub fn still_matches(s: &Suggestion, query_lower: &str) -> bool {
    let name_lower = s.name.to_lowercase();
    let email_lower = s.email.to_lowercase();
    query_lower
        .split_whitespace()
        .all(|word| name_lower.contains(word) || email_lower.contains(word))
}

/// Classifies an error HTTP status code and optional JSON body from Microsoft Graph.
pub fn status_failure(code: u16, body: &str) -> Failure {
    if matches!(code, 403 | 404) {
        return Failure::Refused;
    }
    if code == 400 {
        let (err_code, err_msg) = serde_json::from_str::<serde_json::Value>(body)
            .ok()
            .map(|v| {
                let err = v.get("error");
                let c = err
                    .and_then(|e| e.get("code"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let m = err
                    .and_then(|e| e.get("message"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                (c, m)
            })
            .unwrap_or_default();
        if err_code.is_empty() && err_msg.is_empty() {
            return Failure::Refused;
        }
    }
    Failure::Failed
}

enum FetchOutcome {
    Ok(serde_json::Value),
    Unauthorized,
    Throttled(Duration),
    Err(Failure),
}

fn fetch_endpoint(
    agent: &ureq::Agent,
    endpoint: Endpoint,
    typed: &str,
    token: &str,
) -> FetchOutcome {
    let url = match endpoint {
        Endpoint::People => people_url(typed),
        Endpoint::Users => users_url(typed),
    };
    let mut req = agent
        .get(&url)
        .set("Authorization", &format!("Bearer {token}"));
    if endpoint == Endpoint::Users {
        req = req.set("ConsistencyLevel", "eventual");
    }
    match req.call() {
        Ok(resp) => match resp.into_json::<serde_json::Value>() {
            Ok(json) => FetchOutcome::Ok(json),
            Err(_) => FetchOutcome::Err(Failure::Failed),
        },
        Err(ureq::Error::Status(401, _)) => FetchOutcome::Unauthorized,
        Err(ureq::Error::Status(429, resp)) => {
            let secs = resp
                .header("Retry-After")
                .and_then(|h| h.trim().parse::<u64>().ok())
                .map(Duration::from_secs)
                .unwrap_or(DEFAULT_RETRY_AFTER);
            FetchOutcome::Throttled(secs)
        }
        Err(ureq::Error::Status(code, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            FetchOutcome::Err(status_failure(code, &body))
        }
        Err(ureq::Error::Transport(_)) => FetchOutcome::Err(Failure::Failed),
    }
}

/// Searches Microsoft Graph directories across all eligible `accounts` using injected OAuth
/// token fetch and invalidation callbacks.
pub fn search_with<FToken, FForget>(
    typed: &str,
    accounts: &[AccountConfig],
    mut get_token: FToken,
    mut forget_token: FForget,
) -> Vec<Suggestion>
where
    FToken: FnMut(&AccountConfig) -> Option<String>,
    FForget: FnMut(&AccountConfig),
{
    let query = typed.trim();
    if query.chars().count() < MIN_QUERY || query.len() > MAX_QUERY_BYTES {
        return Vec::new();
    }
    let query_lower = query.to_lowercase();
    let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).build();
    let mut combined = Vec::new();

    for account in accounts {
        if !usable(account) {
            continue;
        }
        let now = Instant::now();
        {
            let mut st = global_state().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = st.recall(&account.email, &query_lower, now) {
                merge(&mut combined, cached);
                continue;
            }
            if st.is_paused(&account.email, now) {
                continue;
            }
        }

        let Some(mut token) = get_token(account) else {
            continue;
        };

        let mut found = Vec::new();
        let mut complete = true;
        let mut keep = true;

        for endpoint in [Endpoint::People, Endpoint::Users] {
            if endpoint == Endpoint::Users && found.len() >= TOP {
                complete = false;
                break;
            }
            let refused = {
                let st = global_state().lock().unwrap_or_else(|e| e.into_inner());
                st.is_refused(&account.email, endpoint)
            };
            if refused {
                complete = false;
                continue;
            }

            let mut outcome = fetch_endpoint(&agent, endpoint, query, &token);
            if matches!(outcome, FetchOutcome::Unauthorized) {
                forget_token(account);
                if let Some(fresh) = get_token(account) {
                    token = fresh;
                    outcome = fetch_endpoint(&agent, endpoint, query, &token);
                } else {
                    complete = false;
                    keep = false;
                    break;
                }
            }

            match outcome {
                FetchOutcome::Ok(json) => {
                    let (parsed, raw_count) = match endpoint {
                        Endpoint::People => parse_people(&json),
                        Endpoint::Users => parse_users(&json),
                    };
                    if raw_count >= TOP {
                        complete = false;
                    }
                    merge(&mut found, parsed);
                }
                FetchOutcome::Throttled(wait) => {
                    let mut st = global_state().lock().unwrap_or_else(|e| e.into_inner());
                    st.pause_until(&account.email, Instant::now() + wait);
                    complete = false;
                    keep = false;
                    break;
                }
                FetchOutcome::Err(Failure::Refused) => {
                    let mut st = global_state().lock().unwrap_or_else(|e| e.into_inner());
                    st.mark_refused(&account.email, endpoint);
                    complete = false;
                }
                FetchOutcome::Unauthorized | FetchOutcome::Err(Failure::Failed) => {
                    complete = false;
                    keep = false;
                }
            }
        }

        if keep {
            let mut st = global_state().lock().unwrap_or_else(|e| e.into_inner());
            st.remember(
                &account.email,
                &query_lower,
                found.clone(),
                complete,
                Instant::now(),
            );
        }
        merge(&mut combined, found);
    }

    combined
}
