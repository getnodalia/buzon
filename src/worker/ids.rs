// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Re-exports of stable UID hashing and Message-ID normalization from [`buzon_mail_io::ids`].

#[allow(unused_imports)]
pub(crate) use buzon_mail_io::ids::{
    first_msgid, hash_uid, merge_msgids, normalize_msgid, normalize_msgids,
};
