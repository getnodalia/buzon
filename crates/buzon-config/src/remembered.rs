// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Remembered user decisions: unsubscribed lists, invite answers, read receipts,
//! returned read receipts, and accepted unchecked OpenPGP keys.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{config_file, read_toml, save_plain_toml, save_private_toml};

const INVITE_ANSWER_LIMIT: usize = 500;
const RECEIPT_ANSWER_LIMIT: usize = 1000;
const READ_BY_LIMIT: usize = 2000;

/// Remembered mailing list unsubscription (`unsubscribed.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsubscribedList {
    pub key: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub at: i64,
}

/// Top-level `unsubscribed.toml` document.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct UnsubscribedFile {
    #[serde(default)]
    pub lists: Vec<UnsubscribedList>,
}

fn unsubscribed_path() -> Option<PathBuf> {
    config_file("unsubscribed.toml")
}

/// Load remembered unsubscribed lists.
pub fn load_unsubscribed() -> Vec<UnsubscribedList> {
    read_toml::<UnsubscribedFile>(unsubscribed_path())
        .unwrap_or_default()
        .lists
}

/// Save remembered unsubscribed lists.
pub fn save_unsubscribed(lists: &[UnsubscribedList]) {
    save_plain_toml(
        unsubscribed_path(),
        &UnsubscribedFile {
            lists: lists.to_vec(),
        },
    );
}

/// Remembered calendar invitation RSVP (`invites.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteAnswer {
    pub key: String,
    pub status: String,
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub summary: String,
}

/// Top-level `invites.toml` document.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct InviteAnswerFile {
    #[serde(default)]
    pub answers: Vec<InviteAnswer>,
}

fn invites_path() -> Option<PathBuf> {
    config_file("invites.toml")
}

/// Load remembered invitation answers.
pub fn load_invite_answers() -> Vec<InviteAnswer> {
    read_toml::<InviteAnswerFile>(invites_path())
        .unwrap_or_default()
        .answers
}

/// Save remembered invitation answers, retaining at most the latest 500 entries.
pub fn save_invite_answers(answers: &[InviteAnswer]) {
    let start = answers.len().saturating_sub(INVITE_ANSWER_LIMIT);
    save_plain_toml(
        invites_path(),
        &InviteAnswerFile {
            answers: answers[start..].to_vec(),
        },
    );
}

/// Remembered response to an incoming read-receipt request (`receipts.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptAnswer {
    pub key: String,
    #[serde(default)]
    pub sent: bool,
    #[serde(default)]
    pub at: i64,
}

/// Top-level `receipts.toml` document.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ReceiptAnswerFile {
    #[serde(default)]
    pub answers: Vec<ReceiptAnswer>,
}

fn receipts_path() -> Option<PathBuf> {
    config_file("receipts.toml")
}

/// Load remembered read-receipt answers.
pub fn load_receipts() -> Vec<ReceiptAnswer> {
    read_toml::<ReceiptAnswerFile>(receipts_path())
        .unwrap_or_default()
        .answers
}

/// Save remembered read-receipt answers, retaining at most the latest 1,000 entries.
pub fn save_receipts(answers: &[ReceiptAnswer]) {
    let start = answers.len().saturating_sub(RECEIPT_ANSWER_LIMIT);
    save_plain_toml(
        receipts_path(),
        &ReceiptAnswerFile {
            answers: answers[start..].to_vec(),
        },
    );
}

/// Returned read-receipt record (`read_by.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadBy {
    pub key: String,
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub at: i64,
}

/// Top-level `read_by.toml` document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadByFile {
    #[serde(default)]
    pub asked: Vec<String>,
    #[serde(default)]
    pub read: Vec<ReadBy>,
}

fn read_by_path() -> Option<PathBuf> {
    config_file("read_by.toml")
}

/// Load returned read-receipt state.
pub fn load_read_by() -> ReadByFile {
    read_toml::<ReadByFile>(read_by_path()).unwrap_or_default()
}

/// Save returned read-receipt state, capping both `asked` and `read` at 2,000 entries each.
pub fn save_read_by(file: &ReadByFile) {
    let asked_start = file.asked.len().saturating_sub(READ_BY_LIMIT);
    let read_start = file.read.len().saturating_sub(READ_BY_LIMIT);
    save_plain_toml(
        read_by_path(),
        &ReadByFile {
            asked: file.asked[asked_start..].to_vec(),
            read: file.read[read_start..].to_vec(),
        },
    );
}

/// Unchecked OpenPGP key explicitly accepted by the user for an address (`accepted_keys.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptedKey {
    pub addr: String,
    pub fingerprint: String,
}

/// Top-level `accepted_keys.toml` document.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct AcceptedKeysFile {
    #[serde(default)]
    pub keys: Vec<AcceptedKey>,
}

fn accepted_keys_path() -> Option<PathBuf> {
    config_file("accepted_keys.toml")
}

/// Load remembered accepted OpenPGP keys.
pub fn load_accepted_keys() -> Vec<AcceptedKey> {
    read_toml::<AcceptedKeysFile>(accepted_keys_path())
        .unwrap_or_default()
        .keys
}

/// Append any newly accepted keys not already stored and save privately.
pub fn accept_keys(new: &[AcceptedKey]) {
    let mut keys = load_accepted_keys();
    for item in new {
        if !keys.contains(item) {
            keys.push(item.clone());
        }
    }
    save_private_toml(
        accepted_keys_path(),
        &AcceptedKeysFile { keys },
        "accepted_keys.toml",
        true,
    );
}

/// Retain only accepted keys matching `keep` and save privately.
pub fn retain_accepted_keys(keep: impl Fn(&AcceptedKey) -> bool) {
    let mut keys = load_accepted_keys();
    keys.retain(keep);
    save_private_toml(
        accepted_keys_path(),
        &AcceptedKeysFile { keys },
        "accepted_keys.toml",
        true,
    );
}
