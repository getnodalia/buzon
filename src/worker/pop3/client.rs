// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Re-exports of the async POP3 client from [`buzon_mail_io::pop3::client`].

#[allow(unused_imports)]
pub(crate) use buzon_mail_io::pop3::client::{parse_uidl, strip_crlf, unstuffed, Pop3};
