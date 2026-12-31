// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Outgoing message facade over [`buzon_mail_io::compose`], wiring the system GnuPG subprocess
//! backend and MIME render hooks in `src/`.

pub(super) mod recipients {
    #[allow(unused_imports)]
    pub(crate) use buzon_mail_io::compose::recipients::{
        clean_recipient_field, format_recipient, invalid_recipient, mailbox, parse_recipients,
    };
}

pub(super) mod build {
    use buzon_formats::pgp::KeyInfo;
    use buzon_mail_io::compose::{guess_mime, PgpBackend};

    use crate::config::AccountConfig;
    use crate::mail::pgp::{self, Gpg};
    use crate::worker::smtp::SmtpError;
    use crate::worker::OutgoingMessage;

    #[allow(unused_imports)]
    pub(crate) use buzon_mail_io::compose::build::{draft_message_id, restore_msgid_case};

    struct SystemGpg(Gpg);

    impl PgpBackend for SystemGpg {
        fn secret_key_by_fingerprint(&self, fpr: &str) -> Option<KeyInfo> {
            pgp::secret_key_by_fingerprint(&self.0, fpr)
        }
        fn secret_key_for(&self, addr: &str) -> Option<KeyInfo> {
            pgp::secret_key_for(&self.0, addr)
        }
        fn public_key_for(&self, addr: &str) -> Option<KeyInfo> {
            pgp::public_key_for(&self.0, addr)
        }
        fn encrypt(
            &self,
            data: &[u8],
            recipients: &[String],
            hidden: &[String],
            signer: Option<&str>,
        ) -> Result<Vec<u8>, String> {
            pgp::encrypt(&self.0, data, recipients, hidden, signer)
        }
        fn sign_detached(&self, data: &[u8], signer: &str) -> Result<(Vec<u8>, String), String> {
            pgp::sign_detached(&self.0, data, signer)
        }
    }

    pub(crate) fn build_email(
        account: &AccountConfig,
        msg: &OutgoingMessage,
    ) -> Result<lettre::Message, SmtpError> {
        let gpg = SystemGpg(Gpg::system());
        buzon_mail_io::compose::build::build_email_with(account, msg, Some(&gpg), guess_mime)
    }

    pub(crate) fn build_draft(
        account: &AccountConfig,
        msg: &OutgoingMessage,
    ) -> Result<lettre::Message, SmtpError> {
        buzon_mail_io::compose::build::build_draft_with(account, msg, guess_mime)
    }

    pub(crate) fn sent_body_preview(
        account: &AccountConfig,
        msg: &OutgoingMessage,
    ) -> Option<String> {
        buzon_mail_io::compose::build::sent_body_preview(
            account,
            msg,
            crate::worker::render::body::extract_body,
        )
    }
}

pub(super) mod editable {
    use mail_parser::MimeHeaders;

    #[allow(unused_imports)]
    pub(crate) use buzon_mail_io::compose::editable::{queued_with_bcc, with_bcc};
    #[allow(unused_imports)]
    pub(crate) use buzon_mail_io::compose::EditableMessage;

    pub(crate) fn editable_from_raw(raw: &[u8], envelope_rcpts: &[String]) -> EditableMessage {
        buzon_mail_io::compose::editable::editable_from_raw_with(
            raw,
            envelope_rcpts,
            |html, parts, budget, embedded_set| {
                let mut embedded_vec = Vec::new();
                let out = crate::worker::render::body::inline_cid_images(
                    html,
                    parts,
                    budget,
                    &mut embedded_vec,
                );
                for cid in embedded_vec {
                    embedded_set.insert(cid);
                }
                out
            },
            |parsed, raw_bytes| {
                crate::worker::render::attachments::attachment_parts(parsed, raw_bytes)
                    .into_iter()
                    .map(|(part_idx, att)| {
                        let cid = parsed
                            .parts
                            .get(part_idx as usize)
                            .and_then(|p| p.content_id())
                            .map(str::to_string);
                        (cid, att)
                    })
                    .collect()
            },
        )
    }
}
