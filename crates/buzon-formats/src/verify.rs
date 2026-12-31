// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Sender verification (RFC 8601 `Authentication-Results`, `Received-SPF`,
//! DKIM header coverage for RFC 8058) and per-account provider vouching.

use std::collections::{HashMap, HashSet};

use mail_parser::{HeaderValue, Message, MessageParser};

use crate::header_value::unfold;

const SECOND_LEVEL_SUFFIXES: [&str; 10] = [
    "co", "com", "net", "org", "gov", "edu", "ac", "or", "ne", "gouv",
];

/// Outcome reported for a single authentication mechanism.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthResult {
    Pass,
    Fail,
    Other,
    Missing,
}

impl AuthResult {
    /// Parse a lowercased RFC 8601 authentication result token.
    pub fn parse(value: &str) -> Self {
        match value {
            "pass" => Self::Pass,
            "fail" | "softfail" | "permerror" => Self::Fail,
            _ => Self::Other,
        }
    }
}

/// Sender authentication mechanism tracked in `Authentication-Results`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMethod {
    Spf,
    Dkim,
    Dmarc,
}

/// Overall sender authentication trust verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    Pass,
    Unverified,
    Suspicious,
    Fail,
}

/// Structured summary code produced by [`judge`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Summary {
    DmarcPass,
    DmarcFail,
    DkimAlignedPass,
    AllReportedFailed,
    NotChecked,
    Inconclusive,
    AddressingDowngraded,
}

/// Structured supporting line produced by [`judge`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    Method {
        method: AuthMethod,
        result: AuthResult,
    },
    SignedBy(String),
    CheckedBy(String),
    FromDomain(String),
    ReplyToMismatch {
        reply: String,
        from: String,
    },
    ReturnPathMismatch(String),
    DisplayNameMismatch {
        claimed: String,
        from: String,
    },
}

/// Raw authentication and addressing signals extracted from a message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evidence {
    pub spf: Option<AuthResult>,
    pub dkim: Option<AuthResult>,
    pub dmarc: Option<AuthResult>,
    pub dkim_domain: Option<String>,
    pub from_domain: String,
    pub from_name: String,
    pub reply_to_domain: Option<String>,
    pub return_path_domain: Option<String>,
    pub checked: bool,
    pub authority: Option<String>,
    pub authorities: Vec<(AuthMethod, String)>,
    pub unsubscribe_signed: bool,
}

impl Evidence {
    /// Result recorded for `method`, or [`AuthResult::Missing`] if none was reported.
    pub fn get(&self, method: AuthMethod) -> AuthResult {
        match method {
            AuthMethod::Spf => self.spf,
            AuthMethod::Dkim => self.dkim,
            AuthMethod::Dmarc => self.dmarc,
        }
        .unwrap_or(AuthResult::Missing)
    }
}

/// Structured verdict returned by [`judge`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judgement {
    pub trust: Trust,
    pub summary: Summary,
    pub findings: Vec<Finding>,
    pub one_click_allowed: bool,
    pub authority: Option<String>,
    pub from_domain: String,
}

fn header_text(value: &HeaderValue<'_>) -> Option<String> {
    match value {
        HeaderValue::Text(text) => Some(text.to_string()),
        HeaderValue::TextList(list) => list.first().map(ToString::to_string),
        _ => None,
    }
}

/// Extract the lowercased domain portion of an email address (trailing dot stripped).
pub fn domain_of(addr: &str) -> Option<String> {
    let (_, right) = addr.rsplit_once('@')?;
    let cleaned = right.trim().trim_end_matches('.').to_ascii_lowercase();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// Reduce a domain name to its registrable site using a two-level ccTLD suffix table.
pub fn registrable(domain: &str) -> String {
    let labels: Vec<&str> = domain.split('.').filter(|s| !s.is_empty()).collect();
    if labels.len() < 3 {
        return labels.join(".");
    }
    let last = labels[labels.len() - 1];
    let second_last = labels[labels.len() - 2];
    let take = if last.len() <= 3 && SECOND_LEVEL_SUFFIXES.contains(&second_last) {
        3
    } else {
        2
    };
    labels[labels.len() - take..].join(".")
}

/// True when two non-empty domain names share the same registrable site.
pub fn same_site(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && registrable(a) == registrable(b)
}

/// Extract the lowercased RFC 8601 `authserv-id` from an `Authentication-Results` value.
pub fn authserv_id(line: &str) -> String {
    let head = line.split(';').next().unwrap_or("").trim();
    if head.contains('=') {
        return String::new();
    }
    head.split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn dkim_tag_value(signature: &str, wanted: &str) -> Option<String> {
    for part in signature.split(';') {
        let Some((key, val)) = part.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case(wanted) {
            let compact: String = val.chars().filter(|c| !c.is_whitespace()).collect();
            return Some(compact);
        }
    }
    None
}

/// True when at least one `DKIM-Signature` for `domain` lists all `needed` headers in `h=`.
pub fn dkim_covers(signatures: &[String], domain: &str, needed: &[&str]) -> bool {
    signatures.iter().any(|sig| {
        let Some(d) = dkim_tag_value(sig, "d") else {
            return false;
        };
        if !d.eq_ignore_ascii_case(domain) {
            return false;
        }
        let h_raw = dkim_tag_value(sig, "h").unwrap_or_default();
        let signed_headers: Vec<String> =
            h_raw.split(':').map(|h| h.to_ascii_lowercase()).collect();
        needed
            .iter()
            .all(|req| signed_headers.iter().any(|h| h == req))
    })
}

/// Extract an email domain or hostname claimed inside a sender display name.
pub fn domain_in_display_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if let Some(at) = lower.find('@') {
        let rest = &lower[at + 1..];
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'))
            .unwrap_or(rest.len());
        let dom = rest[..end].trim_end_matches('.');
        if dom.contains('.') {
            return Some(dom.to_owned());
        }
    }

    for token in lower.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-')) {
        let trimmed = token.trim_end_matches('.');
        let Some((host, tld)) = trimmed.rsplit_once('.') else {
            continue;
        };
        if !host.is_empty()
            && (2..=24).contains(&tld.len())
            && tld.bytes().all(|b| b.is_ascii_alphabetic())
        {
            return Some(trimmed.to_owned());
        }
    }
    None
}

/// Whether RFC 8058 one-click unsubscribe is permitted for this verdict and DKIM coverage.
pub fn one_click_allowed(trust: Trust, unsubscribe_signed: bool) -> bool {
    unsubscribe_signed || !matches!(trust, Trust::Suspicious | Trust::Fail)
}

/// Gather authentication and addressing evidence from raw RFC 5322 bytes.
pub fn gather_raw(raw: &[u8]) -> Evidence {
    let Some(parsed) = MessageParser::default().parse(raw) else {
        return Evidence::default();
    };
    gather(&parsed)
}

/// Gather authentication and addressing evidence from an already parsed message.
pub fn gather(parsed: &Message<'_>) -> Evidence {
    let mut ev = Evidence::default();

    if let Some(from) = parsed.from().and_then(|a| a.first()) {
        if let Some(addr) = from.address() {
            let lower = addr.to_ascii_lowercase();
            ev.from_domain = domain_of(&lower).unwrap_or_default();
        }
        ev.from_name = from.name().unwrap_or_default().to_owned();
    }

    if let Some(reply_addr) = parsed
        .reply_to()
        .and_then(|a| a.first())
        .and_then(|a| a.address())
    {
        let lower = reply_addr.to_ascii_lowercase();
        ev.reply_to_domain = domain_of(&lower);
    }

    if let Some(rp_raw) = parsed.header("Return-Path").and_then(header_text) {
        let stripped = rp_raw.trim().trim_start_matches('<').trim_end_matches('>');
        ev.return_path_domain = domain_of(stripped);
    }

    for header in parsed.headers() {
        if !header.name().eq_ignore_ascii_case("Authentication-Results") {
            continue;
        }
        let Some(line) = header_text(header.value()) else {
            continue;
        };
        let who = authserv_id(&line);
        let top = ev.authority.get_or_insert_with(|| who.clone()).clone();
        if registrable(&top) != registrable(&who) {
            continue;
        }
        ev.checked = true;

        let mut this_spf = None;
        let mut this_dkim = None;
        let mut this_dmarc = None;
        let mut this_domain = None;

        let lowered = line.to_ascii_lowercase();
        for tok in lowered.split([';', ' ', '\t', '\r', '\n']) {
            let Some((key, raw_val)) = tok.split_once('=') else {
                continue;
            };
            let val = raw_val
                .trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'));
            match key {
                "spf" => this_spf = Some(AuthResult::parse(val)),
                "dkim" => this_dkim = Some(AuthResult::parse(val)),
                "dmarc" => this_dmarc = Some(AuthResult::parse(val)),
                "header.d" if !val.is_empty() => this_domain = Some(val.to_owned()),
                _ => {}
            }
        }

        if ev.spf.is_none() {
            if let Some(res) = this_spf {
                ev.spf = Some(res);
                ev.authorities.push((AuthMethod::Spf, who.clone()));
            }
        }
        if ev.dkim.is_none() {
            if let Some(res) = this_dkim {
                ev.dkim = Some(res);
                ev.dkim_domain = this_domain;
                ev.authorities.push((AuthMethod::Dkim, who.clone()));
            }
        }
        if ev.dmarc.is_none() {
            if let Some(res) = this_dmarc {
                ev.dmarc = Some(res);
                ev.authorities.push((AuthMethod::Dmarc, who));
            }
        }
    }

    if ev.spf.is_none() {
        if let Some(spf_line) = parsed.header("Received-SPF").and_then(header_text) {
            let word = spf_line
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            ev.spf = Some(AuthResult::parse(&word));
            ev.checked = true;
        }
    }

    if ev.dkim == Some(AuthResult::Pass) {
        if let Some(dkim_dom) = ev.dkim_domain.as_deref() {
            let raw_msg = parsed.raw_message();
            let sigs: Vec<String> = parsed
                .headers()
                .iter()
                .filter(|h| h.name().eq_ignore_ascii_case("DKIM-Signature"))
                .filter_map(|h| {
                    let bytes = raw_msg.get(h.offset_start() as usize..h.offset_end() as usize)?;
                    Some(unfold(&String::from_utf8_lossy(bytes)))
                })
                .collect();
            let mut needed = vec!["list-unsubscribe"];
            if parsed.header("List-Unsubscribe-Post").is_some() {
                needed.push("list-unsubscribe-post");
            }
            ev.unsubscribe_signed = dkim_covers(&sigs, dkim_dom, &needed);
        }
    }

    ev
}

/// Evaluate collected [`Evidence`] into a structured [`Judgement`].
pub fn judge(ev: &Evidence, is_mailbox_domain: impl Fn(&str) -> bool) -> Judgement {
    let from = if ev.from_domain.is_empty() {
        "(unknown)"
    } else {
        &ev.from_domain
    };

    let dmarc = ev.get(AuthMethod::Dmarc);
    let dkim = ev.get(AuthMethod::Dkim);
    let spf = ev.get(AuthMethod::Spf);

    let dkim_aligned = dkim == AuthResult::Pass
        && ev
            .dkim_domain
            .as_deref()
            .is_some_and(|d| same_site(d, &ev.from_domain));
    let failed_and_nothing_passed = (dkim == AuthResult::Fail || spf == AuthResult::Fail)
        && !(dkim == AuthResult::Pass || spf == AuthResult::Pass);

    let (mut trust, mut summary) = if dmarc == AuthResult::Pass {
        (Trust::Pass, Summary::DmarcPass)
    } else if dmarc == AuthResult::Fail {
        (Trust::Fail, Summary::DmarcFail)
    } else if dkim_aligned {
        (Trust::Pass, Summary::DkimAlignedPass)
    } else if failed_and_nothing_passed {
        (Trust::Suspicious, Summary::AllReportedFailed)
    } else if !ev.checked {
        (Trust::Unverified, Summary::NotChecked)
    } else {
        (Trust::Unverified, Summary::Inconclusive)
    };

    let mut findings = Vec::new();
    for (method, res) in [
        (AuthMethod::Dmarc, dmarc),
        (AuthMethod::Dkim, dkim),
        (AuthMethod::Spf, spf),
    ] {
        if res != AuthResult::Missing {
            findings.push(Finding::Method {
                method,
                result: res,
            });
        }
    }
    if let Some(d) = &ev.dkim_domain {
        findings.push(Finding::SignedBy(d.clone()));
    }
    if let Some((_, who)) = ev.authorities.first() {
        if !who.is_empty() {
            findings.push(Finding::CheckedBy(who.clone()));
        }
    }
    findings.push(Finding::FromDomain(from.to_owned()));

    let mut downgraded = false;
    if let Some(reply) = &ev.reply_to_domain {
        if !same_site(reply, &ev.from_domain) {
            findings.push(Finding::ReplyToMismatch {
                reply: reply.clone(),
                from: from.to_owned(),
            });
            if is_mailbox_domain(reply)
                && !is_mailbox_domain(&ev.from_domain)
                && trust == Trust::Pass
            {
                trust = Trust::Suspicious;
                downgraded = true;
            }
        }
    }
    if let Some(rp) = &ev.return_path_domain {
        if !same_site(rp, &ev.from_domain) {
            findings.push(Finding::ReturnPathMismatch(rp.clone()));
        }
    }
    if let Some(claimed) = domain_in_display_name(&ev.from_name) {
        if !same_site(&claimed, &ev.from_domain) {
            findings.push(Finding::DisplayNameMismatch {
                claimed,
                from: from.to_owned(),
            });
            if trust == Trust::Pass {
                trust = Trust::Suspicious;
                downgraded = true;
            }
        }
    }

    if trust == Trust::Suspicious && downgraded {
        summary = Summary::AddressingDowngraded;
    }

    let allow_one_click = one_click_allowed(trust, ev.unsubscribe_signed);

    Judgement {
        trust,
        summary,
        findings,
        one_click_allowed: allow_one_click,
        authority: ev.authority.clone(),
        from_domain: ev.from_domain.clone(),
    }
}

#[derive(Debug, Default)]
struct AccountVouchers {
    sites: HashSet<String>,
    by_authority: HashMap<String, HashSet<String>>,
}

impl AccountVouchers {
    fn trusted_keys(&self) -> HashSet<String> {
        self.by_authority
            .iter()
            .filter(|(_, s)| s.len() >= Vouchers::MIN_SITES && s.len() * 2 >= self.sites.len())
            .map(|(k, _)| k.clone())
            .collect()
    }
}

/// Per-account tally of which `authserv-id` authorities genuinely belong to the user's mail provider.
#[derive(Debug, Default)]
pub struct Vouchers {
    accounts: HashMap<u32, AccountVouchers>,
}

impl Vouchers {
    /// Minimum distinct sender sites an authority must report on before it is trusted.
    pub const MIN_SITES: usize = 3;

    /// Record a message's sender domain and topmost authority for `account_id`.
    /// Returns `true` when the set of trusted authorities for this account changed.
    pub fn note(&mut self, account_id: u32, from_domain: &str, authority: Option<&str>) -> bool {
        if from_domain.is_empty() {
            return false;
        }
        let acct = self.accounts.entry(account_id).or_default();
        let before = acct.trusted_keys();
        let site = registrable(from_domain);
        acct.sites.insert(site.clone());
        if let Some(who) = authority {
            acct.by_authority
                .entry(registrable(who))
                .or_default()
                .insert(site);
        }
        let after = acct.trusted_keys();
        before != after
    }

    /// True when `authority` has earned trust on `account_id`.
    pub fn trusts(&self, account_id: u32, authority: &str) -> bool {
        let Some(acct) = self.accounts.get(&account_id) else {
            return false;
        };
        let key = registrable(authority);
        acct.by_authority
            .get(&key)
            .is_some_and(|s| s.len() >= Self::MIN_SITES && s.len() * 2 >= acct.sites.len())
    }

    /// True when `authority` is trusted for an optional account (`None` is never trusted).
    pub fn is_believed(&self, account_id: Option<u32>, authority: &str) -> bool {
        account_id.is_some_and(|id| self.trusts(id, authority))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registrable_and_same_site_cover_cctlds_and_subdomains() {
        assert_eq!(registrable("mail.amazon.co.uk"), "amazon.co.uk");
        assert_eq!(registrable("em.example.com.au"), "example.com.au");
        assert_eq!(registrable("x.gouv.fr"), "x.gouv.fr");
        assert_eq!(registrable("mail.bmw.de"), "bmw.de");
        assert_eq!(registrable("localhost"), "localhost");
        assert!(same_site("mail.amazon.in", "amazon.in"));
        assert!(same_site("amazon.co.uk", "help.amazon.co.uk"));
        assert!(!same_site("amazon.in", "amazon-security.in"));
        assert!(!same_site("amazon.co.uk", "amazon.co"));
        assert!(!same_site("", "example.com"));
    }

    #[test]
    fn ignores_forged_lower_authority_and_handles_icloud_bimi_split() {
        let raw = concat!(
            "Authentication-Results: bimi.icloud.com; bimi=pass header.d=bank.example\r\n",
            "Authentication-Results: dmarc.icloud.com; dmarc=pass; dkim=pass header.d=mail.bank.example\r\n",
            "Authentication-Results: evil.attacker.test; spf=fail\r\n",
            "From: Bank <alerts@bank.example>\r\n",
            "Subject: Statement\r\n\r\nHi\r\n",
        );
        let ev = gather_raw(raw.as_bytes());
        assert_eq!(ev.authority.as_deref(), Some("bimi.icloud.com"));
        assert_eq!(ev.dmarc, Some(AuthResult::Pass));
        assert_eq!(ev.dkim, Some(AuthResult::Pass));
        assert_eq!(ev.dkim_domain.as_deref(), Some("mail.bank.example"));
        assert_eq!(ev.spf, None);
        let j = judge(&ev, |_| false);
        assert_eq!(j.trust, Trust::Pass);
        assert_eq!(j.summary, Summary::DmarcPass);
        assert!(j
            .findings
            .contains(&Finding::CheckedBy("dmarc.icloud.com".into())));
    }

    #[test]
    fn handles_unnamed_microsoft_headers_and_received_spf_fallback() {
        let raw = concat!(
            "Authentication-Results: spf=pass (sender IP is 1.2.3.4)\r\n",
            "Authentication-Results: dkim=pass header.d=corp.example; dmarc=pass\r\n",
            "From: Alice <alice@corp.example>\r\n\r\nHello\r\n",
        );
        let ev = gather_raw(raw.as_bytes());
        assert_eq!(ev.authority.as_deref(), Some(""));
        assert_eq!(ev.spf, Some(AuthResult::Pass));
        assert_eq!(ev.dkim, Some(AuthResult::Pass));
        assert_eq!(ev.dmarc, Some(AuthResult::Pass));

        let spf_only = "Received-SPF: fail (example.com: denied)\r\nFrom: a@example.com\r\n\r\nHi";
        let ev2 = gather_raw(spf_only.as_bytes());
        assert_eq!(ev2.spf, Some(AuthResult::Fail));
        assert!(ev2.checked);
        assert_eq!(ev2.authority, None);
        let j2 = judge(&ev2, |_| false);
        assert_eq!(j2.trust, Trust::Suspicious);
        assert_eq!(j2.summary, Summary::AllReportedFailed);
    }

    #[test]
    fn downgrades_pass_on_mailbox_reply_to_or_display_name_impersonation() {
        let raw = concat!(
            "Authentication-Results: mx.provider.example; dmarc=pass; dkim=pass header.d=bank.example\r\n",
            "From: \"paypal.com Support\" <help@bank.example>\r\n",
            "Reply-To: scammer@gmail.com\r\n",
            "Return-Path: <bounce@mailer.other.example>\r\n",
            "DKIM-Signature: v=1; d=bank.example; h=from:list-unsubscribe:list-unsubscribe-post\r\n",
            "List-Unsubscribe: <https://bank.example/u>\r\n",
            "List-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n\r\nBody\r\n",
        );
        let ev = gather_raw(raw.as_bytes());
        assert!(ev.unsubscribe_signed);
        let j = judge(&ev, |d| d == "gmail.com");
        assert_eq!(j.trust, Trust::Suspicious);
        assert_eq!(j.summary, Summary::AddressingDowngraded);
        assert!(j.one_click_allowed);
        assert!(j
            .findings
            .iter()
            .any(|f| matches!(f, Finding::ReturnPathMismatch(rp) if rp == "mailer.other.example")));
        assert!(j.findings.iter().any(
            |f| matches!(f, Finding::DisplayNameMismatch { claimed, .. } if claimed == "paypal.com")
        ));
    }

    #[test]
    fn vouchers_require_three_sites_and_majority() {
        let mut v = Vouchers::default();
        assert!(!v.note(1, "a.example", Some("mx.fastmail.com")));
        assert!(!v.note(1, "b.example", Some("mx.fastmail.com")));
        assert!(!v.trusts(1, "mx.fastmail.com"));
        assert!(v.note(1, "c.example", Some("mx2.fastmail.com")));
        assert!(v.trusts(1, "mx.fastmail.com"));
        assert!(v.is_believed(Some(1), "mx3.fastmail.com"));
        assert!(!v.is_believed(None, "mx.fastmail.com"));
        // Dilute below 50% (3 out of 7 sites)
        for dom in ["d.example", "e.example", "f.example", "g.example"] {
            v.note(1, dom, Some("other.provider.test"));
        }
        assert!(!v.trusts(1, "mx.fastmail.com"));
        assert!(v.trusts(1, "other.provider.test"));
    }
}
