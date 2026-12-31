// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! RFC 5322 & MIME message builder: plain/HTML/inline-CID, attachments, iTIP, MDN, and OpenPGP/MIME.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use buzon_cache::Cache;
use buzon_config::accounts::AccountConfig;
use buzon_formats::pgp::KeyInfo;
use buzon_models::Importance;
use lettre::address::Envelope;
use lettre::message::header::{
    ContentTransferEncoding, ContentType, Header, HeaderName, HeaderValue,
};
use lettre::message::{Attachment as LettreAttachment, Body, Mailbox, MultiPart, SinglePart};
use lettre::Message as LettreMessage;

use crate::compose::recipients::{format_recipient, mailbox, parse_recipients};
use crate::compose::{guess_mime, BoxError, OutgoingMessage, PgpBackend};
use crate::rng;

const PROTECTED_SUBJECT: &str = "...";

#[derive(Clone)]
struct DispositionNotificationTo(String);

impl Header for DispositionNotificationTo {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("Disposition-Notification-To")
    }
    fn parse(s: &str) -> Result<Self, BoxError> {
        Ok(Self(s.to_string()))
    }
    fn display(&self) -> HeaderValue {
        HeaderValue::new(Self::name(), self.0.clone())
    }
}

#[derive(Clone)]
struct XPriorityHeader(String);

impl Header for XPriorityHeader {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("X-Priority")
    }
    fn parse(s: &str) -> Result<Self, BoxError> {
        Ok(Self(s.to_string()))
    }
    fn display(&self) -> HeaderValue {
        HeaderValue::new(Self::name(), self.0.clone())
    }
}

#[derive(Clone)]
struct ImportanceHeader(String);

impl Header for ImportanceHeader {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("Importance")
    }
    fn parse(s: &str) -> Result<Self, BoxError> {
        Ok(Self(s.to_string()))
    }
    fn display(&self) -> HeaderValue {
        HeaderValue::new(Self::name(), self.0.clone())
    }
}

macro_rules! simple_header {
    ($ty:ident, $name:literal) => {
        #[derive(Clone)]
        struct $ty(String);
        impl Header for $ty {
            fn name() -> HeaderName {
                HeaderName::new_from_ascii_str($name)
            }
            fn parse(s: &str) -> Result<Self, BoxError> {
                Ok(Self(s.to_string()))
            }
            fn display(&self) -> HeaderValue {
                HeaderValue::new(Self::name(), self.0.clone())
            }
        }
    };
}

simple_header!(InnerFrom, "From");
simple_header!(InnerTo, "To");
simple_header!(InnerCc, "Cc");
simple_header!(InnerReplyTo, "Reply-To");
simple_header!(InnerSubject, "Subject");

/// Wraps each whitespace-separated Message-ID in `<...>` unless already bracketed.
pub fn bracketed(ids: &str) -> String {
    ids.split_whitespace()
        .map(|tok| {
            if tok.starts_with('<') {
                tok.to_string()
            } else {
                format!("<{tok}>")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Restores original mixed-case Message-IDs in `in_reply_to` and `references` from `cache`.
pub fn restore_msgid_case(cache: Option<&Cache>, msg: &mut OutgoingMessage) {
    let Some(cache) = cache else {
        return;
    };
    if !msg.in_reply_to.is_empty() {
        msg.in_reply_to = cache.exact_msgids(&msg.in_reply_to);
    }
    if !msg.references.is_empty() {
        msg.references = cache.exact_msgids(&msg.references);
    }
}

/// Extracts the unbracketed `Message-ID` header value from a built `lettre::Message`.
pub fn draft_message_id(email: &LettreMessage) -> String {
    email
        .headers()
        .get_raw("Message-ID")
        .map(|raw| {
            let trimmed = raw.trim();
            let stripped = trimmed.strip_prefix('<').unwrap_or(trimmed);
            stripped.strip_suffix('>').unwrap_or(stripped).to_string()
        })
        .unwrap_or_default()
}

/// Renders a sent-message preview body using caller-supplied HTML extractor.
pub fn sent_body_preview(
    account: &AccountConfig,
    msg: &OutgoingMessage,
    extract_body: impl FnOnce(&[u8]) -> String,
) -> Option<String> {
    let mut clone = msg.clone();
    clone.attachments.clear();
    clone.sign = false;
    clone.encrypt = false;
    let built = build_message_with(account, &clone, false, None, guess_mime).ok()?;
    Some(extract_body(&built.formatted()))
}

/// Builds a wire-ready outgoing email (no PGP backend; fails if `sign || encrypt`).
pub fn build_email(
    account: &AccountConfig,
    msg: &OutgoingMessage,
) -> Result<LettreMessage, BoxError> {
    build_message_with(account, msg, false, None, guess_mime)
}

/// Builds a wire-ready outgoing email using an explicit OpenPGP backend and MIME guesser.
pub fn build_email_with(
    account: &AccountConfig,
    msg: &OutgoingMessage,
    pgp: Option<&dyn PgpBackend>,
    mime_of: fn(&str) -> &'static str,
) -> Result<LettreMessage, BoxError> {
    build_message_with(account, msg, false, pgp, mime_of)
}

/// Builds a draft message (preserves `Bcc`, allows recipient-less drafts and merge placeholders).
pub fn build_draft(
    account: &AccountConfig,
    msg: &OutgoingMessage,
) -> Result<LettreMessage, BoxError> {
    build_message_with(account, msg, true, None, guess_mime)
}

/// Builds a draft message with an explicit MIME guesser.
pub fn build_draft_with(
    account: &AccountConfig,
    msg: &OutgoingMessage,
    mime_of: fn(&str) -> &'static str,
) -> Result<LettreMessage, BoxError> {
    build_message_with(account, msg, true, None, mime_of)
}

/// Inline image lifted from a `data:image/...;base64,...` URI in composer HTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineImage {
    pub cid: String,
    pub mime: String,
    pub bytes: Vec<u8>,
    pub name: Option<String>,
}

fn unescape_attr_entities(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Extracts a safe single-segment filename from the enclosing HTML tag's `alt` attribute, if valid.
pub fn alt_of_enclosing_tag(html: &str, uri_start: usize, uri_end: usize) -> Option<String> {
    let tag_start = html[..uri_start].rfind('<')?;
    let tag_end_rel = html[uri_end..].find('>')?;
    let tag = &html[tag_start..uri_end + tag_end_rel + 1];

    let mut search = tag;
    while let Some(pos) = search.find("alt=") {
        let after = &search[pos + 4..];
        let mut chars = after.chars();
        let quote = chars.next()?;
        if quote != '"' && quote != '\'' {
            search = after;
            continue;
        }
        let val_rest = &after[1..];
        let close = val_rest.find(quote)?;
        let raw_alt = &val_rest[..close];
        let unescaped = unescape_attr_entities(raw_alt);
        if unescaped
            .chars()
            .any(|c| c.is_control() || c == '"' || c == '\\')
        {
            return None;
        }
        let trimmed = unescaped.trim();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            return None;
        }
        let file_name = Path::new(trimmed).file_name()?.to_str()?;
        if file_name.is_empty() || file_name.len() > 200 || file_name == "." || file_name == ".." {
            return None;
        }
        return Some(file_name.to_string());
    }
    None
}

/// Lifts `data:image/...;base64,...` URIs inside quoted attributes into inline CID image parts.
pub fn extract_data_images(html: &str) -> (String, Vec<InlineImage>) {
    let epoch_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);

    let mut out = String::with_capacity(html.len());
    let mut images: Vec<InlineImage> = Vec::new();
    let mut cursor = 0usize;

    while let Some(rel) = html[cursor..].find("data:image/") {
        let uri_start = cursor + rel;
        let quote = html[..uri_start].chars().next_back();
        let Some(q @ ('"' | '\'')) = quote else {
            out.push_str(&html[cursor..uri_start + "data:image/".len()]);
            cursor = uri_start + "data:image/".len();
            continue;
        };

        let Some(end_rel) = html[uri_start..].find(q) else {
            out.push_str(&html[cursor..uri_start + "data:image/".len()]);
            cursor = uri_start + "data:image/".len();
            continue;
        };
        let uri_end = uri_start + end_rel;
        let uri = &html[uri_start..uri_end];

        let decoded = (|| -> Option<(String, Vec<u8>)> {
            let (meta, payload) = uri.split_once(',')?;
            let meta_lower = meta.to_ascii_lowercase();
            if !meta_lower.starts_with("data:") || !meta_lower.ends_with(";base64") {
                return None;
            }
            let mime = meta[5..meta.len() - 7].trim().to_string();
            if mime.is_empty() {
                return None;
            }
            let bytes = buzon_formats::mime_base64::decode(payload)?;
            Some((mime, bytes))
        })();

        match decoded {
            Some((mime, bytes)) => {
                let idx = images.len() + 1;
                let cid = format!("{epoch_ms}.{idx}@buzon.inline");
                let name = alt_of_enclosing_tag(html, uri_start, uri_end);
                out.push_str(&html[cursor..uri_start]);
                out.push_str("cid:");
                out.push_str(&cid);
                images.push(InlineImage {
                    cid,
                    mime,
                    bytes,
                    name,
                });
                cursor = uri_end;
            }
            None => {
                out.push_str(&html[cursor..uri_start + "data:image/".len()]);
                cursor = uri_start + "data:image/".len();
            }
        }
    }

    out.push_str(&html[cursor..]);
    (out, images)
}

fn generate_message_id(from_addr: &str) -> String {
    let domain = from_addr
        .rsplit_once('@')
        .map(|(_, d)| d.trim())
        .filter(|d| !d.is_empty())
        .unwrap_or("localhost");
    let unique = rng::url_safe(18).unwrap_or_else(|_| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos().to_string())
            .unwrap_or_else(|_| "0".to_string())
    });
    format!("<buzon-{unique}@{domain}>")
}

fn parse_recipient_or_merge_draft(
    name: &str,
    addr: &str,
    draft: bool,
) -> Result<Mailbox, BoxError> {
    match mailbox(name, addr) {
        Ok(mb) => Ok(mb),
        Err(err) => {
            if draft && buzon_formats::merge::is_field(&format!("{name} {addr}")) {
                let written = format_recipient(name, addr);
                let stand_in = buzon_formats::merge::draft_field_address(&written);
                mailbox(&written, &stand_in)
            } else {
                Err(err)
            }
        }
    }
}

fn build_readable_content(msg: &OutgoingMessage) -> Option<MultiPart> {
    if msg.html.trim().is_empty() {
        return None;
    }
    let (rewritten_html, images) = extract_data_images(&msg.html);
    let alt = MultiPart::alternative_plain_html(msg.body.clone(), rewritten_html);
    if images.is_empty() {
        return Some(alt);
    }
    let mut related = MultiPart::related().multipart(alt);
    for img in images {
        let ct = ContentType::parse(&img.mime)
            .unwrap_or_else(|_| ContentType::parse("application/octet-stream").unwrap());
        let body = Body::new_with_encoding(img.bytes, ContentTransferEncoding::Base64)
            .unwrap_or_else(Body::new);
        let part = match img.name {
            Some(name) => LettreAttachment::new_inline_with_name(img.cid, name).body(body, ct),
            None => LettreAttachment::new_inline(img.cid).body(body, ct),
        };
        related = related.singlepart(part);
    }
    Some(related)
}

fn build_attachments_multipart(
    content: Option<MultiPart>,
    msg: &OutgoingMessage,
    mime_of: fn(&str) -> &'static str,
) -> Result<MultiPart, BoxError> {
    let mut mixed = match content {
        Some(mp) => MultiPart::mixed().multipart(mp),
        None => MultiPart::mixed().singlepart(SinglePart::plain(msg.body.clone())),
    };
    for path in &msg.attachments {
        let bytes = std::fs::read(path)
            .map_err(|e| format!("could not read the attachment {path}: {e}"))?;
        let name = Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "attachment".to_string());
        let ct = ContentType::parse(mime_of(&name)).unwrap_or(ContentType::TEXT_PLAIN);
        let body = Body::new_with_encoding(bytes, ContentTransferEncoding::Base64)
            .unwrap_or_else(Body::new);
        let part = LettreAttachment::new(name).body(body, ct);
        mixed = mixed.singlepart(part);
    }
    Ok(mixed)
}

enum PgpEntity {
    Multi(MultiPart),
    Single(SinglePart),
}

impl PgpEntity {
    fn formatted(&self) -> Vec<u8> {
        match self {
            Self::Multi(m) => m.formatted(),
            Self::Single(s) => s.formatted(),
        }
    }
}

fn resolve_signing_key(
    account: &AccountConfig,
    from_addr: &str,
    pgp: &dyn PgpBackend,
) -> Option<KeyInfo> {
    if let Some(fpr) = account
        .pgp_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(key) = pgp.secret_key_by_fingerprint(fpr) {
            return Some(key);
        }
    }
    pgp.secret_key_for(from_addr)
        .or_else(|| pgp.secret_key_for(&account.email))
}

fn collect_sorted_emails(fields: &[&str]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for field in fields {
        for (_, addr) in parse_recipients(field) {
            let lower = addr.trim().to_ascii_lowercase();
            if !lower.is_empty() {
                out.insert(lower);
            }
        }
    }
    out
}

fn add_protected_headers(entity: PgpEntity, from_header: &str, msg: &OutgoingMessage) -> MultiPart {
    let mut multi = match entity {
        PgpEntity::Multi(m) => m,
        PgpEntity::Single(s) => MultiPart::mixed().singlepart(s),
    };
    if let Some(raw_ct) = multi.headers().get_raw("Content-Type") {
        let with_ph = format!("{raw_ct}; protected-headers=\"v1\"");
        if let Ok(parsed_ct) = ContentType::parse(&with_ph) {
            multi.headers_mut().set(parsed_ct);
        }
    }
    multi.headers_mut().set(InnerFrom(from_header.to_string()));
    if !msg.to.trim().is_empty() {
        multi.headers_mut().set(InnerTo(msg.to.trim().to_string()));
    }
    if !msg.cc.trim().is_empty() {
        multi.headers_mut().set(InnerCc(msg.cc.trim().to_string()));
    }
    if !msg.reply_to.trim().is_empty() {
        multi
            .headers_mut()
            .set(InnerReplyTo(msg.reply_to.trim().to_string()));
    }
    multi.headers_mut().set(InnerSubject(msg.subject.clone()));
    multi
}

fn wrap_pgp_mime(
    account: &AccountConfig,
    msg: &OutgoingMessage,
    from_addr: &str,
    from_header: &str,
    protect: bool,
    entity: PgpEntity,
    pgp: &dyn PgpBackend,
) -> Result<MultiPart, BoxError> {
    let entity = if protect {
        PgpEntity::Multi(add_protected_headers(entity, from_header, msg))
    } else {
        entity
    };

    let signing_key = resolve_signing_key(account, from_addr, pgp);

    if msg.encrypt {
        let to_cc = collect_sorted_emails(&[&msg.to, &msg.cc]);
        let from_lower = from_addr.to_ascii_lowercase();
        let mut bcc = collect_sorted_emails(&[&msg.bcc]);
        bcc.retain(|addr| !to_cc.contains(addr) && addr != &from_lower);

        let mut recipients: Vec<String> = Vec::new();
        for addr in &to_cc {
            let key = pgp
                .public_key_for(addr)
                .ok_or_else(|| format!("no OpenPGP public key for {addr}"))?;
            if !key.vouched_for(addr) {
                tracing::warn!("OpenPGP key {} is not vouched for {addr}", key.fingerprint);
            }
            recipients.push(key.fingerprint);
        }

        let mut hidden: Vec<String> = Vec::new();
        for addr in &bcc {
            let key = pgp
                .public_key_for(addr)
                .ok_or_else(|| format!("no OpenPGP public key for {addr}"))?;
            if !key.vouched_for(addr) {
                tracing::warn!("OpenPGP key {} is not vouched for {addr}", key.fingerprint);
            }
            hidden.push(key.fingerprint);
        }

        let own_fpr = if let Some(ref sk) = signing_key {
            sk.fingerprint.clone()
        } else if let Some(pk) = pgp.public_key_for(from_addr) {
            pk.fingerprint
        } else {
            return Err(format!("no OpenPGP key for your address {from_addr}").into());
        };
        recipients.push(own_fpr);

        let signer = if msg.sign {
            let sk = signing_key
                .as_ref()
                .ok_or_else(|| format!("no OpenPGP secret key for {from_addr}"))?;
            Some(sk.fingerprint.as_str())
        } else {
            None
        };

        let plain_bytes = entity.formatted();
        let armored_bytes = pgp.encrypt(&plain_bytes, &recipients, &hidden, signer)?;
        let armored_text = String::from_utf8(armored_bytes)
            .map_err(|e| format!("OpenPGP ciphertext is not valid UTF-8: {e}"))?;

        let version_part = SinglePart::builder()
            .header(ContentType::parse("application/pgp-encrypted")?)
            .body("Version: 1\r\n".to_string());
        let data_part = SinglePart::builder()
            .header(ContentType::parse(
                "application/octet-stream; name=\"encrypted.asc\"",
            )?)
            .body(armored_text);

        Ok(
            MultiPart::encrypted("application/pgp-encrypted".to_string())
                .singlepart(version_part)
                .singlepart(data_part),
        )
    } else {
        let sk = signing_key.ok_or_else(|| format!("no OpenPGP secret key for {from_addr}"))?;
        let raw = entity.formatted();
        let signed_bytes = raw.strip_suffix(b"\r\n").unwrap_or(&raw);
        let (sig_bytes, micalg) = pgp.sign_detached(signed_bytes, &sk.fingerprint)?;
        let sig_text = String::from_utf8(sig_bytes)
            .map_err(|e| format!("OpenPGP signature is not valid UTF-8: {e}"))?;
        let sig_part = SinglePart::builder()
            .header(ContentType::parse(
                "application/pgp-signature; name=\"signature.asc\"",
            )?)
            .body(sig_text);

        let signed = MultiPart::signed("application/pgp-signature".to_string(), micalg);
        let signed = match entity {
            PgpEntity::Multi(m) => signed.multipart(m),
            PgpEntity::Single(s) => signed.singlepart(s),
        };
        Ok(signed.singlepart(sig_part))
    }
}

fn build_message_with(
    account: &AccountConfig,
    msg: &OutgoingMessage,
    draft: bool,
    pgp: Option<&dyn PgpBackend>,
    mime_of: fn(&str) -> &'static str,
) -> Result<LettreMessage, BoxError> {
    let (from_mbox, from_addr) = if let Some(alias) = msg.from_alias.as_deref() {
        if let Some((name, addr)) = parse_recipients(alias).into_iter().next() {
            (mailbox(&name, &addr)?, addr)
        } else {
            (
                mailbox(&account.name, &account.email)?,
                account.email.clone(),
            )
        }
    } else {
        (
            mailbox(&account.name, &account.email)?,
            account.email.clone(),
        )
    };
    let from_header = from_mbox.to_string();
    let sender_address = from_mbox.email.clone();

    let mut builder = LettreMessage::builder().from(from_mbox);
    if draft {
        builder = builder.keep_bcc();
    }

    let mut recipient_count = 0usize;
    for (name, addr) in parse_recipients(&msg.to) {
        let mb = parse_recipient_or_merge_draft(&name, &addr, draft)?;
        builder = builder.to(mb);
        recipient_count += 1;
    }
    for (name, addr) in parse_recipients(&msg.cc) {
        let mb = parse_recipient_or_merge_draft(&name, &addr, draft)?;
        builder = builder.cc(mb);
        recipient_count += 1;
    }
    for (name, addr) in parse_recipients(&msg.bcc) {
        let mb = parse_recipient_or_merge_draft(&name, &addr, draft)?;
        builder = builder.bcc(mb);
        recipient_count += 1;
    }

    if draft && recipient_count == 0 {
        let env = Envelope::new(Some(sender_address.clone()), vec![sender_address])?;
        builder = builder.envelope(env);
    }

    let protect = msg.encrypt && !account.plain_subject;
    let outer_subject = if protect {
        PROTECTED_SUBJECT.to_string()
    } else {
        msg.subject.clone()
    };
    builder = builder
        .subject(outer_subject)
        .message_id(Some(generate_message_id(&from_addr)));

    if !msg.in_reply_to.trim().is_empty() {
        builder = builder.in_reply_to(bracketed(&msg.in_reply_to));
    }

    if msg.request_receipt && msg.receipt_report.is_none() {
        builder = builder.header(DispositionNotificationTo(format!("<{from_addr}>")));
    }

    match msg.importance {
        Importance::Normal => {}
        Importance::High => {
            builder = builder
                .header(XPriorityHeader("1 (Highest)".to_string()))
                .header(ImportanceHeader("high".to_string()));
        }
        Importance::Low => {
            builder = builder
                .header(XPriorityHeader("5 (Lowest)".to_string()))
                .header(ImportanceHeader("low".to_string()));
        }
    }

    for (name, addr) in parse_recipients(&msg.reply_to) {
        if let Ok(mb) = mailbox(&name, &addr) {
            builder = builder.reply_to(mb);
        }
    }

    let wire_refs: String = msg
        .references
        .split_whitespace()
        .filter(|tok| !tok.starts_with("graph-conv:"))
        .collect::<Vec<_>>()
        .join(" ");
    if !wire_refs.trim().is_empty() {
        builder = builder.references(bracketed(&wire_refs));
    }

    // 1. iTIP calendar reply
    if let Some(cal) = &msg.calendar {
        let ct = ContentType::parse(&format!(
            "text/calendar; charset=utf-8; method={}",
            cal.method
        ))
        .unwrap_or(ContentType::TEXT_PLAIN);
        let cal_part = SinglePart::builder().header(ct).body(cal.ics.clone());
        let alt = MultiPart::alternative()
            .singlepart(SinglePart::plain(msg.body.clone()))
            .singlepart(cal_part);
        return Ok(builder.multipart(alt)?);
    }

    // 2. MDN read receipt report (RFC 8098 / RFC 2046 §5.2)
    if let Some(fields) = &msg.receipt_report {
        let boundary =
            rng::alphanumeric(40).unwrap_or_else(|_| "buzonmdnboundary0123456789".into());
        let cte = if fields.is_ascii() {
            ContentTransferEncoding::SevenBit
        } else {
            ContentTransferEncoding::EightBit
        };
        let mdn_part = SinglePart::builder()
            .header(ContentType::parse("message/disposition-notification")?)
            .header(cte)
            .body(fields.clone());
        let mut report = MultiPart::mixed()
            .boundary(&boundary)
            .singlepart(SinglePart::plain(msg.body.clone()))
            .singlepart(mdn_part);
        let report_ct = ContentType::parse(&format!(
            "multipart/report; report-type=disposition-notification; boundary=\"{boundary}\""
        ))?;
        report.headers_mut().set(report_ct);
        return Ok(builder.multipart(report)?);
    }

    // 3. Readable content + optional attachments
    let content = build_readable_content(msg);
    let entity = if !msg.attachments.is_empty() {
        PgpEntity::Multi(build_attachments_multipart(content, msg, mime_of)?)
    } else if let Some(mp) = content {
        PgpEntity::Multi(mp)
    } else {
        PgpEntity::Single(SinglePart::plain(msg.body.clone()))
    };

    // 4. OpenPGP/MIME wrapping
    if msg.sign || msg.encrypt {
        let backend = pgp.ok_or("OpenPGP backend is not available")?;
        let wrapped = wrap_pgp_mime(
            account,
            msg,
            &from_addr,
            &from_header,
            protect,
            entity,
            backend,
        )?;
        return Ok(builder.multipart(wrapped)?);
    }

    // 5. Plain / non-PGP output
    match entity {
        PgpEntity::Multi(mp) => Ok(builder.multipart(mp)?),
        PgpEntity::Single(sp) => Ok(builder.singlepart(sp)?),
    }
}
