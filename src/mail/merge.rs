// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Application-level mail merge adapter over [`buzon_formats::merge`].

use std::fs::File;
use std::io::Read;
use std::path::Path;

pub(crate) use buzon_formats::merge::{
    draft_field_address, is_field, CsvError, GroupColumns, Letter, Missing, Place, Table,
};

use crate::config::ComposeFormat;
use crate::contacts::Contact;
use crate::i18n::{i18n, i18n_f};

const HEADER_SCAN_LIMIT: u64 = 64 * 1024;

fn blank_column_name(n: usize) -> String {
    i18n_f("Column {n}", &[("n", &n.to_string())])
}

fn is_valid_address(candidate: &str) -> bool {
    candidate.contains('@') && crate::worker::invalid_recipient(candidate).is_none()
}

pub(crate) fn parse_csv(bytes: &[u8]) -> Result<Table, String> {
    buzon_formats::merge::parse_csv(bytes, blank_column_name).map_err(|err| match err {
        CsvError::Empty => i18n("The file is empty."),
        CsvError::HeaderOnly => i18n("The file has no rows below its first."),
    })
}

pub(crate) fn group_table(members: &[Contact]) -> Table {
    let name = i18n("Name");
    let first_name = i18n("First Name");
    let last_name = i18n("Last Name");
    let email = i18n("Email");
    let cols = GroupColumns {
        name: &name,
        first_name: &first_name,
        last_name: &last_name,
        email: &email,
    };
    buzon_formats::merge::group_table(
        members.iter().map(|c| (c.name.as_str(), c.email.as_str())),
        cols,
    )
}

pub(crate) fn group_columns(addresses: bool) -> Vec<String> {
    if addresses {
        vec![i18n("Email")]
    } else {
        vec![
            i18n("Name"),
            i18n("First Name"),
            i18n("Last Name"),
            i18n("Email"),
        ]
    }
}

pub(crate) fn csv_columns(path: &Path, addresses: bool) -> Vec<String> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if file
        .take(HEADER_SCAN_LIMIT)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return Vec::new();
    }
    buzon_formats::merge::csv_columns_from_bytes(
        &bytes,
        addresses,
        blank_column_name,
        is_valid_address,
    )
}

pub(crate) fn fields_from_draft(field: &str) -> String {
    buzon_formats::merge::fields_from_draft_with(
        field,
        crate::worker::parse_recipients,
        crate::worker::format_recipient,
    )
}

pub(crate) fn address_column(table: &Table) -> Option<usize> {
    table.address_column(is_valid_address)
}

pub(crate) fn letter_for(
    table: &Table,
    letter: &Letter,
    row: usize,
    format: ComposeFormat,
    blank: bool,
) -> Letter {
    let html_body = matches!(format, ComposeFormat::Rich | ComposeFormat::Html);
    table.letter_for(letter, row, html_body, blank)
}

pub(crate) fn sendable(letter: &Letter) -> bool {
    !crate::worker::parse_recipients(&letter.to).is_empty()
        && crate::worker::invalid_recipient(&letter.to).is_none()
}

pub(crate) fn preview_text(letter: &Letter, format: ComposeFormat) -> String {
    match format {
        ComposeFormat::Html => buzon_formats::markdown::html_to_text(&letter.body),
        ComposeFormat::Markdown => letter.body.clone(),
        ComposeFormat::Rich | ComposeFormat::Plain => letter.text.clone(),
    }
}
