// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Localized reply attribution wrapper over [`buzon_formats::attribution`].

use crate::datefmt;
use crate::i18n::i18n;

pub(crate) fn default_template() -> String {
    i18n(buzon_formats::attribution::DEFAULT_TEMPLATE)
}

pub(crate) fn stored_template(text: &str) -> String {
    buzon_formats::attribution::stored_template(text, &default_template())
}

pub(crate) fn attribution(
    template: &str,
    name: &str,
    address: &str,
    ts: i64,
    label: &str,
) -> String {
    let (date, time) = if ts > 0 {
        (datefmt::day_month_year(ts), datefmt::time(ts))
    } else {
        (label.to_owned(), String::new())
    };
    buzon_formats::attribution::format(template, &default_template(), name, address, &date, &time)
}
