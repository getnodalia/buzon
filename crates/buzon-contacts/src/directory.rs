// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure LDAP directory model, server-string parsing, EDS `.source` INI serialization (including
//! legacy `SecurityMethod` migration), S-expression query builder, vCard-to-suggestion extraction,
//! error classification, and failure cooldown / enabled-list caching.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::details::{parse_vcard_fields_with, ContactDetails};
use crate::edit::sexpr_escape;
use crate::keyfile::KeyFile;
use crate::vcard::{
    property_name, split_vcard_line, unescape_vcard_text, unfold_vcard, vcard_photo_with,
};
use crate::Suggestion;

/// Minimum character count required before querying remote directories.
pub const MIN_QUERY: usize = 3;

/// Maximum query byte length sent to remote directories.
pub const MAX_QUERY_BYTES: usize = 128;

/// Cooldown after a directory error before retrying automatic searches.
pub const RETRY_AFTER: Duration = Duration::from_secs(30);

/// Cache TTL for the list of enabled LDAP directories.
pub const LIST_FRESH: Duration = Duration::from_secs(5);

/// Wait window before reporting `required` while EDS retries credentials.
pub const EDS_SIGN_IN: Duration = Duration::from_secs(4);

/// Transport security mode for an LDAP directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    StartTls,
    Ldaps,
    None,
}

impl Security {
    /// Default TCP port for this transport security mode.
    pub fn default_port(self) -> u16 {
        match self {
            Self::Ldaps => 636,
            Self::StartTls | Self::None => 389,
        }
    }

    /// EDS `[Security] Method` string representation.
    pub fn as_key(self) -> &'static str {
        match self {
            Self::StartTls => "starttls",
            Self::Ldaps => "ldaps",
            Self::None => "none",
        }
    }

    /// Parses an EDS security method key, defaulting unknown values to `StartTls`.
    pub fn from_key(key: &str) -> Self {
        match key.trim().to_ascii_lowercase().as_str() {
            "ldaps" | "ssl" => Self::Ldaps,
            "none" => Self::None,
            _ => Self::StartTls,
        }
    }
}

/// An EDS-backed LDAP directory configuration.
#[derive(Debug, Clone)]
pub struct Directory {
    pub uid: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub security: Security,
    pub base_dn: String,
    pub subtree: bool,
    pub bind_dn: String,
    pub enabled: bool,
    pub path: String,
    pub data: String,
}

impl Directory {
    /// Creates an empty, enabled LDAP directory template (`StartTls`, port `389`, `subtree = true`).
    pub fn empty() -> Self {
        Self {
            uid: String::new(),
            name: String::new(),
            host: String::new(),
            port: Security::StartTls.default_port(),
            security: Security::StartTls,
            base_dn: String::new(),
            subtree: true,
            bind_dn: String::new(),
            enabled: true,
            path: String::new(),
            data: String::new(),
        }
    }

    /// Display title: explicit `name`, else `host`.
    pub fn title(&self) -> String {
        let trimmed = self.name.trim();
        if !trimmed.is_empty() {
            trimmed.to_string()
        } else {
            self.host.trim().to_string()
        }
    }

    /// Parses an EDS `.source` payload into an LDAP [`Directory`].
    pub fn from_source(uid: &str, path: &str, data: &str) -> Option<Self> {
        let kf = KeyFile::parse(data).ok()?;
        if kf.non_empty("Address Book", "BackendName").as_deref() != Some("ldap") {
            return None;
        }
        let name = kf
            .non_empty("Data Source", "DisplayName")
            .unwrap_or_default();
        let enabled = kf.boolean("Data Source", "Enabled").unwrap_or(true);
        let host = kf.non_empty("Authentication", "Host").unwrap_or_default();
        let sec_str = kf
            .non_empty("Security", "Method")
            .or_else(|| kf.non_empty("LDAP Backend", "SecurityMethod"))
            .unwrap_or_else(|| "starttls".into());
        let security = Security::from_key(&sec_str);
        let port = kf
            .integer("Authentication", "Port")
            .and_then(|p| u16::try_from(p).ok())
            .filter(|&p| p > 0)
            .unwrap_or_else(|| security.default_port());
        let base_dn = kf.non_empty("LDAP Backend", "RootDn").unwrap_or_default();
        let subtree = kf
            .non_empty("LDAP Backend", "Scope")
            .map(|s| !s.eq_ignore_ascii_case("onelevel"))
            .unwrap_or(true);
        let auth_method = kf.non_empty("Authentication", "Method").unwrap_or_default();
        let bind_dn = if auth_method.eq_ignore_ascii_case("none") {
            String::new()
        } else {
            kf.non_empty("Authentication", "User").unwrap_or_default()
        };

        Some(Self {
            uid: uid.to_string(),
            name,
            host,
            port,
            security,
            base_dn,
            subtree,
            bind_dn,
            enabled,
            path: path.to_string(),
            data: data.to_string(),
        })
    }

    /// Returns `true` when this source still uses the legacy `[LDAP Backend] SecurityMethod` key
    /// without `[Security] Method`.
    pub fn wants_security_moved(&self) -> bool {
        let Ok(kf) = KeyFile::parse(&self.data) else {
            return false;
        };
        kf.has_key("LDAP Backend", "SecurityMethod") && !kf.has_key("Security", "Method")
    }

    /// Serializes this directory into an EDS `.source` keyfile, preserving unrelated groups/keys
    /// and removing any legacy `[LDAP Backend] SecurityMethod`.
    pub fn to_source(&self) -> String {
        let mut kf = KeyFile::parse_lossy(&self.data);
        let fresh = self.data.is_empty();
        let (clean_host, _, _) = parse_server(&self.host);
        let bind = self.bind_dn.trim();

        kf.set_string("Data Source", "DisplayName", &self.title());
        kf.set_boolean("Data Source", "Enabled", self.enabled);
        if fresh {
            kf.set_string("Data Source", "Parent", "ldap-stub");
            kf.set_boolean("Offline", "StaySynchronized", false);
            kf.set_integer("LDAP Backend", "Limit", 100);
            kf.set_boolean("LDAP Backend", "CanBrowse", false);
        }

        kf.set_string("LDAP Backend", "RootDn", self.base_dn.trim());
        kf.set_string(
            "LDAP Backend",
            "Scope",
            if self.subtree { "subtree" } else { "onelevel" },
        );
        kf.remove_key("LDAP Backend", "SecurityMethod");

        if fresh {
            kf.set_boolean("Authentication", "RememberPassword", true);
        }
        kf.set_string("Authentication", "Host", &clean_host);
        kf.set_integer("Authentication", "Port", i32::from(self.port));
        kf.set_string("Authentication", "User", bind);
        let auth_method = if bind.is_empty() {
            "none"
        } else if kf.non_empty("Authentication", "Method").as_deref() == Some("ldap/simple-email") {
            "ldap/simple-email"
        } else {
            "ldap/simple-binddn"
        };
        kf.set_string("Authentication", "Method", auth_method);

        kf.set_string("Address Book", "BackendName", "ldap");
        kf.set_string("Security", "Method", self.security.as_key());

        kf.to_data()
    }
}

/// Failure report for a single LDAP directory search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryFailure {
    pub uid: String,
    pub name: String,
    pub message: String,
}

impl DirectoryFailure {
    /// Human-readable single-line failure summary.
    pub fn text(&self) -> String {
        if self.name.is_empty() {
            self.message.clone()
        } else {
            format!("{}: {}", self.name, self.message)
        }
    }
}

/// Parses a user-entered LDAP server string (`ldaps://host:636/dc=...`, `ldap://host`,
/// `[::1]:636`, `::1`, `host:389`, or bare `host`) into `(host, optional_security, optional_port)`.
pub fn parse_server(text: &str) -> (String, Option<Security>, Option<u16>) {
    let trimmed = text.trim();
    let (rest, security) = if trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("ldaps://") {
        (&trimmed[8..], Some(Security::Ldaps))
    } else if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("ldap://") {
        (&trimmed[7..], None)
    } else {
        (trimmed, None)
    };

    let authority = rest.split(['/', '?']).next().unwrap_or("");
    if let Some(after_open) = authority.strip_prefix('[') {
        if let Some((ipv6, tail)) = after_open.split_once(']') {
            let port = tail
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .filter(|&p| p > 0);
            return (ipv6.to_string(), security, port);
        }
    }

    // Bare IPv6 address (contains multiple colons without brackets)
    if authority.matches(':').count() > 1 {
        return (authority.to_string(), security, None);
    }

    if let Some((host, port_str)) = authority.rsplit_once(':') {
        let port = port_str.parse::<u16>().ok().filter(|&p| p > 0);
        return (host.to_string(), security, port);
    }

    (authority.to_string(), security, None)
}

/// Quotes and escapes a string literal for Evolution Data Server S-expressions.
pub fn sexp_str(s: &str) -> String {
    format!("\"{}\"", sexpr_escape(s))
}

/// Builds the Evolution Data Server S-expression search query for `typed`.
pub fn search_sexp(typed: &str) -> String {
    let q = sexp_str(typed);
    format!(
        "(or (contains \"full_name\" {q}) (contains \"email\" {q}) (beginswith \"full_name\" {q}) (beginswith \"nickname\" {q}) (beginswith \"file_as\" {q}))"
    )
}

/// Extracts one [`Suggestion`] per valid `EMAIL` line in a directory vCard.
pub fn suggestions_from_vcard(card: &str) -> Vec<Suggestion> {
    let unfolded = unfold_vcard(card);
    let mut name = String::new();
    let mut emails: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for raw_line in unfolded.lines() {
        let line = raw_line.trim_end_matches('\r');
        let Some((prop, raw_val)) = split_vcard_line(line) else {
            continue;
        };
        let prop_name = property_name(prop).trim();
        if prop_name.eq_ignore_ascii_case("FN") && name.is_empty() {
            let val = unescape_vcard_text(raw_val.trim());
            if !val.trim().is_empty() {
                name = val.trim().to_string();
            }
        } else if prop_name.eq_ignore_ascii_case("EMAIL") {
            let val = unescape_vcard_text(raw_val.trim());
            let email = val.trim();
            if email.contains('@')
                && !email.contains('\r')
                && !email.contains('\n')
                && seen.insert(email.to_lowercase())
            {
                emails.push(email.to_string());
            }
        }
    }

    emails
        .into_iter()
        .map(|email| Suggestion {
            name: if name.is_empty() {
                email.clone()
            } else {
                name.clone()
            },
            email,
            from_contacts: true,
            from_directory: true,
            score: 0,
            own: false,
            group: None,
        })
        .collect()
}

/// Converts raw LDAP vCards into read-only [`ContactDetails`] (no `file://` photo access,
/// empty `eds_uid`, sorted by `name.to_lowercase()`, truncated to `limit`).
pub fn contacts_from_vcards<F>(
    dir: &Directory,
    vcards: &[String],
    limit: usize,
    mut format_birthday: F,
) -> Vec<ContactDetails>
where
    F: FnMut(&str) -> String,
{
    let book_name = dir.title();
    let mut found: Vec<ContactDetails> = vcards
        .iter()
        .filter_map(|card| {
            let mut details = parse_vcard_fields_with(card, &mut format_birthday)?;
            if details.is_group() {
                return None;
            }
            details.photo = vcard_photo_with(card, false);
            details.book_uid = dir.uid.clone();
            details.book_name = book_name.clone();
            details.eds_uid.clear();
            details.raw_vcard = card.clone();
            Some(details)
        })
        .collect();
    found.sort_by_key(|a| a.name.to_lowercase());
    found.truncate(limit);
    found
}

/// Localized templates passed into [`connect_error`].
#[derive(Debug, Clone, Copy)]
pub struct ErrorStrings<'a> {
    pub needs_sign_in: &'a str,
    pub needs_password: &'a str,
    pub rejected: &'a str,
    pub ssl_failed: &'a str,
    pub ssl_failed_detail: &'a str,
    pub offline_ldaps: &'a str,
    pub offline_plain: &'a str,
    pub starttls_failed: &'a str,
    pub unreachable: &'a str,
    pub did_not_answer: &'a str,
}

impl Default for ErrorStrings<'static> {
    fn default() -> Self {
        Self {
            needs_sign_in: "The directory cannot be searched without signing in. Add a sign-in to it in Settings → Contacts.",
            needs_password: "The directory needs a password. Add it in Settings → Contacts.",
            rejected: "The directory did not accept the password.",
            ssl_failed: "The directory's certificate could not be verified.",
            ssl_failed_detail: "The directory's certificate could not be verified: {error}",
            offline_ldaps: "Could not connect to {server} over TLS. Check the server, the port and that it takes LDAPS.",
            offline_plain: "Could not connect to {server}. Check the server and the port.",
            starttls_failed: "Could not start StartTLS with {server}: the server does not offer it, or its certificate is not trusted.",
            unreachable: "Could not reach {server}. Check the server's name and the network.",
            did_not_answer: "{name} did not answer: {error}",
        }
    }
}

/// Maps EDS credential-failure details and raw errors into a localized user-facing message.
pub fn connect_error(
    dir: &Directory,
    reason: &str,
    detail: &str,
    fallback_error: &str,
    strings: ErrorStrings<'_>,
) -> String {
    let detail = detail.trim();
    let server = if dir.host.trim().is_empty() {
        dir.title()
    } else {
        dir.host.trim().to_string()
    };

    match reason {
        "required" => {
            if dir.bind_dn.trim().is_empty() {
                strings.needs_sign_in.to_string()
            } else {
                strings.needs_password.to_string()
            }
        }
        "rejected" => strings.rejected.to_string(),
        "ssl_failed" => {
            if detail.is_empty() {
                strings.ssl_failed.to_string()
            } else {
                strings.ssl_failed_detail.replace("{error}", detail)
            }
        }
        _ if detail == "Repository offline" => {
            if dir.security == Security::Ldaps {
                strings.offline_ldaps.replace("{server}", &server)
            } else {
                strings.offline_plain.replace("{server}", &server)
            }
        }
        _ if detail == "TLS not available" => strings.starttls_failed.replace("{server}", &server),
        _ if !detail.is_empty() => detail.to_string(),
        _ if fallback_error.contains("Offline unavailable") => {
            strings.unreachable.replace("{server}", &server)
        }
        _ => strings
            .did_not_answer
            .replace("{name}", &dir.title())
            .replace("{error}", fallback_error.trim()),
    }
}

/// Returns `true` when an EDS D-Bus error indicates the opened book object went stale.
pub fn is_stale_book_error(err: &str) -> bool {
    err.contains("UnknownObject") || err.contains("ServiceUnknown") || err.contains("NoReply")
}

/// Process-wide directory cooldown, enabled-list cache, and per-directory mutex coordination.
#[derive(Default)]
pub struct DirectoryState {
    cached_list: Mutex<Option<(Instant, Vec<Directory>)>>,
    failures: Mutex<HashMap<String, (Instant, String)>>,
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

static STATE: OnceLock<DirectoryState> = OnceLock::new();

/// Accessor for the process-wide LDAP directory runtime state.
pub fn state() -> &'static DirectoryState {
    STATE.get_or_init(DirectoryState::default)
}

impl DirectoryState {
    /// Invalidates the cached list of enabled directories.
    pub fn list_changed(&self) {
        if let Ok(mut guard) = self.cached_list.lock() {
            *guard = None;
        }
    }

    /// Returns cached enabled directories if still within `LIST_FRESH`, otherwise calls `load`.
    pub fn enabled_with<F>(&self, load: F) -> Vec<Directory>
    where
        F: FnOnce() -> Vec<Directory>,
    {
        if let Ok(guard) = self.cached_list.lock() {
            if let Some((at, dirs)) = guard.as_ref() {
                if at.elapsed() < LIST_FRESH {
                    return dirs.clone();
                }
            }
        }
        let fresh = load();
        if let Ok(mut guard) = self.cached_list.lock() {
            *guard = Some((Instant::now(), fresh.clone()));
        }
        fresh
    }

    /// Records a directory failure for cooldown tracking.
    pub fn record_failure(&self, uid: &str, message: String) {
        if let Ok(mut guard) = self.failures.lock() {
            guard.insert(uid.to_string(), (Instant::now(), message));
        }
    }

    /// Clears any recorded failure for `uid`.
    pub fn clear_failure(&self, uid: &str) {
        if let Ok(mut guard) = self.failures.lock() {
            guard.remove(uid);
        }
    }

    /// Returns the last recorded failure message for `uid`, if still within `RETRY_AFTER`.
    pub fn resting(&self, uid: &str) -> Option<String> {
        let guard = self.failures.lock().ok()?;
        let (at, msg) = guard.get(uid)?;
        if at.elapsed() < RETRY_AFTER {
            Some(msg.clone())
        } else {
            None
        }
    }

    /// Returns the last recorded error message for `uid` (regardless of cooldown expiry).
    pub fn last_error(&self, uid: &str) -> Option<String> {
        self.failures
            .lock()
            .ok()?
            .get(uid)
            .map(|(_, msg)| msg.clone())
    }

    /// Returns a per-directory mutex used to serialize concurrent lookups to the same LDAP server.
    pub fn dir_lock(&self, uid: &str) -> Arc<Mutex<()>> {
        let mut guard = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .entry(uid.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }
}
