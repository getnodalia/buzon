// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Buzón's interface on Nodalia UI. Each view draws what it is given into a
//! `Ui` and reports what the person did; the application around it decides what
//! that means. Nothing here touches the network, the disk or a toolkit.
//!
//! The body of a message is web content, so the reader only reserves its place
//! (see [`reader::Body`]) for the host to put a web view there.

pub mod composer;
pub mod list;
pub mod look;
pub mod reader;
pub mod sidebar;
mod widgets;
pub mod window;

pub use widgets::Icon;
