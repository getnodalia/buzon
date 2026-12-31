// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! GLib timezone and clock adapter over [`buzon_formats::invite`].

use gtk::glib;

pub(crate) use buzon_formats::invite::fold;

use crate::models::Invite;

fn resolve_glib_tz(
    tzid: Option<&str>,
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
) -> Option<i64> {
    let tz = match tzid {
        Some(id) => glib::TimeZone::from_identifier(Some(id))?,
        None => glib::TimeZone::local(),
    };
    glib::DateTime::new(&tz, year, month, day, hour, minute, f64::from(second))
        .ok()
        .map(|dt| dt.to_unix())
}

pub(crate) fn detect(parsed: &mail_parser::Message<'_>) -> Option<Invite> {
    buzon_formats::invite::detect(parsed, resolve_glib_tz)
}

pub(crate) fn detect_raw(raw: &[u8]) -> Option<Invite> {
    buzon_formats::invite::detect_raw(raw, resolve_glib_tz)
}

pub(crate) fn reply_ics(invite: &Invite, name: &str, email: &str, status: &str) -> String {
    buzon_formats::invite::reply_ics(invite, name, email, status, crate::datefmt::now())
}
