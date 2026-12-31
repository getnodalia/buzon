// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Re-exports of the cross-account local archival copier from [`buzon_mail_io::local::copy`].

#[allow(unused_imports)]
pub(crate) use buzon_mail_io::local::copy::{
    copy, forget, pending_total, register, register_at, set_pending, DELIVERED,
};
