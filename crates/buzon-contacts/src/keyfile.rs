// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure-Rust `.ini` / `.source` keyfile parser and writer compatible with GLib `GKeyFile`.

/// A single entry inside a keyfile group: either a key-value pair or a preserved comment.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    Pair { key: String, raw_value: String },
    Comment(String),
}

/// A named `[Group]` section in a keyfile.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Group {
    name: String,
    entries: Vec<Entry>,
}

/// In-memory representation of a desktop/EDS `.ini` keyfile that preserves group order,
/// key order, unknown keys, and comments when modified and serialized back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyFile {
    leading_comments: Vec<String>,
    groups: Vec<Group>,
}

impl KeyFile {
    /// Creates an empty keyfile.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses a `.ini` / `.source` string into a `KeyFile`.
    pub fn parse(input: &str) -> Result<Self, String> {
        let mut kf = Self::new();
        let mut current: Option<usize> = None;

        for raw_line in input.lines() {
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.starts_with('#') {
                if let Some(idx) = current {
                    kf.groups[idx]
                        .entries
                        .push(Entry::Comment(line.to_string()));
                } else {
                    kf.leading_comments.push(line.to_string());
                }
                continue;
            }
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                let name = trimmed[1..trimmed.len() - 1].to_string();
                if name.is_empty() {
                    return Err("empty group name in keyfile".into());
                }
                if let Some(idx) = kf.groups.iter().position(|g| g.name == name) {
                    current = Some(idx);
                } else {
                    kf.groups.push(Group {
                        name,
                        entries: Vec::new(),
                    });
                    current = Some(kf.groups.len() - 1);
                }
                continue;
            }
            let Some((raw_key, raw_val)) = line.split_once('=') else {
                return Err(format!("malformed keyfile line: {line}"));
            };
            let Some(idx) = current else {
                return Err(format!("key outside any group: {line}"));
            };
            let key = raw_key.trim().to_string();
            let raw_value = raw_val.trim_start_matches([' ', '\t']).to_string();
            if let Some(Entry::Pair {
                raw_value: existing,
                ..
            }) = kf.groups[idx]
                .entries
                .iter_mut()
                .find(|e| matches!(e, Entry::Pair { key: k, .. } if k == &key))
            {
                *existing = raw_value;
            } else {
                kf.groups[idx].entries.push(Entry::Pair { key, raw_value });
            }
        }
        Ok(kf)
    }

    /// Parses `input` leniently, returning an empty keyfile on error or blank input.
    pub fn parse_lossy(input: &str) -> Self {
        if input.trim().is_empty() {
            return Self::new();
        }
        Self::parse(input).unwrap_or_default()
    }

    /// Returns `true` when the named group exists.
    pub fn has_group(&self, group: &str) -> bool {
        self.groups.iter().any(|g| g.name == group)
    }

    /// Returns `true` when `key` exists in `group`.
    pub fn has_key(&self, group: &str, key: &str) -> bool {
        self.raw_value(group, key).is_some()
    }

    /// Returns the raw (un-unescaped) value for `(group, key)`.
    pub fn raw_value(&self, group: &str, key: &str) -> Option<&str> {
        let g = self.groups.iter().find(|g| g.name == group)?;
        g.entries.iter().find_map(|entry| match entry {
            Entry::Pair { key: k, raw_value } if k == key => Some(raw_value.as_str()),
            _ => None,
        })
    }

    /// Returns the unescaped string value for `(group, key)`.
    pub fn string(&self, group: &str, key: &str) -> Option<String> {
        self.raw_value(group, key).map(unescape_value)
    }

    /// Returns the trimmed string value for `(group, key)`, or `None` when absent or blank.
    pub fn non_empty(&self, group: &str, key: &str) -> Option<String> {
        let val = self.string(group, key)?;
        let trimmed = val.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    /// Returns the boolean value for `(group, key)` (`true`/`1` or `false`/`0`).
    pub fn boolean(&self, group: &str, key: &str) -> Option<bool> {
        match self.raw_value(group, key)?.trim() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        }
    }

    /// Returns the signed 32-bit integer value for `(group, key)`.
    pub fn integer(&self, group: &str, key: &str) -> Option<i32> {
        self.raw_value(group, key)?.trim().parse().ok()
    }

    /// Sets a string value in `group`, updating in-place or appending at the end of the group.
    pub fn set_string(&mut self, group: &str, key: &str, value: &str) {
        self.set_raw(group, key, escape_value(value));
    }

    /// Sets a boolean value (`"true"` or `"false"`) in `group`.
    pub fn set_boolean(&mut self, group: &str, key: &str, value: bool) {
        self.set_raw(
            group,
            key,
            if value {
                "true".to_string()
            } else {
                "false".to_string()
            },
        );
    }

    /// Sets an integer value in `group`.
    pub fn set_integer(&mut self, group: &str, key: &str, value: i32) {
        self.set_raw(group, key, value.to_string());
    }

    /// Removes `key` from `group` if present.
    pub fn remove_key(&mut self, group: &str, key: &str) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.name == group) {
            g.entries
                .retain(|e| !matches!(e, Entry::Pair { key: k, .. } if k == key));
        }
    }

    /// Serializes the keyfile using GLib `GKeyFile` formatting: LF line endings,
    /// one blank line between groups, and a single trailing newline.
    pub fn to_data(&self) -> String {
        let mut out = String::new();
        for comment in &self.leading_comments {
            out.push_str(comment);
            out.push('\n');
        }
        for (idx, group) in self.groups.iter().enumerate() {
            if idx > 0 || !self.leading_comments.is_empty() {
                out.push('\n');
            }
            out.push('[');
            out.push_str(&group.name);
            out.push_str("]\n");
            for entry in &group.entries {
                match entry {
                    Entry::Pair { key, raw_value } => {
                        out.push_str(key);
                        out.push('=');
                        out.push_str(raw_value);
                        out.push('\n');
                    }
                    Entry::Comment(line) => {
                        out.push_str(line);
                        out.push('\n');
                    }
                }
            }
        }
        out
    }

    fn set_raw(&mut self, group: &str, key: &str, raw_value: String) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.name == group) {
            if let Some(Entry::Pair {
                raw_value: existing,
                ..
            }) = g
                .entries
                .iter_mut()
                .find(|e| matches!(e, Entry::Pair { key: k, .. } if k == key))
            {
                *existing = raw_value;
            } else {
                g.entries.push(Entry::Pair {
                    key: key.to_string(),
                    raw_value,
                });
            }
        } else {
            self.groups.push(Group {
                name: group.to_string(),
                entries: vec![Entry::Pair {
                    key: key.to_string(),
                    raw_value,
                }],
            });
        }
    }
}

/// Convenience helper: reads the trimmed string value of `(group, key)` from raw INI `data`,
/// returning `None` if parsing fails, the key is missing, or the value is empty.
pub fn keyfile_value(data: &str, group: &str, key: &str) -> Option<String> {
    KeyFile::parse(data).ok()?.non_empty(group, key)
}

fn escape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for (idx, ch) in value.char_indices() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ' ' if idx == 0 => out.push_str("\\s"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}
