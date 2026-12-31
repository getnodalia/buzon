// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Account configuration schema, migrations, identity formatting, and TOML persistence (`accounts.toml`).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use serde::de::value::StrDeserializer;
use serde::{Deserialize, Deserializer, Serialize};

use crate::prefs::{OfflineMail, ReplyCopies};
use crate::sections::FolderSort;
use crate::{config_file, data_base, default_on, is_false, is_true, is_zero, write_private};

/// Reserved `email` identifier for the local "On This Computer" mailbox account.
pub const LOCAL_ACCOUNT: &str = "local";

fn default_imap_port() -> u16 {
    993
}

fn default_smtp_port() -> u16 {
    587
}

fn is_default_smtp_port(port: &u16) -> bool {
    *port == 587
}

/// Mail transport protocol for an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    #[default]
    Imap,
    Pop3,
    Graph,
    Jmap,
    Local,
}

fn known_protocol<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Protocol, D::Error> {
    let name = String::deserialize(deserializer)?;
    match Protocol::deserialize(StrDeserializer::<D::Error>::new(&name)) {
        Ok(proto) => Ok(proto),
        Err(_) => {
            tracing::warn!("unknown account protocol {name:?}, read as IMAP");
            Ok(Protocol::Imap)
        }
    }
}

/// Per-account TLS / STARTTLS / SMTP authentication overrides.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ServerSecurity {
    #[serde(default)]
    pub imap_starttls: bool,
    #[serde(default)]
    pub smtp_starttls: bool,
    #[serde(default)]
    pub imap_accept_invalid_certs: bool,
    #[serde(default)]
    pub smtp_accept_invalid_certs: bool,
    #[serde(default)]
    pub smtp_no_auth: bool,
}

/// Named HTML signature with optional display-name override.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct NamedSignature {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sender_name: String,
    pub html: String,
}

impl NamedSignature {
    /// Format `identity` using this signature's `sender_name` override when non-empty.
    pub fn sender_from(&self, identity: &str) -> String {
        sender_identity(identity, &self.sender_name)
    }
}

/// Send-as alias configuration, optionally with its own SMTP server.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AliasConfig {
    pub identity: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub smtp_host: String,
    #[serde(
        default = "default_smtp_port",
        skip_serializing_if = "is_default_smtp_port"
    )]
    pub smtp_port: u16,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub smtp_username: String,
    #[serde(default, skip_serializing)]
    pub smtp_password: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub server_saves_sent: bool,
}

impl Default for AliasConfig {
    fn default() -> Self {
        Self {
            identity: String::new(),
            smtp_host: String::new(),
            smtp_port: 587,
            smtp_username: String::new(),
            smtp_password: String::new(),
            server_saves_sent: false,
        }
    }
}

impl AliasConfig {
    /// Bare email address parsed out of `identity`.
    pub fn address(&self) -> String {
        split_identity(&self.identity).1
    }

    /// True when this alias overrides the account's SMTP server.
    pub fn has_own_smtp(&self) -> bool {
        !self.smtp_host.trim().is_empty()
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AliasEntry {
    Plain(String),
    Full(AliasConfig),
}

fn deserialize_aliases<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<AliasConfig>, D::Error> {
    let entries = Vec::<AliasEntry>::deserialize(deserializer)?;
    Ok(entries
        .into_iter()
        .map(|entry| match entry {
            AliasEntry::Plain(identity) => AliasConfig {
                identity,
                ..AliasConfig::default()
            },
            AliasEntry::Full(cfg) => cfg,
        })
        .collect())
}

/// Custom OAuth 2.0 endpoint and client credentials.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct OAuthSettings {
    pub auth_url: String,
    pub token_url: String,
    pub client_id: String,
    #[serde(default)]
    pub client_secret: String,
    pub scopes: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub redirect_uri: String,
}

/// Full configuration for a single mail account (`[[accounts]]` in `accounts.toml`).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AccountConfig {
    pub name: String,
    pub email: String,
    #[serde(default, deserialize_with = "known_protocol")]
    pub protocol: Protocol,
    pub imap_host: String,
    #[serde(default = "default_imap_port")]
    pub imap_port: u16,
    #[serde(default)]
    pub smtp_host: String,
    #[serde(default = "default_smtp_port")]
    pub smtp_port: u16,
    pub username: String,
    #[serde(default, skip_serializing)]
    pub password: String,
    #[serde(default)]
    pub smtp_separate: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub jmap_token: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub jmap_generic: bool,
    #[serde(default)]
    pub tls_accept_hostname_mismatch: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security: Option<ServerSecurity>,
    #[serde(default)]
    pub smtp_username: String,
    #[serde(default, skip_serializing)]
    pub smtp_password: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub emoji: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub gravatar: bool,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub signature_html: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signatures: Vec<NamedSignature>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_signature: Option<usize>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default, deserialize_with = "deserialize_aliases")]
    pub aliases: Vec<AliasConfig>,
    #[serde(default = "default_on")]
    pub enabled: bool,
    #[serde(default)]
    pub goa_id: Option<String>,
    #[serde(default)]
    pub goa_mail_disabled: bool,
    #[serde(default = "default_on")]
    pub goa_enabled_before_mail_disabled: bool,
    #[serde(default)]
    pub oauth: bool,
    #[serde(default)]
    pub oauth_settings: Option<OAuthSettings>,
    #[serde(default, skip_serializing)]
    pub oauth_refresh: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub folder_roles: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_folders: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub folders_seeded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_copy_path: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub server_saves_sent: bool,
    #[serde(default, skip_serializing_if = "ReplyCopies::is_default")]
    pub reply_copies: ReplyCopies,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub empty_junk_days: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub empty_trash_days: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub clean_lists_days: u32,
    #[serde(default, skip_serializing_if = "OfflineMail::is_default")]
    pub offline_mail: OfflineMail,
    #[serde(default, skip_serializing_if = "is_false")]
    pub offline_attachments: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub copy_to_local: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pgp_key: Option<String>,
    #[serde(default = "default_on", skip_serializing_if = "is_true")]
    pub in_unified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_sort: Option<FolderSort>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub sign_by_default: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub plain_subject: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub graph_directory: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub graph_directory_only: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub graph_label_names: bool,
}

/// Top-level `accounts.toml` document.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ConfigFile {
    #[serde(default)]
    pub accounts: Vec<AccountConfig>,
}

/// Split `"Display Name <user@example.org>"` or bare `"user@example.org"` into `(name, address)`.
pub fn split_identity(s: &str) -> (String, String) {
    if let Some((before, after)) = s.split_once('<') {
        (
            before.trim().trim_matches('"').to_owned(),
            after.trim_end_matches('>').trim().to_owned(),
        )
    } else {
        (String::new(), s.trim().to_owned())
    }
}

/// Format an RFC 5322 sender header substituting `sender_name` onto the address in `identity`.
pub fn sender_identity(identity: &str, sender_name: &str) -> String {
    let name = sender_name.trim();
    if name.is_empty() {
        return identity.to_owned();
    }
    let (_, address) = split_identity(identity);
    if address.is_empty() {
        return identity.to_owned();
    }
    if name == address {
        return address;
    }
    if name.contains(|c: char| "()<>[]:;@\\,.\"".contains(c)) {
        let escaped = name.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\" <{address}>")
    } else {
        format!("{name} <{address}>")
    }
}

/// Construct a blank IMAP [`AccountConfig`] with default ports and flags.
pub fn blank_account() -> AccountConfig {
    AccountConfig {
        name: String::new(),
        email: String::new(),
        protocol: Protocol::Imap,
        imap_host: String::new(),
        imap_port: 993,
        smtp_host: String::new(),
        smtp_port: 587,
        username: String::new(),
        password: String::new(),
        smtp_separate: false,
        jmap_token: false,
        jmap_generic: false,
        tls_accept_hostname_mismatch: false,
        security: None,
        smtp_username: String::new(),
        smtp_password: String::new(),
        color: None,
        emoji: None,
        avatar: None,
        gravatar: false,
        signature: None,
        signature_html: false,
        signatures: Vec::new(),
        default_signature: None,
        label: None,
        aliases: Vec::new(),
        enabled: true,
        goa_id: None,
        goa_mail_disabled: false,
        goa_enabled_before_mail_disabled: true,
        oauth: false,
        oauth_settings: None,
        oauth_refresh: String::new(),
        push: None,
        folder_roles: BTreeMap::new(),
        hidden_folders: Vec::new(),
        folders_seeded: false,
        sent_copy_path: None,
        server_saves_sent: false,
        reply_copies: ReplyCopies::WithSent,
        empty_junk_days: 0,
        empty_trash_days: 0,
        clean_lists_days: 0,
        offline_mail: OfflineMail::Newest,
        offline_attachments: false,
        copy_to_local: false,
        pgp_key: None,
        in_unified: true,
        folder_sort: None,
        sign_by_default: false,
        plain_subject: false,
        graph_directory: false,
        graph_directory_only: false,
        graph_label_names: false,
    }
}

/// Construct the local "On This Computer" account with localized display `name`.
pub fn local_account_named(name: String) -> AccountConfig {
    AccountConfig {
        label: Some(name.clone()),
        name,
        email: LOCAL_ACCOUNT.to_owned(),
        protocol: Protocol::Local,
        imap_port: 0,
        smtp_port: 0,
        offline_mail: OfflineMail::All,
        in_unified: false,
        ..blank_account()
    }
}

impl AccountConfig {
    /// True when this account stores mail locally on disk.
    pub fn is_local(&self) -> bool {
        self.protocol == Protocol::Local
    }

    /// Resolve configured named signatures, upgrading legacy single `signature` using `fallback_name`.
    pub fn signature_set_with_name(
        &self,
        fallback_name: &str,
    ) -> (Vec<NamedSignature>, Option<usize>) {
        if self.signatures.is_empty() {
            if let Some(ref html) = self.signature {
                if !html.trim().is_empty() {
                    return (
                        vec![NamedSignature {
                            name: fallback_name.to_owned(),
                            sender_name: String::new(),
                            html: html.clone(),
                        }],
                        Some(0),
                    );
                }
            }
            return (Vec::new(), None);
        }
        let default_idx = self
            .default_signature
            .filter(|&i| i < self.signatures.len());
        (self.signatures.clone(), default_idx)
    }

    /// Replace named signatures and synchronize legacy `signature` / `signature_html` fields.
    pub fn set_signatures(&mut self, signatures: Vec<NamedSignature>, default: Option<usize>) {
        let clamped = default.filter(|&i| i < signatures.len());
        self.signature = clamped.map(|i| signatures[i].html.clone());
        self.signature_html = true;
        self.default_signature = clamped;
        self.signatures = signatures;
    }

    /// Display label for the account (custom non-blank label, falling back to `email`).
    pub fn display_label(&self) -> String {
        if let Some(ref label) = self.label {
            if !label.trim().is_empty() {
                return label.clone();
            }
        }
        self.email.clone()
    }

    /// Look up an alias matching `from` that has its own SMTP server configured.
    pub fn alias_with_own_smtp(&self, from: &str) -> Option<&AliasConfig> {
        let (_, addr) = split_identity(from);
        self.aliases
            .iter()
            .find(|alias| alias.has_own_smtp() && alias.address().eq_ignore_ascii_case(&addr))
    }

    /// True when the server already files Sent copies for outgoing mail from `from`.
    pub fn server_files_sent(&self, from: Option<&str>) -> bool {
        if let Some(alias) = from.and_then(|f| self.alias_with_own_smtp(f)) {
            alias.server_saves_sent
        } else {
            self.server_saves_sent
        }
    }

    /// True when at least one sending identity on this account requires client-side Sent filing.
    pub fn files_some_sent(&self) -> bool {
        !self.server_saves_sent
            || self
                .aliases
                .iter()
                .any(|a| a.has_own_smtp() && !a.server_saves_sent)
    }
}

/// Path to `accounts.toml`.
pub fn path() -> Option<PathBuf> {
    config_file("accounts.toml")
}

/// Path to `demo-accounts.toml`.
pub fn demo_accounts_path() -> Option<PathBuf> {
    config_file("demo-accounts.toml")
}

/// Directory holding custom account avatar images (`<data_base>/avatars`).
pub fn avatars_dir() -> Option<PathBuf> {
    data_base().map(|d| d.join("avatars"))
}

/// Full path to avatar `name` if it exists as a regular file.
pub fn avatar_path(name: &str) -> Option<PathBuf> {
    let candidate = avatars_dir()?.join(name);
    candidate.is_file().then_some(candidate)
}

/// Base directory for local Maildir storage (`<data_base>/buzon/local-mail`).
pub fn local_mail_dir() -> Option<PathBuf> {
    data_base().map(|d| d.join("buzon").join("local-mail"))
}

/// Remove unreferenced avatar files older than 10 minutes.
pub fn prune_avatars(accounts: &[AccountConfig]) {
    let Some(dir) = avatars_dir() else {
        return;
    };
    let used: HashSet<&str> = accounts
        .iter()
        .filter_map(|a| a.avatar.as_deref())
        .collect();
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let grace = Duration::from_secs(600);
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if used.contains(name_str) {
            continue;
        }
        let recent = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < grace);
        if !recent {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Load accounts from `accounts.toml`, applying legacy GOA Microsoft 365 protocol migration.
pub fn load() -> Option<Vec<AccountConfig>> {
    let file_path = path()?;
    let text = match fs::read_to_string(&file_path) {
        Ok(t) => t,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return None,
        Err(err) => {
            tracing::error!("could not read {}: {err}", file_path.display());
            return None;
        }
    };
    let mut cfg: ConfigFile = match toml::from_str(&text) {
        Ok(c) => c,
        Err(err) => {
            tracing::error!("could not parse {}: {err}", file_path.display());
            return None;
        }
    };
    if cfg.accounts.is_empty() {
        return None;
    }
    for acct in &mut cfg.accounts {
        if acct.protocol == Protocol::Imap
            && acct.oauth
            && acct.goa_id.is_some()
            && acct.imap_host.trim().is_empty()
        {
            tracing::info!("migrating GOA account {} from IMAP to Graph", acct.email);
            acct.protocol = Protocol::Graph;
        }
    }
    Some(cfg.accounts)
}

/// Write `accounts` to `accounts.toml` with `0600` permissions (secrets are skipped by serde).
pub fn write_config(accounts: &[AccountConfig]) -> io::Result<()> {
    let file_path =
        path().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no config directory"))?;
    if let Some(parent) = file_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let rendered = toml::to_string_pretty(&ConfigFile {
        accounts: accounts.to_vec(),
    })
    .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    write_private(&file_path, &rendered)?;
    tracing::info!(
        "saved {} account(s) to {}",
        accounts.len(),
        file_path.display()
    );
    Ok(())
}

/// Rewrite `accounts.toml` so any legacy plaintext passwords on disk are stripped.
pub fn strip_passwords_on_disk() {
    if let Some(accounts) = load() {
        if let Err(err) = write_config(&accounts) {
            tracing::warn!("could not rewrite accounts without passwords: {err}");
        }
    }
}

/// Load demo accounts from `demo-accounts.toml` when present and non-empty.
pub fn load_demo_accounts() -> Option<Vec<AccountConfig>> {
    let cfg: ConfigFile = crate::read_toml(demo_accounts_path())?;
    (!cfg.accounts.is_empty()).then_some(cfg.accounts)
}

/// Save demo accounts to `demo-accounts.toml` with private permissions.
pub fn save_demo_accounts(accounts: &[AccountConfig]) -> io::Result<()> {
    let file_path = demo_accounts_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no config directory"))?;
    if let Some(parent) = file_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let rendered = toml::to_string_pretty(&ConfigFile {
        accounts: accounts.to_vec(),
    })
    .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    write_private(&file_path, &rendered)
}
