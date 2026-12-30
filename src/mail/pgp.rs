// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! GnuPG subprocess, clock, and localization adapter over [`buzon_formats::pgp`].

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use buzon_formats::pgp::{
    autocrypt_key, from_address, key_carries, looks_like_mime, parse_colons, parse_import_summary,
    parse_key_created, parse_micalg, parse_status, parse_stderr, pick_public_key,
    protected_subject, signature_verdict, text_entity, trust_key_failed, KeyValidity, PgpSignature,
    PgpTrust, Shape, SignatureNote,
};
pub(crate) use buzon_formats::pgp::{
    detect, is_encrypted, key_display, legacy_display_part, ImportSummary, KeyInfo,
};

use crate::config::AcceptedKey;
use crate::i18n::{i18n, i18n_f};
use crate::models::PgpStatus;

/// Which GnuPG keyring to run against (`None` uses the user's default keyring).
#[derive(Debug, Clone)]
pub(crate) struct Gpg {
    home: Option<PathBuf>,
}

impl Gpg {
    pub(crate) fn system() -> Self {
        let home = std::env::var_os("BUZON_GNUPGHOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        Self { home }
    }

    #[cfg(test)]
    pub(crate) fn at(home: PathBuf) -> Self {
        Self { home: Some(home) }
    }
}

/// Decrypted or unwrapped inner MIME entity together with its OpenPGP verdict.
#[derive(Debug)]
pub(crate) struct Unwrapped {
    pub(crate) inner: Option<Vec<u8>>,
    pub(crate) status: PgpStatus,
}

struct GpgOutput {
    stdout: Vec<u8>,
    status_lines: Vec<String>,
    detail: Option<String>,
}

static GPG_AVAILABLE: OnceLock<bool> = OnceLock::new();

/// True when `gpg` is installed and executable on `PATH`.
pub(crate) fn available() -> bool {
    *GPG_AVAILABLE.get_or_init(|| {
        Command::new("gpg")
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// True when `key` is usable at the application's current clock time.
pub(crate) fn is_usable(key: &KeyInfo) -> bool {
    key.usable_at(crate::datefmt::now())
}

/// Localized display label for a [`KeyValidity`] value.
pub(crate) fn validity_label(validity: KeyValidity) -> String {
    match validity {
        KeyValidity::Revoked => i18n("Revoked"),
        KeyValidity::Expired => i18n("Expired"),
        KeyValidity::Unknown => i18n("Not trusted yet"),
        KeyValidity::Never => i18n("Marked as not trusted"),
        KeyValidity::Marginal => i18n("Marginally trusted"),
        KeyValidity::Full => i18n("Trusted"),
        KeyValidity::Ultimate => i18n("Your own key"),
    }
}

fn trust_note(trust: PgpTrust, key_id: &str) -> String {
    let id = key_display(key_id);
    match trust {
        PgpTrust::Full => i18n_f(
            "Signing key {id} is trusted in your keyring.",
            &[("id", &id)],
        ),
        PgpTrust::Marginal => i18n_f(
            "Signing key {id} is only marginally trusted in your keyring.",
            &[("id", &id)],
        ),
        PgpTrust::Never => i18n_f(
            "Signing key {id} is marked as not trusted in your keyring.",
            &[("id", &id)],
        ),
        PgpTrust::Unknown => i18n_f(
            "Signing key {id} is in your keyring but not marked as trusted; check its fingerprint with the sender.",
            &[("id", &id)],
        ),
    }
}

fn format_sig_note(note: SignatureNote) -> String {
    match note {
        SignatureNote::Trust { trust, key_id } => trust_note(trust, &key_id),
        SignatureNote::SignedWithKey(key_id) => {
            i18n_f("Signed with key {id}.", &[("id", &key_display(&key_id))])
        }
        SignatureNote::ImportPublicKey => i18n("Import the sender's public key to verify it."),
    }
}

fn run(gpg: &Gpg, args: &[&str], input: &[u8], detached_sig: Option<&[u8]>) -> GpgOutput {
    let sig_file = if let Some(sig) = detached_sig {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("buzon-sig-{}-{nanos}.asc", std::process::id()));
        if let Err(err) = std::fs::write(&path, sig) {
            return GpgOutput {
                stdout: Vec::new(),
                status_lines: Vec::new(),
                detail: Some(format!("gpg: {err}")),
            };
        }
        Some(path)
    } else {
        None
    };

    let mut cmd = Command::new("gpg");
    cmd.args([
        "--batch",
        "--no-tty",
        "--status-fd",
        "2",
        "--exit-on-status-write-error",
    ]);
    if let Some(ref home) = gpg.home {
        cmd.env("GNUPGHOME", home);
    }
    cmd.args(args);
    if let Some(ref path) = sig_file {
        cmd.arg(path).arg("-");
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            if let Some(ref path) = sig_file {
                let _ = std::fs::remove_file(path);
            }
            return GpgOutput {
                stdout: Vec::new(),
                status_lines: Vec::new(),
                detail: Some(format!("gpg: {err}")),
            };
        }
    };

    let payload = input.to_vec();
    let writer = child.stdin.take().map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&payload);
        })
    });

    let result = child.wait_with_output();
    if let Some(handle) = writer {
        let _ = handle.join();
    }
    if let Some(ref path) = sig_file {
        let _ = std::fs::remove_file(path);
    }

    match result {
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let report = parse_stderr(&stderr);
            if let Some(ref lock_msg) = report.lock_warning {
                tracing::warn!(target: "buzon::pgp", "{lock_msg}");
            }
            for line in &report.debug_lines {
                tracing::debug!(target: "buzon::pgp", "{line}");
            }
            GpgOutput {
                stdout: output.stdout,
                status_lines: report.status_lines,
                detail: report.detail,
            }
        }
        Err(_) => GpgOutput {
            stdout: Vec::new(),
            status_lines: Vec::new(),
            detail: Some("gpg: no output".to_owned()),
        },
    }
}

fn signing_key(gpg: &Gpg, key_id: &str) -> Option<KeyInfo> {
    let out = run(
        gpg,
        &[
            "--with-colons",
            "--with-fingerprint",
            "--fixed-list-mode",
            "--list-keys",
            "--",
            key_id,
        ],
        &[],
        None,
    );
    parse_colons(&String::from_utf8_lossy(&out.stdout), false)
        .into_iter()
        .next()
}

fn check_signer(status: &mut PgpStatus, gpg: &Gpg) {
    let from = status.sender_addr.clone();
    if from.is_empty() {
        return;
    }
    let PgpSignature::Good {
        ref key_id,
        ref mut trust,
        ref mut from_mismatch,
        ..
    } = status.signature
    else {
        return;
    };

    let key = signing_key(gpg, key_id);
    let carried = key.as_ref().map(KeyInfo::emails).unwrap_or_default();
    if !key_carries(&carried, &from) {
        *from_mismatch = true;
        status.notes.push(i18n_f(
            "The signing key is not for {addr}, the address this message is from, so the signature does not show who sent it.",
            &[("addr", &from)],
        ));
    } else if *trust == PgpTrust::Full && !key.as_ref().is_some_and(|k| k.vouched_for(&from)) {
        let old_note = trust_note(PgpTrust::Full, key_id);
        let new_note = trust_note(PgpTrust::Unknown, key_id);
        *trust = PgpTrust::Unknown;
        for note in &mut status.notes {
            if *note == old_note {
                *note = new_note.clone();
            }
        }
    }
}

fn unwrap_shape(shape: Shape, gpg: &Gpg) -> Unwrapped {
    if !available() {
        let encrypted = shape.is_encrypted();
        let inner = match shape {
            Shape::Signed { data, .. } => Some(data),
            Shape::InlineSigned { text } => Some(text_entity(&text)),
            Shape::Encrypted { .. } | Shape::InlineEncrypted { .. } => None,
        };
        return Unwrapped {
            inner,
            status: PgpStatus {
                encrypted,
                decrypted: false,
                signature: PgpSignature::None,
                notes: vec![i18n(
                    "GnuPG (gpg) is not installed, so this message cannot be read.",
                )],
                ..PgpStatus::default()
            },
        };
    }

    match shape {
        Shape::Encrypted { armored } | Shape::InlineEncrypted { armored } => {
            let out = run(gpg, &["--decrypt"], &armored, None);
            let outcome = parse_status(&out.status_lines);
            let decrypted = outcome.decryption_ok && !out.stdout.is_empty();
            let (signature, sig_note) = signature_verdict(&outcome);
            let mut notes = Vec::new();
            if let Some(n) = sig_note {
                notes.push(format_sig_note(n));
            }
            if decrypted {
                notes.insert(0, i18n("Decrypted with your key."));
            } else if let Some(key_id) = outcome.named_missing_key() {
                notes.insert(
                    0,
                    i18n_f(
                        "Encrypted to key {id}, which is not in your keyring.",
                        &[("id", &key_display(key_id))],
                    ),
                );
            } else if outcome.nodata {
                notes.insert(
                    0,
                    i18n("The encrypted block is damaged or not OpenPGP data."),
                );
            } else if let Some(detail) = out.detail {
                notes.insert(0, detail);
            }

            let inner = if decrypted {
                if looks_like_mime(&out.stdout) {
                    Some(out.stdout)
                } else {
                    Some(text_entity(&out.stdout))
                }
            } else {
                None
            };
            let subject = inner.as_deref().and_then(protected_subject);
            Unwrapped {
                inner,
                status: PgpStatus {
                    encrypted: true,
                    decrypted,
                    signature,
                    notes,
                    subject,
                    ..PgpStatus::default()
                },
            }
        }
        Shape::Signed { data, signature } => {
            let out = run(gpg, &["--verify"], &data, Some(&signature));
            let outcome = parse_status(&out.status_lines);
            let (sig, sig_note) = signature_verdict(&outcome);
            let mut notes = Vec::new();
            if let Some(n) = sig_note {
                notes.push(format_sig_note(n));
            }
            if matches!(sig, PgpSignature::None) {
                if let Some(detail) = out.detail {
                    notes.push(detail);
                }
            }
            Unwrapped {
                inner: Some(data),
                status: PgpStatus {
                    encrypted: false,
                    decrypted: false,
                    signature: sig,
                    notes,
                    ..PgpStatus::default()
                },
            }
        }
        Shape::InlineSigned { text } => {
            let out = run(gpg, &["--decrypt"], &text, None);
            let outcome = parse_status(&out.status_lines);
            let (sig, sig_note) = signature_verdict(&outcome);
            let mut notes = Vec::new();
            if let Some(n) = sig_note {
                notes.push(format_sig_note(n));
            }
            let body = if out.stdout.is_empty() {
                text_entity(&text)
            } else {
                text_entity(&out.stdout)
            };
            Unwrapped {
                inner: Some(body),
                status: PgpStatus {
                    encrypted: false,
                    decrypted: false,
                    signature: sig,
                    notes,
                    ..PgpStatus::default()
                },
            }
        }
    }
}

/// Detect, decrypt/verify, and inspect an OpenPGP message using `gpg`.
pub(crate) fn unwrap_message(raw: &[u8], gpg: &Gpg) -> Option<Unwrapped> {
    let shape = detect(raw)?;
    let mut unwrapped = unwrap_shape(shape, gpg);
    unwrapped.status.sender_addr = from_address(raw);
    check_signer(&mut unwrapped.status, gpg);
    unwrapped.status.autocrypt = autocrypt_key(raw).map(|k| buzon_formats::mime_base64::encode(&k));
    Some(unwrapped)
}

/// List public or secret keys from the keyring.
pub(crate) fn list_keys(gpg: &Gpg, secret: bool) -> Vec<KeyInfo> {
    let flag = if secret {
        "--list-secret-keys"
    } else {
        "--list-keys"
    };
    let out = run(
        gpg,
        &[
            "--with-colons",
            "--with-fingerprint",
            "--fixed-list-mode",
            flag,
        ],
        &[],
        None,
    );
    parse_colons(&String::from_utf8_lossy(&out.stdout), secret)
}

/// Find the first usable signing secret key matching `addr`.
pub(crate) fn secret_key_for(gpg: &Gpg, addr: &str) -> Option<KeyInfo> {
    let now = crate::datefmt::now();
    list_keys(gpg, true)
        .into_iter()
        .find(|k| k.usable_at(now) && k.can_sign && k.matches_address(addr))
}

/// Find a usable signing secret key matching fingerprint `fpr`.
pub(crate) fn secret_key_by_fingerprint(gpg: &Gpg, fpr: &str) -> Option<KeyInfo> {
    let now = crate::datefmt::now();
    list_keys(gpg, true)
        .into_iter()
        .find(|k| k.fingerprint.eq_ignore_ascii_case(fpr) && k.usable_at(now) && k.can_sign)
}

/// Pick the best usable encryption public key for `addr`.
pub(crate) fn public_key_for(gpg: &Gpg, addr: &str) -> Option<KeyInfo> {
    pick_public_key(list_keys(gpg, false), addr, crate::datefmt::now())
}

/// Find a public key by exact fingerprint (case-insensitive).
pub(crate) fn key_by_fingerprint(gpg: &Gpg, fpr: &str) -> Option<KeyInfo> {
    list_keys(gpg, false)
        .into_iter()
        .find(|k| k.fingerprint.eq_ignore_ascii_case(fpr))
}

/// Retain remembered accepted keys that are still present in `keys` and not yet vouched for.
pub(crate) fn still_unchecked(
    mut accepted: Vec<AcceptedKey>,
    keys: &[KeyInfo],
) -> Vec<AcceptedKey> {
    accepted.retain(|entry| {
        keys.iter()
            .any(|k| k.fingerprint == entry.fingerprint && !k.vouched_for(&entry.addr))
    });
    accepted.sort_by(|a, b| a.addr.cmp(&b.addr));
    accepted
}

/// Import OpenPGP keys from armored or binary bytes.
pub(crate) fn import_keys(gpg: &Gpg, bytes: &[u8]) -> Result<ImportSummary, String> {
    let out = run(gpg, &["--import"], bytes, None);
    let summary = parse_import_summary(&out.status_lines);
    if summary.fingerprints.is_empty() {
        Err(out
            .detail
            .unwrap_or_else(|| i18n("No key was found in that file.")))
    } else {
        Ok(summary)
    }
}

/// Export an ASCII-armored public key by fingerprint.
pub(crate) fn export_public(gpg: &Gpg, fpr: &str) -> Result<Vec<u8>, String> {
    let out = run(gpg, &["--armor", "--export", fpr], &[], None);
    if out.stdout.is_empty() {
        Err(out.detail.unwrap_or_else(|| i18n("Nothing to export.")))
    } else {
        Ok(out.stdout)
    }
}

/// Generate a new OpenPGP key pair in the keyring and return its fingerprint.
pub(crate) fn generate_key(
    gpg: &Gpg,
    name: &str,
    email: &str,
    expire: &str,
    passphrase: &str,
) -> Result<String, String> {
    let uid = if name.trim().is_empty() {
        email.trim().to_owned()
    } else {
        format!("{} <{}>", name.trim(), email.trim())
    };
    let pass_input = format!("{passphrase}\n");
    let out = run(
        gpg,
        &[
            "--pinentry-mode",
            "loopback",
            "--passphrase-fd",
            "0",
            "--quick-gen-key",
            &uid,
            "default",
            "default",
            expire,
        ],
        pass_input.as_bytes(),
        None,
    );
    parse_key_created(&out.status_lines).ok_or_else(|| {
        out.detail
            .unwrap_or_else(|| i18n("gpg did not create the key."))
    })
}

/// Fetch a public key from WKD / keyservers by email address, falling back to `key_id`.
pub(crate) fn fetch_key(
    gpg: &Gpg,
    addr: &str,
    key_id: Option<&str>,
) -> Result<ImportSummary, String> {
    let mut summary = ImportSummary::default();
    let mut last_detail = None;

    let trimmed_addr = addr.trim();
    if !trimmed_addr.is_empty() {
        let out = run(
            gpg,
            &[
                "--auto-key-locate",
                "clear,wkd,keyserver",
                "--locate-external-keys",
                trimmed_addr,
            ],
            &[],
            None,
        );
        summary.add(parse_import_summary(&out.status_lines));
        if out.detail.is_some() {
            last_detail = out.detail;
        }
    }

    if summary.fingerprints.is_empty() {
        if let Some(id) = key_id.map(str::trim).filter(|s| !s.is_empty()) {
            let out = run(gpg, &["--recv-keys", id], &[], None);
            summary.add(parse_import_summary(&out.status_lines));
            if out.detail.is_some() {
                last_detail = out.detail;
            }
        }
    }

    if summary.fingerprints.is_empty() {
        Err(last_detail.unwrap_or_else(|| i18n("No key was found for that address.")))
    } else {
        Ok(summary)
    }
}

/// Locally sign `fpr` with one of the user's own signing keys so GnuPG trusts it.
pub(crate) fn trust_key(gpg: &Gpg, fpr: &str, signer: Option<&str>) -> Result<(), String> {
    let now = crate::datefmt::now();
    let own = list_keys(gpg, true).into_iter().find(|k| {
        k.usable_at(now)
            && k.can_sign
            && signer.is_none_or(|s| k.fingerprint.eq_ignore_ascii_case(s))
    });
    if let Some(ref own_key) = own {
        if own_key.validity != KeyValidity::Ultimate {
            let ownertrust = format!("{}:6:\n", own_key.fingerprint);
            let _ = run(gpg, &["--import-ownertrust"], ownertrust.as_bytes(), None);
        }
    }

    let local_user = own.as_ref().map(|k| k.fingerprint.as_str()).or(signer);
    let mut args = vec!["--yes"];
    if let Some(u) = local_user {
        args.push("--local-user");
        args.push(u);
    }
    args.push("--quick-lsign-key");
    args.push(fpr);

    let out = run(gpg, &args, &[], None);
    if trust_key_failed(&out.status_lines) {
        Err(out
            .detail
            .unwrap_or_else(|| i18n("gpg could not sign the key.")))
    } else {
        Ok(())
    }
}

/// Delete a public (or secret+public) key by fingerprint.
pub(crate) fn delete_key(gpg: &Gpg, fpr: &str, secret: bool) -> Result<(), String> {
    let flag = if secret {
        "--delete-secret-and-public-key"
    } else {
        "--delete-keys"
    };
    let out = run(gpg, &["--yes", flag, fpr], &[], None);
    if key_by_fingerprint(gpg, fpr).is_some() {
        Err(out
            .detail
            .unwrap_or_else(|| i18n("gpg could not delete the key.")))
    } else {
        Ok(())
    }
}

/// Produce an ASCII-armored detached OpenPGP signature and its RFC 3156 `micalg`.
pub(crate) fn sign_detached(
    gpg: &Gpg,
    data: &[u8],
    local_user: &str,
) -> Result<(Vec<u8>, String), String> {
    let out = run(
        gpg,
        &["--armor", "--local-user", local_user, "--detach-sign"],
        data,
        None,
    );
    if out.stdout.is_empty() {
        Err(out
            .detail
            .unwrap_or_else(|| i18n("gpg did not sign the message.")))
    } else {
        Ok((out.stdout, parse_micalg(&out.status_lines).to_owned()))
    }
}

/// Encrypt (and optionally sign) `data` for `recipients` and `hidden` (Bcc) recipients.
pub(crate) fn encrypt(
    gpg: &Gpg,
    data: &[u8],
    recipients: &[String],
    hidden: &[String],
    local_user: Option<&str>,
) -> Result<Vec<u8>, String> {
    let mut args = vec!["--armor", "--trust-model", "always", "--encrypt"];
    if let Some(u) = local_user {
        args.push("--sign");
        args.push("--local-user");
        args.push(u);
    }
    for r in recipients {
        args.push("--recipient");
        args.push(r);
    }
    for h in hidden {
        args.push("--hidden-recipient");
        args.push(h);
    }
    let out = run(gpg, &args, data, None);
    if out.stdout.is_empty() {
        Err(out
            .detail
            .unwrap_or_else(|| i18n("gpg did not encrypt the message.")))
    } else {
        Ok(out.stdout)
    }
}
