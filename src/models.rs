// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Application domain-model facade over [`buzon_models`], keeping GTK size formatting,
//! locale-aware date formatting, gettext labels, and contact-name resolution in `src/`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

#[allow(unused_imports)]
pub(crate) use buzon_models::*;

use crate::datefmt;
use crate::i18n::{i18n, i18n_f, i18n_noop};

/// Formats a byte count using GLib's localized size formatter.
pub(crate) fn human_size(bytes: u64) -> String {
    gtk::glib::format_size(bytes).into()
}

/// Localized byte size of a downloaded attachment.
pub(crate) fn attachment_human_size(attachment: &Attachment) -> String {
    human_size(attachment.data.len() as u64)
}

/// Localized byte size of a gallery attachment entry.
pub(crate) fn gallery_item_human_size(item: &GalleryItem) -> String {
    human_size(item.size)
}

/// Localized compact date label for an attachment gallery entry.
pub(crate) fn gallery_item_date_label(item: &GalleryItem) -> String {
    if item.timestamp <= 0 {
        return String::new();
    }
    if datefmt::year(item.timestamp) == datefmt::year(datefmt::now()) {
        datefmt::day_month(item.timestamp)
    } else {
        datefmt::day_month_year(item.timestamp)
    }
}

/// Short message timestamp for compact list rows.
pub(crate) fn date_short(timestamp: i64, date: &str) -> String {
    if timestamp <= 0 {
        return date.to_string();
    }
    let now = datefmt::now();
    if datefmt::day_key(timestamp) == datefmt::day_key(now) {
        datefmt::time(timestamp)
    } else if datefmt::year(timestamp) == datefmt::year(now) {
        datefmt::day_month(timestamp)
    } else {
        datefmt::day_month_year(timestamp)
    }
}

/// Message date and time formatted for expanded list rows.
pub(crate) fn datetime_list_at(timestamp: i64, date: &str) -> String {
    if timestamp <= 0 {
        return date.to_string();
    }
    let time = datefmt::time(timestamp);
    if time.is_empty() {
        return date.to_string();
    }
    let now = datefmt::now();
    if datefmt::day_key(timestamp) == datefmt::day_key(now) {
        i18n_f("Today, {time}", &[("time", &time)])
    } else if datefmt::year(timestamp) == datefmt::year(now) {
        format!("{}, {time}", datefmt::day_month(timestamp))
    } else {
        format!("{}, {time}", datefmt::day_month_year(timestamp))
    }
}

/// Full date and time formatted for reader headers and print views.
pub(crate) fn datetime_full(message: &Message) -> String {
    if message.timestamp <= 0 {
        return message.date.clone();
    }
    let formatted = datefmt::date_time(message.timestamp);
    if formatted.trim().is_empty() {
        message.date.clone()
    } else {
        formatted
    }
}

/// List-row date and time for a message.
pub(crate) fn datetime_list(message: &Message) -> String {
    datetime_list_at(message.timestamp, &message.date)
}

/// Contact-resolved display name for a message's sender.
pub(crate) fn shown_from_name(message: &Message) -> Cow<'_, str> {
    crate::contacts::shown_name(&message.from_name, &message.from_addr)
}

/// Displays an encrypted preview marker as localized text, leaving other previews unchanged.
pub(crate) fn preview_display(preview: &str) -> String {
    if preview_is_encrypted(preview) {
        i18n("Encrypted message")
    } else {
        preview.to_string()
    }
}

/// Localized quota usage line (`"{used} of {limit} used"`).
pub(crate) fn quota_used_line(quota: &MailboxQuota) -> String {
    i18n_f(
        "{used} of {limit} used",
        &[
            ("used", &human_size(quota.used)),
            ("limit", &human_size(quota.limit)),
        ],
    )
}

/// Localized quota free-space line (`"{free} free ({pct}%)"`).
pub(crate) fn quota_free_line(quota: &MailboxQuota) -> String {
    i18n_f(
        "{free} free ({pct}%)",
        &[
            ("free", &human_size(quota.free_bytes())),
            ("pct", &quota.free_percent().to_string()),
        ],
    )
}

/// Localizes English server names for special folders using gettext.
pub(crate) fn localize_special_folder_names(folders: &mut [Folder]) {
    localize_special_folder_names_with(folders, i18n);
}

/// Validates and encodes a typed folder leaf name, returning a localized error on failure.
pub(crate) fn leaf_for(hierarchy: &FolderHierarchy, typed: &str) -> Result<String, String> {
    hierarchy.encode_leaf(typed).map_err(|err| match err {
        LeafError::Empty => i18n("A folder needs a name."),
        LeafError::ContainsDelimiter(delim) => i18n_f(
            "A folder name can't contain “{c}” on this account.",
            &[("c", &delim.to_string())],
        ),
    })
}

/// Localized relative waiting label for a queued outbox message.
pub(crate) fn waiting_label(queued_at: i64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let ago = match waiting_age(queued_at, now) {
        WaitingAge::JustNow => i18n("just now"),
        WaitingAge::Minutes(n) => i18n_f("{n} minutes ago", &[("n", &n.to_string())]),
        WaitingAge::AnHour => i18n("an hour ago"),
        WaitingAge::Hours(n) => i18n_f("{n} hours ago", &[("n", &n.to_string())]),
        WaitingAge::Yesterday => i18n("yesterday"),
        WaitingAge::Days(n) => i18n_f("{n} days ago", &[("n", &n.to_string())]),
    };
    i18n_f("Waiting since {ago}", &[("ago", &ago)])
}

/// Projects an outbox entry into a display [`Message`] with localized schedule/waiting labels.
pub(crate) fn outbox_as_message(item: &OutboxItem) -> Message {
    item.as_message_with(
        datefmt::now(),
        |at| i18n_f("Scheduled for {when}", &[("when", &datefmt::date_time(at))]),
        waiting_label,
    )
}

/// Resolves the localized read-receipt badge and tooltip for a sent message.
pub(crate) fn receipt_mark_of(marks: &ReceiptMarks, message: &Message) -> Option<ReceiptMark> {
    match marks.status_of(&message.message_id)? {
        ReceiptStatus::Pending => Some(ReceiptMark {
            read: false,
            tooltip: i18n("No read receipt yet"),
        }),
        ReceiptStatus::Read(readers) => {
            let mut names_by_addr: HashMap<String, String> = HashMap::new();
            let mut recipient_addrs: HashSet<String> = HashSet::new();
            for field in [&message.to, &message.cc] {
                for (name, addr) in crate::worker::parse_recipients(field) {
                    let key = addr.trim().to_lowercase();
                    if key.is_empty() {
                        continue;
                    }
                    recipient_addrs.insert(key.clone());
                    let trimmed = name.trim();
                    if !trimmed.is_empty() {
                        names_by_addr
                            .entry(key)
                            .or_insert_with(|| trimmed.to_string());
                    }
                }
            }

            let format_reader = |(addr, at): &(String, i64)| -> String {
                let key = addr.trim().to_lowercase();
                let who = names_by_addr
                    .get(&key)
                    .map(String::as_str)
                    .unwrap_or(addr.as_str());
                if *at > 0 {
                    i18n_f(
                        "{who}, {when}",
                        &[("who", who), ("when", &datefmt::date_time(*at))],
                    )
                } else {
                    who.to_string()
                }
            };

            let total = recipient_addrs.len().max(readers.len());
            let tooltip = if total <= 1 {
                i18n_f(
                    "Read by {reader}",
                    &[("reader", &format_reader(&readers[0]))],
                )
            } else {
                let mut text = i18n_f(
                    "Read by {count} of {total}",
                    &[
                        ("count", &readers.len().to_string()),
                        ("total", &total.to_string()),
                    ],
                );
                for reader in readers {
                    text.push('\n');
                    text.push_str(&format_reader(reader));
                }
                text
            };
            Some(ReceiptMark {
                read: true,
                tooltip,
            })
        }
    }
}

/// Localized sender-verification heading for [`SenderTrust`].
pub(crate) fn trust_label(trust: SenderTrust) -> String {
    match trust {
        SenderTrust::Pass => i18n("Verified sender"),
        SenderTrust::Unverified => i18n("Sender not verified"),
        SenderTrust::Suspicious => i18n("Check this sender"),
        SenderTrust::Fail => i18n("Possible forgery"),
    }
}

/// Detailed localized OpenPGP status summary for [`PgpStatus`].
pub(crate) fn pgp_summary(status: &PgpStatus) -> String {
    if status.encrypted && !status.decrypted {
        return i18n("Encrypted with OpenPGP; could not be decrypted");
    }
    if status.encrypted {
        match &status.signature {
            PgpSignature::None => i18n("Encrypted with OpenPGP"),
            PgpSignature::Good {
                signer,
                from_mismatch: true,
                ..
            } => i18n_f(
                "Encrypted, and signed by {signer}, whose key is not for the sender's address {addr}",
                &[("signer", signer), ("addr", &status.sender_addr)],
            ),
            PgpSignature::Good { signer, .. } => {
                i18n_f("Encrypted, and signed by {signer}", &[("signer", signer)])
            }
            PgpSignature::Bad { .. } => {
                i18n("Encrypted; the signature does not match, the message may have been altered")
            }
            PgpSignature::NoKey { key_id } => i18n_f(
                "Encrypted; signed with a key you don't have ({id})",
                &[("id", &buzon_formats::pgp::key_display(key_id))],
            ),
            PgpSignature::ExpiredKey { signer } => i18n_f(
                "Encrypted, and signed by {signer} with an expired key",
                &[("signer", signer)],
            ),
            PgpSignature::RevokedKey { signer } => i18n_f(
                "Encrypted, and signed by {signer} with a revoked key",
                &[("signer", signer)],
            ),
            PgpSignature::ExpiredSignature { signer } => i18n_f(
                "Encrypted, and signed by {signer}; the signature has expired",
                &[("signer", signer)],
            ),
        }
    } else {
        match &status.signature {
            PgpSignature::None => i18n("OpenPGP-signed; the signature could not be checked"),
            PgpSignature::Good {
                signer,
                from_mismatch: true,
                ..
            } => i18n_f(
                "Signed by {signer}, whose key is not for the sender's address {addr}",
                &[("signer", signer), ("addr", &status.sender_addr)],
            ),
            PgpSignature::Good { signer, .. } => {
                i18n_f("Signed by {signer}", &[("signer", signer)])
            }
            PgpSignature::Bad { .. } => {
                i18n("The OpenPGP signature does not match; the message may have been altered")
            }
            PgpSignature::NoKey { key_id } => i18n_f(
                "Signed with a key you don't have ({id})",
                &[("id", &buzon_formats::pgp::key_display(key_id))],
            ),
            PgpSignature::ExpiredKey { signer } => i18n_f(
                "Signed by {signer} with an expired key",
                &[("signer", signer)],
            ),
            PgpSignature::RevokedKey { signer } => i18n_f(
                "Signed by {signer} with a revoked key",
                &[("signer", signer)],
            ),
            PgpSignature::ExpiredSignature { signer } => i18n_f(
                "Signed by {signer}; the signature has expired",
                &[("signer", signer)],
            ),
        }
    }
}

/// Compact localized OpenPGP badge label for [`PgpStatus`].
pub(crate) fn pgp_short_label(status: &PgpStatus) -> String {
    if status.encrypted && !status.decrypted {
        return i18n("Not decrypted");
    }
    match &status.signature {
        PgpSignature::None if status.encrypted => i18n("Encrypted"),
        PgpSignature::None => i18n("Signature not checked"),
        PgpSignature::Good {
            from_mismatch: true,
            ..
        } => i18n("Signed by another address"),
        PgpSignature::Good {
            trust: PgpTrust::Full,
            ..
        } if status.encrypted => i18n("Encrypted and signed"),
        PgpSignature::Good {
            trust: PgpTrust::Full,
            ..
        } => i18n("Signed"),
        PgpSignature::Good { .. } => i18n("Signed, key not trusted"),
        PgpSignature::Bad { .. } => i18n("Bad signature"),
        PgpSignature::NoKey { .. } => i18n("Signed, unknown key"),
        PgpSignature::ExpiredKey { .. } => i18n("Signed, key expired"),
        PgpSignature::RevokedKey { .. } => i18n("Signed, key revoked"),
        PgpSignature::ExpiredSignature { .. } => i18n("Signature expired"),
    }
}

#[cfg(test)]
pub(crate) mod test_util {
    use super::Message;

    pub(crate) fn msg(account_id: u32, folder_id: u32, uid: u32) -> Message {
        Message::with_ids(account_id, folder_id, uid)
    }
}

// Keep `xtr` extracting static English strings stored in `buzon-models`.
#[allow(dead_code)]
fn _pot_markers() -> [&'static str; 10] {
    [
        i18n_noop("Inbox"),
        i18n_noop("Sent"),
        i18n_noop("Drafts"),
        i18n_noop("Templates"),
        i18n_noop("Snoozed"),
        i18n_noop("Trash"),
        i18n_noop("Junk"),
        i18n_noop("Archive"),
        i18n_noop("Starred"),
        i18n_noop("This message hasn't been checked."),
    ]
}
