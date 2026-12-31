// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure CardDAV EDS collection account model, URL parsing, `.source` INI serialization,
//! status classification, and sync-book selection.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crate::contact_sources::book_used;
use crate::keyfile::KeyFile;
use crate::registry::book_uid_active;

/// Minimum interval between automatic CardDAV book refreshes.
pub const SYNC_AFTER: Duration = Duration::from_secs(5 * 60);

/// Grace period before reporting `NeedsPassword` while a newly saved account signs in.
pub const SIGN_IN_GRACE: Duration = Duration::from_secs(6);

/// Parsed CardDAV server URL components.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerUrl {
    pub url: String,
    pub host: String,
    pub port: u16,
    pub tls: bool,
}

/// Errors produced by [`parse_url`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlError {
    Empty,
    NotAServer(String),
    BadScheme,
}

impl std::fmt::Display for UrlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "Enter the server's address."),
            Self::NotAServer(text) => write!(f, "“{text}” is not a server address."),
            Self::BadScheme => write!(f, "The address starts with https:// or http://."),
        }
    }
}

impl std::error::Error for UrlError {}

/// Parses a user-entered CardDAV URL, defaulting bare hostnames to `https://`.
pub fn parse_url(text: &str) -> Result<ServerUrl, UrlError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(UrlError::Empty);
    }
    let normalized = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let (scheme, rest) = normalized
        .split_once("://")
        .ok_or_else(|| UrlError::NotAServer(trimmed.to_string()))?;

    let (tls, default_port) = if scheme.eq_ignore_ascii_case("https") {
        (true, 443u16)
    } else if scheme.eq_ignore_ascii_case("http") {
        (false, 80u16)
    } else {
        return Err(UrlError::BadScheme);
    };

    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, hp)| hp)
        .unwrap_or(authority);
    if host_port.is_empty() || host_port.chars().any(char::is_whitespace) {
        return Err(UrlError::NotAServer(trimmed.to_string()));
    }

    let (host, port) = if let Some(after_bracket) = host_port.strip_prefix('[') {
        let Some((ipv6, tail)) = after_bracket.split_once(']') else {
            return Err(UrlError::NotAServer(trimmed.to_string()));
        };
        if ipv6.is_empty() {
            return Err(UrlError::NotAServer(trimmed.to_string()));
        }
        let port = if tail.is_empty() {
            default_port
        } else if let Some(p_str) = tail.strip_prefix(':') {
            let p: u16 = p_str
                .parse()
                .map_err(|_| UrlError::NotAServer(trimmed.to_string()))?;
            if p == 0 {
                return Err(UrlError::NotAServer(trimmed.to_string()));
            }
            p
        } else {
            return Err(UrlError::NotAServer(trimmed.to_string()));
        };
        (ipv6.to_string(), port)
    } else if let Some((h, p_str)) = host_port.rsplit_once(':') {
        if h.is_empty() || h.contains(':') {
            return Err(UrlError::NotAServer(trimmed.to_string()));
        }
        let p: u16 = p_str
            .parse()
            .map_err(|_| UrlError::NotAServer(trimmed.to_string()))?;
        if p == 0 {
            return Err(UrlError::NotAServer(trimmed.to_string()));
        }
        (h.to_string(), p)
    } else {
        (host_port.to_string(), default_port)
    };

    if host.is_empty() || host.contains(['\\', ' ', '\t']) {
        return Err(UrlError::NotAServer(trimmed.to_string()));
    }

    Ok(ServerUrl {
        url: normalized,
        host,
        port,
        tls,
    })
}

/// Connection status reported for a CardDAV account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Connected,
    Connecting,
    NeedsPassword,
    Rejected,
    Failed(String),
}

/// Localized messages used to build user-facing [`Status`] text.
#[derive(Debug, Clone, Copy)]
pub struct StatusStrings<'a> {
    pub needs_password: &'a str,
    pub rejected: &'a str,
    pub ssl_failed: &'a str,
    pub ssl_failed_detail: &'a str,
    pub connect_failed: &'a str,
}

impl Default for StatusStrings<'static> {
    fn default() -> Self {
        Self {
            needs_password: "Enter the password to sign in.",
            rejected: "The server did not accept the user name or password.",
            ssl_failed: "The server's certificate could not be verified.",
            ssl_failed_detail: "The server's certificate could not be verified: {error}",
            connect_failed: "Could not connect to the server.",
        }
    }
}

impl Status {
    /// Returns a human-readable error message when the status represents a problem.
    pub fn problem_with(&self, strings: StatusStrings<'_>) -> Option<String> {
        match self {
            Self::Connected | Self::Connecting => None,
            Self::NeedsPassword => Some(strings.needs_password.to_string()),
            Self::Rejected => Some(strings.rejected.to_string()),
            Self::Failed(msg) => Some(msg.clone()),
        }
    }

    /// Returns a default English problem message when the status represents a problem.
    pub fn problem(&self) -> Option<String> {
        self.problem_with(StatusStrings::default())
    }

    /// Returns either the problem message or `looking` when currently connecting.
    pub(crate) fn problem_or_looking(&self, looking: &str) -> Option<String> {
        match self {
            Self::Connecting => Some(looking.to_string()),
            other => other.problem(),
        }
    }
}

/// Classifies an EDS CardDAV source's connection status from its last credentials result,
/// `ConnectionStatus` property, keyring presence, and discovered child book list.
pub fn classify_status(
    reason: &str,
    message: &str,
    connection_status: &str,
    has_password: bool,
    has_books: bool,
    strings: StatusStrings<'_>,
) -> Status {
    let trimmed_msg = message.trim();
    match reason {
        "rejected" => Status::Rejected,
        "required" => {
            if has_password {
                Status::Connecting
            } else {
                Status::NeedsPassword
            }
        }
        "ssl_failed" => {
            if trimmed_msg.is_empty() {
                Status::Failed(strings.ssl_failed.to_string())
            } else {
                Status::Failed(strings.ssl_failed_detail.replace("{error}", trimmed_msg))
            }
        }
        "error" => {
            if trimmed_msg.is_empty() {
                Status::Failed(strings.connect_failed.to_string())
            } else {
                Status::Failed(trimmed_msg.to_string())
            }
        }
        _ => {
            if connection_status == "connecting" || !has_books {
                Status::Connecting
            } else {
                Status::Connected
            }
        }
    }
}

/// An EDS-backed CardDAV collection account.
#[derive(Debug, Clone)]
pub struct Account {
    pub uid: String,
    pub name: String,
    pub url: String,
    pub user: String,
    pub enabled: bool,
    pub books: Vec<String>,
    pub path: String,
    pub data: String,
}

impl Account {
    /// Creates an empty, enabled CardDAV account template.
    pub fn empty() -> Self {
        Self {
            uid: String::new(),
            name: String::new(),
            url: String::new(),
            user: String::new(),
            enabled: true,
            books: Vec::new(),
            path: String::new(),
            data: String::new(),
        }
    }

    /// Display title: explicit name, else `user@host`, else `host`, else raw `url`.
    pub fn title(&self) -> String {
        let trimmed_name = self.name.trim();
        if !trimmed_name.is_empty() {
            return trimmed_name.to_string();
        }
        if let Ok(parsed) = parse_url(&self.url) {
            let user = self.user.trim();
            if !user.is_empty() {
                return format!("{user}@{}", parsed.host);
            }
            return parsed.host;
        }
        self.url.trim().to_string()
    }

    /// Parses an EDS `.source` payload into a CardDAV [`Account`].
    /// Accepts ONLY `[Collection] BackendName == "webdav"` without `[GNOME Online Accounts]`.
    pub fn from_source(uid: &str, path: &str, data: &str, books: Vec<String>) -> Option<Self> {
        let kf = KeyFile::parse(data).ok()?;
        if kf.has_group("GNOME Online Accounts") {
            return None;
        }
        if kf.non_empty("Collection", "BackendName").as_deref() != Some("webdav") {
            return None;
        }
        let name = kf
            .non_empty("Data Source", "DisplayName")
            .unwrap_or_default();
        let enabled = kf.boolean("Data Source", "Enabled").unwrap_or(true);
        let url = kf
            .non_empty("Collection", "ContactsUrl")
            .or_else(|| {
                let host = kf.non_empty("Authentication", "Host")?;
                let tls = kf.non_empty("Security", "Method").as_deref() != Some("none");
                let scheme = if tls { "https" } else { "http" };
                let port = kf.integer("Authentication", "Port");
                match (tls, port) {
                    (true, Some(443) | None) | (false, Some(80) | None) => {
                        Some(format!("{scheme}://{host}"))
                    }
                    (_, Some(p)) if p > 0 => Some(format!("{scheme}://{host}:{p}")),
                    _ => Some(format!("{scheme}://{host}")),
                }
            })
            .unwrap_or_default();
        let user = kf
            .non_empty("Authentication", "User")
            .or_else(|| kf.non_empty("Collection", "Identity"))
            .unwrap_or_default();

        Some(Self {
            uid: uid.to_string(),
            name,
            url,
            user,
            enabled,
            books,
            path: path.to_string(),
            data: data.to_string(),
        })
    }

    /// Serializes this account into an EDS `.source` keyfile, preserving unrelated groups/keys.
    pub fn to_source(&self, server: &ServerUrl) -> String {
        let mut kf = KeyFile::parse_lossy(&self.data);
        let fresh = self.data.is_empty();
        let user = self.user.trim();

        kf.set_string("Data Source", "DisplayName", &self.title());
        kf.set_boolean("Data Source", "Enabled", self.enabled);
        if fresh {
            kf.set_string("Data Source", "Parent", "");
            kf.set_boolean("Collection", "CalendarEnabled", false);
            kf.set_boolean("Collection", "MailEnabled", false);
            kf.set_string("Collection", "CalendarUrl", "");
        }
        kf.set_string("Collection", "BackendName", "webdav");
        kf.set_boolean("Collection", "ContactsEnabled", true);
        kf.set_string("Collection", "Identity", user);
        kf.set_string("Collection", "ContactsUrl", &server.url);

        if fresh {
            kf.set_boolean("Authentication", "RememberPassword", true);
        }
        kf.set_string("Authentication", "Host", &server.host);
        kf.set_integer("Authentication", "Port", i32::from(server.port));
        kf.set_string("Authentication", "User", user);
        kf.set_string("Authentication", "Method", "plain/password");

        kf.set_string(
            "Security",
            "Method",
            if server.tls { "tls" } else { "none" },
        );

        kf.to_data()
    }
}

/// Selects UIDs of enabled remote (non-local, non-LDAP) EDS address books eligible for refresh.
pub fn server_books(sources: &HashMap<String, String>, off: &HashSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    for (uid, data) in sources {
        if !book_uid_active(uid, sources) || !book_used(uid, sources, off) {
            continue;
        }
        let kf = KeyFile::parse_lossy(data);
        let Some(backend) = kf.non_empty("Address Book", "BackendName") else {
            continue;
        };
        if matches!(backend.as_str(), "local" | "ldap") {
            continue;
        }
        out.push(uid.clone());
    }
    out.sort();
    out
}

/// Returns `true` when `await_books` should stop polling for a CardDAV account.
pub fn is_settled(status: &Status, has_books: bool, signing_in: bool, grace_over: bool) -> bool {
    match status {
        Status::Rejected | Status::Failed(_) => true,
        Status::NeedsPassword => grace_over,
        Status::Connected | Status::Connecting => has_books && (!signing_in || grace_over),
    }
}
