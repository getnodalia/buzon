// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Re-exports of TLS policy helpers from [`buzon_mail_io::tls`].

#[allow(unused_imports)]
pub(crate) use buzon_mail_io::tls::{is_hostname_mismatch, is_loopback_host, tls_connector};
