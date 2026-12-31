// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Application-level sender verification and provider vouching adapter over
//! [`buzon_formats::verify`].

use buzon_formats::verify::{AuthMethod, AuthResult, Finding, Summary, Trust};

#[allow(unused_imports)]
pub(crate) use buzon_formats::verify::registrable;

use crate::i18n::{i18n, i18n_f};
use crate::models::{SenderCheck, SenderTrust};

fn to_sender_trust(trust: Trust) -> SenderTrust {
    match trust {
        Trust::Pass => SenderTrust::Pass,
        Trust::Unverified => SenderTrust::Unverified,
        Trust::Suspicious => SenderTrust::Suspicious,
        Trust::Fail => SenderTrust::Fail,
    }
}

fn format_summary(summary: Summary, from: &str) -> String {
    match summary {
        Summary::DmarcPass => i18n_f(
            "Your mail provider confirmed this really came from {from}.",
            &[("from", from)],
        ),
        Summary::DmarcFail => i18n_f(
            "This message failed the checks that prove it came from {from}. Treat it as a forgery.",
            &[("from", from)],
        ),
        Summary::DkimAlignedPass => i18n_f(
            "This message carries a valid signature from {from}.",
            &[("from", from)],
        ),
        Summary::AllReportedFailed => i18n_f(
            "This message couldn't be confirmed as coming from {from}, and the checks that ran on it failed.",
            &[("from", from)],
        ),
        Summary::NotChecked => i18n(
            "Your mail provider didn't report any sender checks for this message.",
        ),
        Summary::Inconclusive => i18n_f(
            "Nothing here proves this came from {from} — or that it didn't.",
            &[("from", from)],
        ),
        Summary::AddressingDowngraded => i18n_f(
            "{from} checks out, but the addressing doesn't match the name on the message.",
            &[("from", from)],
        ),
    }
}

fn format_finding(finding: &Finding) -> String {
    match finding {
        Finding::Method { method, result } => {
            let name = match method {
                AuthMethod::Dmarc => i18n("DMARC (is the From: address genuine)"),
                AuthMethod::Dkim => i18n("DKIM (signature)"),
                AuthMethod::Spf => i18n("SPF (sending server)"),
            };
            match result {
                AuthResult::Pass => i18n_f("{name}: passed", &[("name", &name)]),
                AuthResult::Fail => i18n_f("{name}: FAILED", &[("name", &name)]),
                AuthResult::Other | AuthResult::Missing => {
                    i18n_f("{name}: inconclusive", &[("name", &name)])
                }
            }
        }
        Finding::SignedBy(d) => i18n_f("Signed by: {d}", &[("d", d)]),
        Finding::CheckedBy(who) => i18n_f("Checked by: {who}", &[("who", who)]),
        Finding::FromDomain(from) => i18n_f("From: {from}", &[("from", from)]),
        Finding::ReplyToMismatch { reply, from } => i18n_f(
            "Replies would go to {reply}, not {from}",
            &[("reply", reply), ("from", from)],
        ),
        Finding::ReturnPathMismatch(rp) => i18n_f("Bounces would go to {rp}", &[("rp", rp)]),
        Finding::DisplayNameMismatch { claimed, from } => i18n_f(
            "The sender's name says \"{claimed}\" but the address is {from}",
            &[("claimed", claimed), ("from", from)],
        ),
    }
}

/// Inspect raw RFC 5322 bytes for sender verification, unsubscribe routes,
/// calendar invitations, sensitivity labels, and read receipts in one parse.
pub(crate) fn check_sender(raw: &[u8]) -> SenderCheck {
    let Some(parsed) = mail_parser::MessageParser::default().parse(raw) else {
        return SenderCheck {
            trust: SenderTrust::Unverified,
            summary: i18n("Your mail provider didn't report any sender checks for this message."),
            ..SenderCheck::default()
        };
    };

    let ev = buzon_formats::verify::gather(&parsed);
    let mut unsubscribe = buzon_formats::unsubscribe::detect(&parsed);
    let invite = crate::mail::invite::detect(&parsed).map(Box::new);
    let label = crate::mail::sensitivity::detect(&parsed);
    let receipt = buzon_formats::receipt::detect(&parsed);
    let read = buzon_formats::receipt::read_report(&parsed);

    let judgement = buzon_formats::verify::judge(&ev, crate::services::logo::is_mailbox_domain);
    if !judgement.one_click_allowed {
        if let Some(ref mut u) = unsubscribe {
            u.one_click = None;
        }
    }

    let from = if judgement.from_domain.is_empty() {
        "(unknown)"
    } else {
        &judgement.from_domain
    };

    SenderCheck {
        trust: to_sender_trust(judgement.trust),
        summary: format_summary(judgement.summary, from),
        findings: judgement.findings.iter().map(format_finding).collect(),
        pgp: None,
        unsubscribe,
        invite,
        label,
        receipt,
        read,
        authority: judgement.authority,
        from_domain: judgement.from_domain,
    }
}

/// Per-account provider authority voucher gating untrusted `Authentication-Results`.
#[derive(Debug, Default)]
pub(crate) struct Vouchers {
    inner: buzon_formats::verify::Vouchers,
}

impl Vouchers {
    /// Record a checked message and report whether the account's trusted authorities changed.
    pub(crate) fn note(&mut self, account_id: u32, check: &SenderCheck) -> bool {
        self.inner
            .note(account_id, &check.from_domain, check.authority.as_deref())
    }

    /// Downgrade verdicts from authorities not known to belong to `account_id`'s provider.
    pub(crate) fn gate(&self, account_id: Option<u32>, check: &mut SenderCheck) {
        let Some(ref authority) = check.authority else {
            return;
        };
        if check.trust == SenderTrust::Unverified {
            return;
        }
        if self.inner.is_believed(account_id, authority) {
            return;
        }
        let from = if check.from_domain.is_empty() {
            "(unknown)"
        } else {
            &check.from_domain
        };
        check.trust = SenderTrust::Unverified;
        check.summary = format_summary(Summary::Inconclusive, from);
        check.findings.push(i18n(
            "These checks aren't known to come from your mail provider",
        ));
    }
}
