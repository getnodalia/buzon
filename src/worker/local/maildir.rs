// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Re-exports of Maildir++ storage from [`buzon_mail_io::local::maildir`].

#[allow(unused_imports)]
pub(super) use buzon_mail_io::local::maildir::{
    decode_name, deliver_into, encode_name, keywords_of, read_keywords, split_name, Entry, Maildir,
    INBOX,
};
