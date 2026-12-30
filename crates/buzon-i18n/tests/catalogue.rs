// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The Spanish catalogue translates everything the template lists.

use std::collections::HashMap;
use std::path::Path;

struct Entry {
    /// The `msgstr` lines: one, or one for each plural form.
    translations: Vec<String>,
    fuzzy: bool,
}

/// The entries of a `.po` file by `msgid`, without the header and the obsolete
/// ones. Strings keep their escapes: they are only ever compared as written.
fn entries(name: &str) -> HashMap<String, Entry> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../po")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    let mut entries = HashMap::new();
    for block in text.split("\n\n") {
        let mut id = String::new();
        let mut translations: Vec<String> = Vec::new();
        let mut fuzzy = false;
        let mut current: Option<&mut String> = None;
        let mut skipped = String::new();
        for line in block.lines() {
            if line.starts_with("#,") {
                fuzzy |= line.contains("fuzzy");
                continue;
            }
            if line.starts_with('#') {
                continue;
            }
            let quoted = if line.starts_with('"') {
                line
            } else {
                let (keyword, rest) = line.split_once(' ').unwrap_or((line, ""));
                current = Some(match keyword {
                    "msgid" => &mut id,
                    k if k.starts_with("msgstr") => {
                        translations.push(String::new());
                        translations.last_mut().expect("just pushed")
                    }
                    _ => &mut skipped,
                });
                rest
            };
            let inner = quoted
                .strip_prefix('"')
                .and_then(|q| q.strip_suffix('"'))
                .unwrap_or_else(|| panic!("{name}: not a string: {line}"));
            current
                .as_deref_mut()
                .unwrap_or_else(|| panic!("{name}: string without a keyword: {line}"))
                .push_str(inner);
        }
        if !id.is_empty() {
            entries.insert(
                id,
                Entry {
                    translations,
                    fuzzy,
                },
            );
        }
    }
    entries
}

#[test]
fn spanish_translates_the_whole_template() {
    let template = entries("buzon.pot");
    let spanish = entries("es.po");
    assert!(template.len() > 1000, "only {} messages", template.len());
    let mut missing: Vec<&str> = template
        .keys()
        .filter(|id| {
            !spanish.get(*id).is_some_and(|entry| {
                !entry.fuzzy
                    && !entry.translations.is_empty()
                    && entry.translations.iter().all(|t| !t.is_empty())
            })
        })
        .map(String::as_str)
        .collect();
    missing.sort_unstable();
    assert!(missing.is_empty(), "untranslated in es.po: {missing:#?}");
}
