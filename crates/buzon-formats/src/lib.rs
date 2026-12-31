// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Mail formats, written from the public standards. Nothing here touches the
//! network, the disk or the interface. See `docs/REWRITE.md`.

pub mod attachment_reminder;
pub mod attribution;
pub mod content_line;
pub mod direction;
pub mod find_urls;
pub mod flowed;
pub mod folder_name;
pub mod header_value;
pub mod html;
pub mod invite;
pub mod link_clean;
pub mod mailto;
pub mod markdown;
pub mod merge;
pub mod message_file;
pub mod mime_base64;
pub mod outlook_msg;
pub mod percent;
pub mod pgp;
pub mod quote;
pub mod reader;
pub mod receipt;
pub mod sensitivity;
pub mod text_value;
pub mod unsubscribe;
pub mod verify;
