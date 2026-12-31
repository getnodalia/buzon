// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Outgoing RFC 5322 / MIME construction, recipient parsing, PGP/MIME wrapping, and draft disassembly.

pub mod build;
pub mod editable;
pub mod recipients;

use buzon_formats::pgp::KeyInfo;
use buzon_models::{Attachment, DraftOrigin, Importance};

pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Calendar iTIP payload attached to an invitation response.
#[derive(Debug, Clone)]
pub struct CalendarPart {
    pub ics: String,
    pub method: String,
}

/// Composer payload handed to the mail builder and transport layer.
#[derive(Debug, Clone)]
pub struct OutgoingMessage {
    pub from_account_id: u32,
    pub from_alias: Option<String>,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub reply_to: String,
    pub subject: String,
    pub body: String,
    pub html: String,
    pub attachments: Vec<String>,
    pub in_reply_to: String,
    pub references: String,
    pub forwards: String,
    pub draft_origin: Option<DraftOrigin>,
    pub outbox_origin: Option<u32>,
    pub sign: bool,
    pub encrypt: bool,
    pub send_at: Option<i64>,
    pub calendar: Option<CalendarPart>,
    pub request_receipt: bool,
    pub importance: Importance,
    pub receipt_report: Option<String>,
    pub merged: bool,
}

/// Disassembled draft or queued message ready to reload into the composer.
#[derive(Debug, Clone, Default)]
pub struct EditableMessage {
    pub from: String,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub in_reply_to: String,
    pub references: String,
    pub body_html: String,
    pub attachments: Vec<Attachment>,
    pub receipt: bool,
    pub importance: Importance,
    pub plain: bool,
}

/// Injection seam for OpenPGP key lookup, signing, and encryption (implemented by GnuPG in `src/`).
pub trait PgpBackend {
    fn secret_key_by_fingerprint(&self, fpr: &str) -> Option<KeyInfo>;
    fn secret_key_for(&self, addr: &str) -> Option<KeyInfo>;
    fn public_key_for(&self, addr: &str) -> Option<KeyInfo>;
    fn encrypt(
        &self,
        data: &[u8],
        recipients: &[String],
        hidden: &[String],
        signer: Option<&str>,
    ) -> Result<Vec<u8>, String>;
    fn sign_detached(&self, data: &[u8], signer: &str) -> Result<(Vec<u8>, String), String>;
}

/// Standard filename-extension MIME type lookup.
pub fn guess_mime(filename: &str) -> &'static str {
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "txt" | "log" => "text/plain",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "csv" => "text/csv",
        "md" | "markdown" => "text/markdown",
        "ics" => "text/calendar",
        "vcf" => "text/vcard",
        "xml" => "application/xml",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" | "gzip" => "application/gzip",
        "tar" => "application/x-tar",
        "7z" => "application/x-7z-compressed",
        "rar" => "application/vnd.rar",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        "rtf" => "application/rtf",
        "eml" => "message/rfc822",
        "msg" => "application/vnd.ms-outlook",
        "asc" => "application/pgp-signature",
        "sig" => "application/pgp-signature",
        _ => "application/octet-stream",
    }
}
