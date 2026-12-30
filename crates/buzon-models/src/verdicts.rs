// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Sender verification verdicts, OpenPGP status, RSVP values, and persisted JSON shapes.

use serde::{Deserialize, Serialize};

pub use buzon_formats::invite::{Invite, InvitePerson};
pub use buzon_formats::pgp::{PgpSignature, PgpTrust};
pub use buzon_formats::receipt::{ReadReport, ReceiptRequest};
pub use buzon_formats::sensitivity::SensitivityLabel;
pub use buzon_formats::unsubscribe::{ReplyRoute, Unsubscribe};

/// Sender authenticity verdict persisted as lowercase tags in `sender_checks.trust`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SenderTrust {
    Pass,
    Unverified,
    Suspicious,
    Fail,
}

impl SenderTrust {
    /// Database tag persisted in `sender_checks.trust`.
    pub fn as_tag(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Unverified => "unverified",
            Self::Suspicious => "suspicious",
            Self::Fail => "fail",
        }
    }

    /// Parses a stored database tag, defaulting to `Unverified`.
    pub fn from_tag(tag: &str) -> Self {
        match tag {
            "pass" => Self::Pass,
            "suspicious" => Self::Suspicious,
            "fail" => Self::Fail,
            _ => Self::Unverified,
        }
    }

    /// CSS class name for rendering sender verification badges.
    pub fn css_class(self) -> &'static str {
        match self {
            Self::Pass => "trust-pass",
            Self::Unverified => "trust-unverified",
            Self::Suspicious => "trust-suspicious",
            Self::Fail => "trust-fail",
        }
    }
}

/// OpenPGP encryption and signature status. Field order is pinned by `sender-check-row.txt`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PgpStatus {
    pub encrypted: bool,
    pub decrypted: bool,
    pub signature: PgpSignature,
    pub notes: Vec<String>,
    #[serde(default)]
    pub sender_addr: String,
    #[serde(default)]
    pub autocrypt: Option<String>,
    #[serde(skip)]
    pub subject: Option<String>,
}

impl PgpStatus {
    /// True when the message carried an OpenPGP signature.
    pub fn signed(&self) -> bool {
        !matches!(self.signature, PgpSignature::None)
    }

    /// Signing key identifier when available from a good or missing-key verification result.
    pub fn signing_key_id(&self) -> Option<&str> {
        match &self.signature {
            PgpSignature::Good { key_id, .. } | PgpSignature::NoKey { key_id } => {
                Some(key_id.as_str())
            }
            _ => None,
        }
    }

    /// True when verification could not run because the signer's key is missing locally.
    pub fn key_missing(&self) -> bool {
        matches!(self.signature, PgpSignature::NoKey { .. })
    }

    /// True when a valid signature matches the sender address but uses a non-fully-trusted key.
    pub fn key_untrusted(&self) -> bool {
        matches!(
            self.signature,
            PgpSignature::Good {
                trust,
                from_mismatch: false,
                ..
            } if trust != PgpTrust::Full
        )
    }

    /// CSS class name for rendering OpenPGP status badges.
    pub fn css_class(&self) -> &'static str {
        if self.encrypted && !self.decrypted {
            return "pgp-bad";
        }
        match &self.signature {
            PgpSignature::Bad { .. } | PgpSignature::RevokedKey { .. } => "pgp-bad",
            PgpSignature::Good {
                trust: PgpTrust::Full,
                from_mismatch: false,
                ..
            } => "pgp-good",
            PgpSignature::Good { .. }
            | PgpSignature::NoKey { .. }
            | PgpSignature::ExpiredKey { .. }
            | PgpSignature::ExpiredSignature { .. } => "pgp-warn",
            PgpSignature::None if self.encrypted => "pgp-good",
            PgpSignature::None => "pgp-warn",
        }
    }
}

/// Calendar invitation RSVP response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rsvp {
    Accepted,
    Tentative,
    Declined,
}

impl Rsvp {
    /// RFC 5545 `PARTSTAT` value.
    pub fn partstat(self) -> &'static str {
        match self {
            Self::Accepted => "ACCEPTED",
            Self::Tentative => "TENTATIVE",
            Self::Declined => "DECLINED",
        }
    }

    /// Parses an RFC 5545 `PARTSTAT` value case-insensitively.
    pub fn from_partstat(value: &str) -> Option<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "ACCEPTED" => Some(Self::Accepted),
            "TENTATIVE" => Some(Self::Tentative),
            "DECLINED" => Some(Self::Declined),
            _ => None,
        }
    }
}

/// Aggregated verification and header-extracted metadata stored in `sender_checks`.
#[derive(Debug, Clone)]
pub struct SenderCheck {
    pub trust: SenderTrust,
    pub summary: String,
    pub findings: Vec<String>,
    pub pgp: Option<PgpStatus>,
    pub unsubscribe: Option<Unsubscribe>,
    pub invite: Option<Box<Invite>>,
    pub label: Option<SensitivityLabel>,
    pub receipt: Option<ReceiptRequest>,
    pub read: Option<ReadReport>,
    pub authority: Option<String>,
    pub from_domain: String,
}

impl Default for SenderCheck {
    fn default() -> Self {
        Self {
            trust: SenderTrust::Unverified,
            summary: "This message hasn't been checked.".to_string(),
            findings: Vec::new(),
            pgp: None,
            unsubscribe: None,
            invite: None,
            label: None,
            receipt: None,
            read: None,
            authority: None,
            from_domain: String::new(),
        }
    }
}
