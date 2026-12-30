// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Message tags, IMAP keyword mapping, CSS class generation, and persistence (`tags.toml`).

use std::fmt::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{config_file, read_toml, save_private_toml};

/// Default palette of tag hex colors.
pub const TAG_COLORS: &[&str] = &[
    "#1c71d8", "#2ec27e", "#f5c211", "#e66100", "#c01c28", "#813d9c", "#865e3c", "#77767b",
];

/// User-defined or server-discovered message tag (`[[tags]]` in `tags.toml`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub name: String,
    pub keyword: String,
    pub color: String,
}

/// Top-level `tags.toml` document.
#[derive(Default, Serialize, Deserialize)]
pub struct TagsFile {
    #[serde(default)]
    pub tags: Vec<Tag>,
}

fn is_keyword_char(c: char) -> bool {
    c.is_ascii_graphic()
        && !matches!(
            c,
            '(' | ')' | '{' | '}' | '"' | '\\' | '%' | '*' | ']' | '['
        )
}

/// Convert an IMAP keyword into a safe CSS class name (`tag-...`).
pub fn tag_css_class(keyword: &str) -> String {
    let mut out = String::from("tag-");
    for ch in keyword.to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else {
            let _ = write!(&mut out, "_{:x}", ch as u32);
        }
    }
    out
}

impl Tag {
    /// True when `s` is a valid non-empty IMAP keyword atom.
    pub fn valid_keyword(s: &str) -> bool {
        !s.is_empty() && s.chars().all(is_keyword_char)
    }

    /// Derive a valid IMAP keyword atom from a human tag name.
    pub fn keyword_for(name: &str) -> String {
        name.trim()
            .chars()
            .map(|c| if c == ' ' { '_' } else { c })
            .filter(|&c| is_keyword_char(c))
            .collect()
    }

    /// Safe CSS class name for this tag.
    pub fn css_class(&self) -> String {
        tag_css_class(&self.keyword)
    }

    /// Derive a human-readable display name for an IMAP keyword (handling Thunderbird `$label1..5`).
    pub fn name_for_keyword(keyword: &str) -> String {
        match keyword.to_ascii_lowercase().as_str() {
            "$label1" => return "Important".to_owned(),
            "$label2" => return "Work".to_owned(),
            "$label3" => return "Personal".to_owned(),
            "$label4" => return "To Do".to_owned(),
            "$label5" => return "Later".to_owned(),
            _ => {}
        }
        let cleaned = keyword.trim_start_matches('$');
        let words: Vec<String> = cleaned
            .split(['_', '-'])
            .filter(|s| !s.is_empty())
            .map(|seg| {
                let mut chars = seg.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().chain(chars).collect(),
                    None => String::new(),
                }
            })
            .collect();
        if words.is_empty() {
            keyword.to_owned()
        } else {
            words.join(" ")
        }
    }

    /// Pick a color for `keyword`, honoring Thunderbird `$label1..5` and avoiding `taken` colors.
    pub fn color_for_keyword(keyword: &str, taken: &[String]) -> String {
        match keyword.to_ascii_lowercase().as_str() {
            "$label1" => return TAG_COLORS[4].to_owned(),
            "$label2" => return TAG_COLORS[3].to_owned(),
            "$label3" => return TAG_COLORS[1].to_owned(),
            "$label4" => return TAG_COLORS[0].to_owned(),
            "$label5" => return TAG_COLORS[5].to_owned(),
            _ => {}
        }
        for &color in TAG_COLORS {
            if !taken.iter().any(|t| t.eq_ignore_ascii_case(color)) {
                return color.to_owned();
            }
        }
        TAG_COLORS[taken.len() % TAG_COLORS.len()].to_owned()
    }
}

fn tags_path() -> Option<PathBuf> {
    config_file("tags.toml")
}

/// Load tags from `tags.toml`.
pub fn load_tags() -> Vec<Tag> {
    read_toml::<TagsFile>(tags_path())
        .map(|f| f.tags)
        .unwrap_or_default()
}

/// Save tags to `tags.toml` with private permissions.
pub fn save_tags(tags: &[Tag]) {
    save_private_toml(
        tags_path(),
        &TagsFile {
            tags: tags.to_vec(),
        },
        "tags",
        false,
    );
}
