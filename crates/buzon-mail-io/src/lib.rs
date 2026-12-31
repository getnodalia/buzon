// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure-Rust mail composition, Maildir++ local storage, POP3 protocol client,
//! TLS helpers, and stable message-ID/UID derivation for Buzón.

pub mod compose;
pub mod ids;
pub mod local;
pub mod pop3;
pub mod rng;
pub mod sync;
pub mod tls;
