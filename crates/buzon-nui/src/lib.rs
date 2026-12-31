// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Buzón's interface on Nodalia UI. Each view draws what it is given into a
//! `Ui` and reports what the person did; the application around it decides what
//! that means. Nothing here touches the network, the disk or a toolkit.
//!
//! The body of a message is web content, so the reader only reserves its place
//! (see [`reader::Body`]) for the host to put a web view there.

pub mod about;
pub mod composer;
pub mod contacts;
pub mod dialog;
pub mod filter_editor;
pub mod form;
pub mod gallery;
pub mod list;
pub mod look;
pub mod menu;
pub mod palette;
pub mod preferences;
pub mod reader;
pub mod sidebar;
pub mod toast;
pub mod welcome;
mod widgets;
pub mod window;

pub use widgets::{has_icon, Icon};
