// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Account folder hierarchy path encoding, nesting, and leaf validation.

use crate::folders::{Folder, FolderKind};

/// Division slash used as a display stand-in for literal `'/'` in slashed hierarchies.
pub const SLASH_STAND_IN: char = '\u{2215}';

/// How a backend encodes folder leaf names on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameStyle {
    Mutf7,
    Utf8,
    Utf8StandIn(char),
}

/// Pure validation failure returned by [`FolderHierarchy::encode_leaf`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeafError {
    Empty,
    ContainsDelimiter(char),
}

/// Describes how an account delimits, prefixes, and encodes folder paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderHierarchy {
    pub delimiter: Option<char>,
    pub prefix: String,
    pub names: NameStyle,
    pub top_level: bool,
    pub prefix_said: bool,
}

impl FolderHierarchy {
    /// Standard IMAP hierarchy using modified UTF-7 leaf encoding.
    pub fn imap(delimiter: Option<char>, prefix: Option<String>) -> Self {
        let top_level = prefix.is_some();
        Self {
            delimiter,
            prefix: prefix.unwrap_or_default(),
            names: NameStyle::Mutf7,
            top_level,
            prefix_said: true,
        }
    }

    /// Marks the namespace prefix as inferred rather than server-reported.
    pub fn unsaid(mut self) -> Self {
        self.prefix_said = false;
        self
    }

    /// Hierarchy using `'/'` with [`SLASH_STAND_IN`] escaping for literal slashes.
    pub fn slashed(top_level: bool) -> Self {
        Self {
            delimiter: Some('/'),
            prefix: String::new(),
            names: NameStyle::Utf8StandIn(SLASH_STAND_IN),
            top_level,
            prefix_said: true,
        }
    }

    /// Local Maildir hierarchy.
    pub fn maildir() -> Self {
        Self {
            delimiter: Some('/'),
            prefix: String::new(),
            names: NameStyle::Utf8,
            top_level: true,
            prefix_said: true,
        }
    }

    /// Flat inbox-only hierarchy (e.g. POP3).
    pub fn inbox_only() -> Self {
        Self {
            delimiter: None,
            prefix: String::new(),
            names: NameStyle::Utf8,
            top_level: false,
            prefix_said: true,
        }
    }

    /// Infers an IMAP hierarchy from cached folder paths when the server namespace is unknown.
    pub fn inferred(folders: &[Folder]) -> Self {
        let delimiter = ['/', '.', '\\']
            .into_iter()
            .find(|&sep| folders.iter().any(|f| f.path.contains(sep)))
            .unwrap_or('/');

        let inbox_prefix = format!("INBOX{delimiter}");
        let mut has_custom = false;
        let mut all_under_inbox = true;
        for folder in folders {
            if folder.kind == FolderKind::Custom {
                has_custom = true;
                if folder.path.len() < inbox_prefix.len()
                    || !folder
                        .path
                        .get(..inbox_prefix.len())
                        .is_some_and(|head| head.eq_ignore_ascii_case(&inbox_prefix))
                {
                    all_under_inbox = false;
                    break;
                }
            }
        }
        let prefix = if has_custom && all_under_inbox {
            inbox_prefix
        } else {
            String::new()
        };
        Self::imap(Some(delimiter), Some(prefix)).unsaid()
    }

    /// True when the account supports nested subfolders.
    pub fn nests(&self) -> bool {
        self.delimiter.is_some()
    }

    /// True when `child` is strictly nested under `parent`.
    pub fn is_under(&self, child: &str, parent: &str) -> bool {
        let Some(sep) = self.delimiter else {
            return false;
        };
        let Some(rest) = child.strip_prefix(parent) else {
            return false;
        };
        let Some(tail) = rest.strip_prefix(sep) else {
            return false;
        };
        !tail.is_empty()
    }

    /// Returns the parent folder path, or `""` for top-level folders (including under namespace prefix).
    pub fn parent(&self, path: &str) -> String {
        let Some(sep) = self.delimiter else {
            return String::new();
        };
        let Some((head, _)) = path.rsplit_once(sep) else {
            return String::new();
        };
        if self.prefix.strip_suffix(sep) == Some(head) {
            return String::new();
        }
        head.to_string()
    }

    /// Returns the final encoded path segment of `path`.
    pub fn leaf<'a>(&self, path: &'a str) -> &'a str {
        if let Some(sep) = self.delimiter {
            if let Some((_, leaf)) = path.rsplit_once(sep) {
                return leaf;
            }
        }
        if !self.prefix.is_empty() {
            if let Some(stripped) = path.strip_prefix(self.prefix.as_str()) {
                return stripped;
            }
        }
        path
    }

    /// Builds a child folder path beneath `parent` (or at top level when `parent` is empty).
    pub fn child(&self, parent: &str, leaf: &str) -> Option<String> {
        if parent.is_empty() {
            self.top_level.then(|| format!("{}{leaf}", self.prefix))
        } else {
            self.delimiter.map(|sep| format!("{parent}{sep}{leaf}"))
        }
    }

    /// Validates and encodes a user-typed leaf folder name for this hierarchy.
    pub fn encode_leaf(&self, typed: &str) -> Result<String, LeafError> {
        let trimmed = typed.trim();
        if trimmed.is_empty() {
            return Err(LeafError::Empty);
        }
        if let (NameStyle::Utf8StandIn(stand_in), Some(sep)) = (self.names, self.delimiter) {
            let mut to_buf = [0u8; 4];
            return Ok(trimmed.replace(sep, stand_in.encode_utf8(&mut to_buf)));
        }
        if let Some(sep) = self.delimiter {
            if trimmed.contains(sep) {
                return Err(LeafError::ContainsDelimiter(sep));
            }
        }
        match self.names {
            NameStyle::Mutf7 => Ok(buzon_formats::folder_name::encode(trimmed)),
            NameStyle::Utf8 | NameStyle::Utf8StandIn(_) => Ok(trimmed.to_string()),
        }
    }

    /// Decodes a leaf segment into a user-visible display name.
    pub fn name_of(&self, leaf: &str) -> String {
        match self.names {
            NameStyle::Mutf7 => buzon_formats::folder_name::decode(leaf),
            NameStyle::Utf8 | NameStyle::Utf8StandIn(_) => leaf.to_string(),
        }
    }
}

/// Converts a slashed-hierarchy leaf back into a display name containing `'/'`.
pub fn slashed_name(leaf: &str) -> String {
    leaf.replace(SLASH_STAND_IN, "/")
}

/// Converts a display name containing `'/'` into a slashed-hierarchy leaf.
pub fn slashed_leaf(name: &str) -> String {
    name.replace('/', &SLASH_STAND_IN.to_string())
}
