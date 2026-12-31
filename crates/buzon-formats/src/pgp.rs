// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! OpenPGP message detection (RFC 3156 / inline), Autocrypt header parsing,
//! protected-header handling, GnuPG `--status-fd` and `--with-colons` parsers,
//! and serializable signature/trust verdict types.

use mail_parser::{Message, MessageParser, MessagePart, MimeHeaders, PartType};

use crate::mime_base64;

/// How far the user's keyring trusts an OpenPGP signing key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PgpTrust {
    Full,
    Marginal,
    Unknown,
    Never,
}

/// Verdict on an OpenPGP signature.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PgpSignature {
    #[default]
    None,
    Good {
        signer: String,
        key_id: String,
        trust: PgpTrust,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        from_mismatch: bool,
    },
    Bad {
        signer: String,
    },
    NoKey {
        key_id: String,
    },
    ExpiredKey {
        signer: String,
    },
    RevokedKey {
        signer: String,
    },
    ExpiredSignature {
        signer: String,
    },
}

/// Detected OpenPGP structure inside a raw RFC 5322 message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    Encrypted { armored: Vec<u8> },
    Signed { data: Vec<u8>, signature: Vec<u8> },
    InlineEncrypted { armored: Vec<u8> },
    InlineSigned { text: Vec<u8> },
}

impl Shape {
    /// True when the message payload is encrypted (PGP/MIME or inline).
    pub fn is_encrypted(&self) -> bool {
        matches!(self, Self::Encrypted { .. } | Self::InlineEncrypted { .. })
    }
}

fn part_text(part: &MessagePart<'_>) -> String {
    match &part.body {
        PartType::Text(t) | PartType::Html(t) => t.to_string(),
        PartType::Binary(b) | PartType::InlineBinary(b) => String::from_utf8_lossy(b).into_owned(),
        _ => String::new(),
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Extract an ASCII-armored `-----BEGIN PGP {kind}-----` .. `-----END PGP {kind}-----` block.
pub fn armored_block(text: &str, kind: &str) -> String {
    let begin_marker = format!("-----BEGIN PGP {kind}-----");
    let end_marker = format!("-----END PGP {kind}-----");
    let Some(start) = text.find(&begin_marker) else {
        return text.to_owned();
    };
    let Some(end) = text.find(&end_marker) else {
        return text.to_owned();
    };
    if end < start {
        return text.to_owned();
    }
    text[start..end + end_marker.len()].to_owned()
}

/// Extract the exact RFC 3156 signed first MIME entity bytes up to the multipart boundary.
pub fn signed_bytes(raw: &[u8], start: usize, boundary: &str) -> Option<Vec<u8>> {
    if start >= raw.len() {
        return None;
    }
    let rest = &raw[start..];
    let crlf_delim = format!("\r\n--{boundary}");
    let lf_delim = format!("\n--{boundary}");
    let end = find_bytes(rest, crlf_delim.as_bytes())
        .or_else(|| find_bytes(rest, lf_delim.as_bytes()))?;
    Some(rest[..end].to_vec())
}

/// Inspect raw RFC 5322 bytes for PGP/MIME or inline OpenPGP content.
pub fn detect(raw: &[u8]) -> Option<Shape> {
    let parsed = MessageParser::default().parse(raw)?;
    if let Some(root) = parsed.parts.first() {
        if let Some(ct) = root.content_type() {
            let ctype = ct.ctype().to_ascii_lowercase();
            let subtype = ct.subtype().unwrap_or("").to_ascii_lowercase();
            let protocol = ct.attribute("protocol").unwrap_or("").to_ascii_lowercase();
            let boundary = ct.attribute("boundary").map(str::to_owned);

            if ctype == "multipart" {
                let PartType::Multipart(children) = &root.body else {
                    return None;
                };
                if subtype == "encrypted" && protocol == "application/pgp-encrypted" {
                    for &id in children {
                        let part = parsed.part(id)?;
                        let text = part_text(part);
                        if text.contains("-----BEGIN PGP MESSAGE-----") {
                            return Some(Shape::Encrypted {
                                armored: text.into_bytes(),
                            });
                        }
                    }
                    return None;
                }
                if subtype == "signed" && protocol == "application/pgp-signature" {
                    let first_id = *children.first()?;
                    let second_id = *children.get(1)?;
                    let first = parsed.part(first_id)?;
                    let second = parsed.part(second_id)?;
                    let boundary = boundary?;
                    let data = signed_bytes(raw, first.offset_header as usize, &boundary)?;
                    let signature = part_text(second).into_bytes();
                    find_bytes(&signature, b"-----BEGIN PGP SIGNATURE-----")?;
                    return Some(Shape::Signed { data, signature });
                }
            }
        }
    }

    let text = parsed.body_text(0)?;
    if text.contains("-----BEGIN PGP MESSAGE-----") && text.contains("-----END PGP MESSAGE-----") {
        return Some(Shape::InlineEncrypted {
            armored: armored_block(&text, "MESSAGE").into_bytes(),
        });
    }
    if text.contains("-----BEGIN PGP SIGNED MESSAGE-----")
        && text.contains("-----END PGP SIGNATURE-----")
    {
        return Some(Shape::InlineSigned {
            text: text.into_owned().into_bytes(),
        });
    }
    None
}

/// True when raw RFC 5322 bytes represent an encrypted OpenPGP message.
pub fn is_encrypted(raw: &[u8]) -> bool {
    detect(raw).is_some_and(|shape| shape.is_encrypted())
}

/// Extract the lowercased first `From` address from raw RFC 5322 bytes.
pub fn from_address(raw: &[u8]) -> String {
    MessageParser::default()
        .parse(raw)
        .and_then(|msg| {
            msg.from()
                .and_then(|a| a.first())
                .and_then(|a| a.address())
                .map(str::to_ascii_lowercase)
        })
        .unwrap_or_default()
}

/// True when `addresses` contains `from` (trimmed, ASCII case-insensitive).
pub fn key_carries(addresses: &[String], from: &str) -> bool {
    let target = from.trim();
    addresses.iter().any(|a| a.eq_ignore_ascii_case(target))
}

/// Extract a non-blank protected `Subject` header from a decrypted inner MIME entity.
pub fn protected_subject(entity: &[u8]) -> Option<String> {
    let parsed = MessageParser::default().parse(entity)?;
    let subj = parsed.subject()?.trim();
    (!subj.is_empty()).then(|| subj.to_owned())
}

/// Return the part ID of a protected-header legacy display part (Thunderbird, Enigmail, RFC 9788).
pub fn legacy_display_part(parsed: &Message<'_>) -> Option<u32> {
    let root = parsed.parts.first()?;
    let root_ct = root.content_type()?;
    if !root_ct.has_attribute("protected-headers") && !root_ct.has_attribute("hp") {
        return None;
    }
    let first = *root.sub_parts()?.first()?;
    let ct = parsed.part(first)?.content_type()?;
    if !ct.ctype().eq_ignore_ascii_case("text") {
        return None;
    }
    let is_rfc822_headers = ct
        .subtype()
        .is_some_and(|s| s.eq_ignore_ascii_case("rfc822-headers"));
    let has_protected = ct.has_attribute("protected-headers");
    let has_hp_legacy = ct
        .attribute("hp-legacy-display")
        .is_some_and(|v| v.trim() == "1");
    (is_rfc822_headers || has_protected || has_hp_legacy).then_some(first)
}

/// True when `head` begins with a valid RFC 5322 header block containing `Content-Type:` followed by a blank line.
pub fn protected_header_block(head: &str) -> bool {
    let mut saw_content_type = false;
    for raw_line in head.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.trim().is_empty() {
            return saw_content_type;
        }
        if line.starts_with([' ', '\t']) {
            continue;
        }
        let Some((name, _)) = line.split_once(':') else {
            return false;
        };
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return false;
        }
        if name.eq_ignore_ascii_case("content-type") {
            saw_content_type = true;
        }
    }
    false
}

/// True when decrypted bytes already look like a MIME entity (rather than bare plaintext).
pub fn looks_like_mime(bytes: &[u8]) -> bool {
    let prefix = &bytes[..bytes.len().min(512)];
    let first_line = String::from_utf8_lossy(prefix)
        .lines()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if first_line.starts_with("content-type:")
        || first_line.starts_with("content-transfer-encoding:")
        || first_line.starts_with("content-disposition:")
        || first_line.starts_with("mime-version:")
    {
        return true;
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(16 * 1024)]);
    protected_header_block(&head)
}

/// Wrap bare UTF-8 plaintext bytes in a minimal `text/plain` MIME entity.
pub fn text_entity(text: &[u8]) -> Vec<u8> {
    const HEADER: &[u8] =
        b"Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n";
    let mut out = Vec::with_capacity(HEADER.len() + text.len());
    out.extend_from_slice(HEADER);
    out.extend_from_slice(text);
    out
}

/// Extract and base64-decode the `keydata=` payload from an Autocrypt Level 1 header.
pub fn autocrypt_key(raw: &[u8]) -> Option<Vec<u8>> {
    let parsed = MessageParser::default().parse(raw)?;
    let header = parsed.header_raw("Autocrypt")?;
    let mut keydata: Option<String> = None;
    for part in header.split(';') {
        if let Some(val) = part.trim().strip_prefix("keydata=") {
            let compact: String = val.split_whitespace().collect();
            keydata = Some(compact);
        }
    }
    let decoded = mime_base64::decode(&keydata?)?;
    (!decoded.is_empty()).then_some(decoded)
}

/// Parsed lines from GnuPG stderr (`--status-fd 2`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StderrReport {
    pub status_lines: Vec<String>,
    pub detail: Option<String>,
    pub debug_lines: Vec<String>,
    pub lock_warning: Option<String>,
}

/// Split GnuPG stderr into `[GNUPG:]` status lines, last diagnostic detail, debug lines, and lock warning.
pub fn parse_stderr(stderr: &str) -> StderrReport {
    let mut report = StderrReport::default();
    for raw in stderr.lines() {
        if let Some(st) = raw.strip_prefix("[GNUPG:] ") {
            report.status_lines.push(st.to_owned());
            continue;
        }
        if raw.trim().is_empty() {
            continue;
        }
        let cleaned = raw
            .trim()
            .strip_prefix("gpg: ")
            .unwrap_or(raw.trim())
            .trim();
        if report.lock_warning.is_none() && raw.contains("waiting for lock") {
            report.lock_warning = Some(cleaned.to_owned());
        }
        report.debug_lines.push(cleaned.to_owned());
        report.detail = Some(cleaned.to_owned());
    }
    report
}

/// Structured summary of GnuPG `--status-fd` lines for decryption / verification.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusOutcome {
    pub decryption_ok: bool,
    pub no_seckey: Vec<String>,
    pub nodata: bool,
    pub sig: Option<(String, String, String)>,
    pub missing_key: Option<String>,
    pub trust: Option<PgpTrust>,
    pub fingerprint: Option<String>,
}

impl StatusOutcome {
    /// First missing secret key ID that is not all zeroes (skipping hidden/Bcc key IDs).
    pub fn named_missing_key(&self) -> Option<&str> {
        self.no_seckey
            .iter()
            .find(|id| id.chars().any(|c| c != '0'))
            .map(String::as_str)
    }
}

/// Parse GnuPG status lines (without the `[GNUPG:] ` prefix) into a [`StatusOutcome`].
pub fn parse_status(lines: &[String]) -> StatusOutcome {
    let mut out = StatusOutcome::default();
    for line in lines {
        let mut parts = line.splitn(2, ' ');
        let tag = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();
        match tag {
            "DECRYPTION_OKAY" => out.decryption_ok = true,
            "NO_SECKEY" => out.no_seckey.push(rest.to_owned()),
            "NODATA" => out.nodata = true,
            "GOODSIG" | "BADSIG" | "EXPKEYSIG" | "REVKEYSIG" | "EXPSIG" => {
                if out.sig.is_none() {
                    let (key, uid) = rest.split_once(' ').unwrap_or((rest, ""));
                    out.sig = Some((tag.to_owned(), key.to_owned(), uid.to_owned()));
                }
            }
            "VALIDSIG" => {
                if let Some(fpr) = rest.split_whitespace().next() {
                    if !fpr.is_empty() {
                        out.fingerprint = Some(fpr.to_owned());
                    }
                }
            }
            "ERRSIG" => {
                let fields: Vec<&str> = rest.split(' ').collect();
                if fields.get(5).copied() == Some("9") {
                    if let Some(key) = fields.first() {
                        out.missing_key = Some((*key).to_owned());
                    }
                }
            }
            "NO_PUBKEY" => out.missing_key = Some(rest.to_owned()),
            "TRUST_UNDEFINED" => out.trust = Some(PgpTrust::Unknown),
            "TRUST_NEVER" => out.trust = Some(PgpTrust::Never),
            "TRUST_MARGINAL" => out.trust = Some(PgpTrust::Marginal),
            "TRUST_FULLY" | "TRUST_ULTIMATE" => out.trust = Some(PgpTrust::Full),
            _ => {}
        }
    }
    out
}

/// Supporting note kind accompanying a [`PgpSignature`] verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureNote {
    Trust { trust: PgpTrust, key_id: String },
    SignedWithKey(String),
    ImportPublicKey,
}

/// Convert a [`StatusOutcome`] into a [`PgpSignature`] and optional [`SignatureNote`].
pub fn signature_verdict(outcome: &StatusOutcome) -> (PgpSignature, Option<SignatureNote>) {
    if let Some((kind, key, uid)) = &outcome.sig {
        let signer = if uid.is_empty() {
            key_display(key)
        } else {
            uid.clone()
        };
        let key_id = outcome.fingerprint.clone().unwrap_or_else(|| key.clone());
        return match kind.as_str() {
            "GOODSIG" => {
                let trust = outcome.trust.unwrap_or(PgpTrust::Unknown);
                let note = SignatureNote::Trust {
                    trust,
                    key_id: key_id.clone(),
                };
                (
                    PgpSignature::Good {
                        signer,
                        key_id,
                        trust,
                        from_mismatch: false,
                    },
                    Some(note),
                )
            }
            "BADSIG" => (
                PgpSignature::Bad { signer },
                Some(SignatureNote::SignedWithKey(key_id)),
            ),
            "EXPKEYSIG" => (PgpSignature::ExpiredKey { signer }, None),
            "REVKEYSIG" => (PgpSignature::RevokedKey { signer }, None),
            _ => (PgpSignature::ExpiredSignature { signer }, None),
        };
    }

    if let Some(key_id) = &outcome.missing_key {
        return (
            PgpSignature::NoKey {
                key_id: key_id.clone(),
            },
            Some(SignatureNote::ImportPublicKey),
        );
    }

    (PgpSignature::None, None)
}

/// Map GnuPG's `SIG_CREATED` hash algorithm ID to its RFC 3156 `micalg` name.
pub fn parse_micalg(status_lines: &[String]) -> &'static str {
    let alg = status_lines
        .iter()
        .find_map(|line| line.strip_prefix("SIG_CREATED "))
        .and_then(|rest| rest.split_whitespace().nth(2))
        .and_then(|tok| tok.parse::<u32>().ok())
        .unwrap_or(8);
    match alg {
        1 => "pgp-md5",
        2 => "pgp-sha1",
        3 => "pgp-ripemd160",
        9 => "pgp-sha384",
        10 => "pgp-sha512",
        11 => "pgp-sha224",
        _ => "pgp-sha256",
    }
}

/// Extract the generated key fingerprint from a `KEY_CREATED` status line.
pub fn parse_key_created(status_lines: &[String]) -> Option<String> {
    status_lines
        .iter()
        .find_map(|line| line.strip_prefix("KEY_CREATED "))
        .and_then(|rest| rest.split_whitespace().nth(1))
        .map(str::to_owned)
}

/// True when GnuPG status output indicates a key-signing/trust command failed.
pub fn trust_key_failed(status_lines: &[String]) -> bool {
    status_lines.iter().any(|line| {
        line.starts_with("FAILURE") || line.starts_with("INV_SGNR") || line.starts_with("NO_SECKEY")
    })
}

/// Tally of keys imported or unchanged during `gpg --import` / key fetch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportSummary {
    pub imported: u32,
    pub unchanged: u32,
    pub fingerprints: Vec<String>,
}

impl ImportSummary {
    /// Merge another [`ImportSummary`] into this one.
    pub fn add(&mut self, other: Self) {
        self.imported += other.imported;
        self.unchanged += other.unchanged;
        self.fingerprints.extend(other.fingerprints);
    }
}

/// Parse `IMPORT_OK` status lines into an [`ImportSummary`].
pub fn parse_import_summary(status_lines: &[String]) -> ImportSummary {
    let mut summary = ImportSummary::default();
    for line in status_lines {
        let Some(rest) = line.strip_prefix("IMPORT_OK ") else {
            continue;
        };
        let mut parts = rest.split(' ');
        let reason = parts
            .next()
            .and_then(|tok| tok.parse::<u32>().ok())
            .unwrap_or(0);
        if let Some(fpr) = parts.next() {
            if !fpr.is_empty() {
                summary.fingerprints.push(fpr.to_owned());
            }
        }
        if reason == 0 {
            summary.unchanged += 1;
        } else {
            summary.imported += 1;
        }
    }
    summary
}

/// Format an uppercase hex string in 4-character groups separated by spaces.
pub fn groups_of_four(hex: &str) -> String {
    let chars: Vec<char> = hex.chars().collect();
    let mut out = String::with_capacity(hex.len() + hex.len() / 4);
    for (idx, ch) in chars.into_iter().enumerate() {
        if idx > 0 && idx % 4 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

/// Display the last 16 hex digits of a key ID or fingerprint in 4-character uppercase groups.
pub fn key_display(id: &str) -> String {
    let hex: String = id
        .chars()
        .filter(char::is_ascii_hexdigit)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let start = hex.len().saturating_sub(16);
    groups_of_four(&hex[start..])
}

/// Validity code parsed from GnuPG `--with-colons` field 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyValidity {
    Revoked,
    Expired,
    Unknown,
    Never,
    Marginal,
    Full,
    Ultimate,
}

impl KeyValidity {
    /// Parse field 2 of a GnuPG `--with-colons` record.
    pub fn from_colon(code: &str) -> Self {
        match code.chars().next() {
            Some('r') => Self::Revoked,
            Some('e') => Self::Expired,
            Some('n') => Self::Never,
            Some('m') => Self::Marginal,
            Some('f') => Self::Full,
            Some('u') => Self::Ultimate,
            _ => Self::Unknown,
        }
    }

    /// True when the key or UID is fully or ultimately trusted.
    pub fn trusted(self) -> bool {
        matches!(self, Self::Full | Self::Ultimate)
    }
}

/// Split `"Name <addr>"` or bare `"addr"` into `(display_name, email_address)`.
pub fn split_identity(uid: &str) -> (&str, &str) {
    if let Some((name, rest)) = uid.split_once('<') {
        (
            name.trim().trim_matches('"'),
            rest.trim_end_matches('>').trim(),
        )
    } else {
        ("", uid.trim())
    }
}

/// Key metadata parsed from `gpg --with-colons --with-fingerprint --fixed-list-mode`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInfo {
    pub fingerprint: String,
    pub key_id: String,
    pub uids: Vec<String>,
    pub vouched_uids: Vec<String>,
    pub unchecked_uids: Vec<String>,
    pub secret: bool,
    pub can_encrypt: bool,
    pub can_sign: bool,
    pub created: i64,
    pub expires: Option<i64>,
    pub validity: KeyValidity,
    pub disabled: bool,
}

impl KeyInfo {
    /// First UID listed on the key, or empty string.
    pub fn primary_uid(&self) -> &str {
        self.uids.first().map(String::as_str).unwrap_or("")
    }

    /// Lowercased email addresses extracted from all non-revoked UIDs.
    pub fn emails(&self) -> Vec<String> {
        self.uids
            .iter()
            .map(|u| split_identity(u).1.trim().to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .collect()
    }

    /// True when any UID on this key carries `addr` (case-insensitive).
    pub fn matches_address(&self, addr: &str) -> bool {
        let wanted = addr.trim().to_ascii_lowercase();
        self.emails().contains(&wanted)
    }

    /// True when a trusted UID on this key carries `addr` (case-insensitive).
    pub fn vouched_for(&self, addr: &str) -> bool {
        let wanted = addr.trim();
        self.vouched_uids
            .iter()
            .any(|u| split_identity(u).1.trim().eq_ignore_ascii_case(wanted))
    }

    /// True when the key is trusted and has no unchecked UIDs.
    pub fn fully_vouched(&self) -> bool {
        self.validity.trusted() && self.unchecked_uids.is_empty()
    }

    /// Formatted fingerprint, prefixed by any unchecked UIDs when the key itself is trusted.
    pub fn trust_details(&self) -> String {
        if self.validity.trusted() && !self.unchecked_uids.is_empty() {
            format!(
                "{}\n\n{}",
                self.unchecked_uids.join("\n"),
                self.fingerprint_display()
            )
        } else {
            self.fingerprint_display()
        }
    }

    /// True when the key is enabled, neither revoked nor expired, and not past `now`.
    pub fn usable_at(&self, now: i64) -> bool {
        !self.disabled
            && !matches!(self.validity, KeyValidity::Revoked | KeyValidity::Expired)
            && self.expires.is_none_or(|exp| exp > now)
    }

    /// Case-insensitive multi-word search across UIDs, key ID, and fingerprint (`0x` stripped).
    pub fn matches_search(&self, query: &str) -> bool {
        let haystack = format!(
            "{} {} {}",
            self.uids.join(" "),
            self.key_id,
            self.fingerprint
        )
        .to_lowercase();
        query.to_lowercase().split_whitespace().all(|word| {
            let needle = match word.strip_prefix("0x") {
                Some(rest) if !rest.is_empty() => rest,
                _ => word,
            };
            haystack.contains(needle)
        })
    }

    /// Full fingerprint formatted in groups of four characters.
    pub fn fingerprint_display(&self) -> String {
        groups_of_four(&self.fingerprint)
    }
}

/// Parse GnuPG `--with-colons --with-fingerprint --fixed-list-mode` output.
pub fn parse_colons(text: &str, secret: bool) -> Vec<KeyInfo> {
    let mut keys: Vec<KeyInfo> = Vec::new();
    let mut expect_fpr = false;

    for line in text.lines() {
        let f: Vec<&str> = line.split(':').collect();
        let rec = f.first().copied().unwrap_or("");
        match rec {
            "pub" | "sec" if f.len() > 11 => {
                let caps = f[11];
                keys.push(KeyInfo {
                    fingerprint: String::new(),
                    key_id: f[4].to_owned(),
                    uids: Vec::new(),
                    vouched_uids: Vec::new(),
                    unchecked_uids: Vec::new(),
                    secret,
                    can_encrypt: caps.contains(['e', 'E']),
                    can_sign: caps.contains(['s', 'S']),
                    created: f[5].parse().unwrap_or(0),
                    expires: f[6].parse().ok().filter(|&e| e > 0),
                    validity: KeyValidity::from_colon(f[1]),
                    disabled: caps.contains('D'),
                });
                expect_fpr = true;
            }
            "fpr" if expect_fpr && f.len() > 9 => {
                if let Some(last) = keys.last_mut() {
                    last.fingerprint = f[9].to_owned();
                }
                expect_fpr = false;
            }
            "uid" if f.len() > 9 => {
                if let Some(last) = keys.last_mut() {
                    let valid = f[1];
                    if !valid.starts_with('r') {
                        let uid = f[9].replace("\\x3a", ":");
                        if KeyValidity::from_colon(valid).trusted() {
                            last.vouched_uids.push(uid.clone());
                        } else if !valid.starts_with(['e', 'n', 'i']) {
                            last.unchecked_uids.push(uid.clone());
                        }
                        last.uids.push(uid);
                    }
                }
            }
            "sub" | "ssb" if f.len() > 11 => {
                if let Some(last) = keys.last_mut() {
                    if !f[1].starts_with(['e', 'r']) {
                        let caps = f[11];
                        last.can_encrypt |= caps.contains('e');
                        last.can_sign |= caps.contains('s');
                    }
                }
                expect_fpr = false;
            }
            _ => {}
        }
    }

    keys.retain(|k| !k.fingerprint.is_empty());
    keys
}

/// Select the best usable encryption-capable public key for `addr`, preferring a vouched key.
pub fn pick_public_key(keys: Vec<KeyInfo>, addr: &str, now: i64) -> Option<KeyInfo> {
    let mut matching = keys
        .into_iter()
        .filter(|k| k.usable_at(now) && k.can_encrypt && k.matches_address(addr));
    let first = matching.next()?;
    if first.vouched_for(addr) {
        return Some(first);
    }
    matching.find(|k| k.vouched_for(addr)).or(Some(first))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_pgp_mime_signed_encrypted_and_inline() {
        let signed = concat!(
            "From: Ada <ada@example.org>\r\n",
            "Content-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=\"b1\"\r\n\r\n",
            "--b1\r\n",
            "Content-Type: text/plain\r\n\r\nHello\r\n",
            "--b1\r\n",
            "Content-Type: application/pgp-signature\r\n\r\n",
            "-----BEGIN PGP SIGNATURE-----\r\nabc\r\n-----END PGP SIGNATURE-----\r\n",
            "--b1--\r\n",
        );
        match detect(signed.as_bytes()) {
            Some(Shape::Signed { data, signature }) => {
                assert_eq!(data, b"Content-Type: text/plain\r\n\r\nHello");
                assert!(String::from_utf8_lossy(&signature).contains("BEGIN PGP SIGNATURE"));
            }
            other => panic!("unexpected shape: {other:?}"),
        }

        let inline_enc = concat!(
            "From: Ada <ada@example.org>\r\n",
            "Content-Type: text/plain\r\n\r\n",
            "Preface\r\n-----BEGIN PGP MESSAGE-----\r\ndata\r\n-----END PGP MESSAGE-----\r\nTrailer\r\n",
        );
        assert!(is_encrypted(inline_enc.as_bytes()));
        match detect(inline_enc.as_bytes()) {
            Some(Shape::InlineEncrypted { armored }) => {
                let s = String::from_utf8_lossy(&armored);
                assert!(s.starts_with("-----BEGIN PGP MESSAGE-----"));
                assert!(s.ends_with("-----END PGP MESSAGE-----"));
            }
            other => panic!("unexpected inline shape: {other:?}"),
        }
    }

    #[test]
    fn parses_protected_headers_legacy_display_and_autocrypt() {
        let inner = concat!(
            "Subject: Real Secret Subject\r\n",
            "Content-Type: multipart/mixed; boundary=\"m\"; protected-headers=\"v1\"\r\n\r\n",
            "--m\r\n",
            "Content-Type: text/rfc822-headers\r\n\r\nSubject: Real Secret Subject\r\n",
            "--m\r\n",
            "Content-Type: text/plain\r\n\r\nBody\r\n",
            "--m--\r\n",
        );
        assert!(looks_like_mime(inner.as_bytes()));
        assert_eq!(
            protected_subject(inner.as_bytes()).as_deref(),
            Some("Real Secret Subject")
        );
        let parsed = MessageParser::default().parse(inner.as_bytes()).unwrap();
        assert_eq!(legacy_display_part(&parsed), Some(1));
        assert!(!looks_like_mime(b"Just a plain line\r\nwith no headers"));

        let b64 = mime_base64::encode(b"public-key-bytes");
        let msg = format!("Autocrypt: addr=ada@example.org; keydata={b64}\r\n\r\nHi");
        assert_eq!(
            autocrypt_key(msg.as_bytes()).as_deref(),
            Some(b"public-key-bytes".as_slice())
        );
    }

    #[test]
    fn parses_status_fd_stderr_and_import_summary() {
        let stderr = concat!(
            "gpg: waiting for lock (held by 1234)\n",
            "[GNUPG:] DECRYPTION_OKAY\n",
            "[GNUPG:] GOODSIG 1122334455667788 Ada <ada@example.org>\n",
            "[GNUPG:] VALIDSIG AABBCCDDEEFF00112233445566778899AABBCCDD 2026-01-01 0\n",
            "[GNUPG:] TRUST_FULLY 0 pgp\n",
            "[GNUPG:] SIG_CREATED D 1 10 00 1700000000 AABB\n",
            "[GNUPG:] IMPORT_OK 1 AABB\n",
            "[GNUPG:] IMPORT_OK 0 CCDD\n",
            "gpg: Good signature from \"Ada\"\n",
        );
        let rep = parse_stderr(stderr);
        assert!(rep
            .lock_warning
            .as_deref()
            .unwrap()
            .contains("waiting for lock"));
        assert_eq!(rep.detail.as_deref(), Some("Good signature from \"Ada\""));
        let outcome = parse_status(&rep.status_lines);
        assert!(outcome.decryption_ok);
        let (sig, note) = signature_verdict(&outcome);
        assert!(matches!(
            sig,
            PgpSignature::Good {
                trust: PgpTrust::Full,
                from_mismatch: false,
                ..
            }
        ));
        assert!(matches!(
            note,
            Some(SignatureNote::Trust {
                trust: PgpTrust::Full,
                ..
            })
        ));
        assert_eq!(parse_micalg(&rep.status_lines), "pgp-sha512");
        let imp = parse_import_summary(&rep.status_lines);
        assert_eq!(imp.imported, 1);
        assert_eq!(imp.unchanged, 1);
        assert_eq!(imp.fingerprints, vec!["AABB", "CCDD"]);
    }

    #[test]
    fn parses_colons_and_picks_vouched_key() {
        let colons = concat!(
            "pub:u:255:22:1111222233334444:1700000000:::-:::sc:::\n",
            "fpr:::::::::AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA:\n",
            "uid:u::::1700000000::H1::Ada\\x3a One <ada@example.org>:\n",
            "uid:q::::1700000000::H2::Ada Alt <alt@example.org>:\n",
            "sub:u:255:18:5555666677778888:1700000000::::::e:::\n",
            "fpr:::::::::BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB:\n",
        );
        let keys = parse_colons(colons, false);
        assert_eq!(keys.len(), 1);
        let k = &keys[0];
        assert_eq!(k.fingerprint, "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        assert!(k.can_sign && k.can_encrypt);
        assert_eq!(k.primary_uid(), "Ada: One <ada@example.org>");
        assert!(k.vouched_for("ada@example.org"));
        assert!(!k.vouched_for("alt@example.org"));
        assert!(!k.fully_vouched());
        assert!(k.matches_search("0x11112222 ada"));
        assert_eq!(key_display(&k.fingerprint), "AAAA AAAA AAAA AAAA");
        assert!(pick_public_key(keys, "ada@example.org", 1_700_000_001).is_some());
    }
}
