// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure-Rust mail domain models shared across storage, workers, MCP tools, and UI.

pub mod attachments;
pub mod folders;
pub mod hierarchy;
pub mod message;
pub mod outbox;
pub mod receipt_marks;
pub mod verdicts;

pub use attachments::{
    ext_of, image_ext, is_image_name, type_bucket, type_keywords, Attachment, AttachmentMeta,
    GalleryItem, GallerySort,
};
pub use folders::{
    assign_folder_roles, exchange_non_mail_folders, folder_is_hidden, is_snoozed_name,
    is_templates_name, localize_special_folder_names_with, Folder, FolderKind, KeywordFinding,
    MailboxQuota,
};
pub use hierarchy::{
    slashed_leaf, slashed_name, FolderHierarchy, LeafError, NameStyle, SLASH_STAND_IN,
};
pub use message::{
    is_reply_or_forward_subject, label_hue, pills, preview_is_encrypted, thread_ids, DraftOrigin,
    Importance, Message, Pill, ThreadLatest, ThreadSummary, ENCRYPTED_PREVIEW,
};
pub use outbox::{waiting_age, OutboxItem, WaitingAge, OUTBOX_FOLDER_ID};
pub use receipt_marks::{ReceiptMark, ReceiptMarks, ReceiptStatus};
pub use verdicts::{
    Invite, InvitePerson, PgpSignature, PgpStatus, PgpTrust, ReadReport, ReceiptRequest,
    ReplyRoute, Rsvp, SenderCheck, SenderTrust, SensitivityLabel, Unsubscribe,
};

/// Mail account summary shown in the sidebar and message views.
#[derive(Debug, Clone)]
pub struct Account {
    pub id: u32,
    pub name: String,
    pub email: String,
    pub label: String,
    pub accent: String,
}

impl Account {
    /// True when this account represents the built-in "On This Computer" local store.
    pub fn is_local(&self) -> bool {
        self.email == buzon_config::accounts::LOCAL_ACCOUNT
    }
}
