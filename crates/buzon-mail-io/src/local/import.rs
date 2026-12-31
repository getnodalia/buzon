// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Maildir++ and mbox/Thunderbird folder discovery, parsing, From-unescaping, and flag extraction.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use mail_parser::MessageParser;

use crate::local::maildir::{decode_name, keywords_of, read_keywords, split_name};

/// Backing file slice for one queued import message.
#[derive(Debug, Clone)]
pub enum ImportSource {
    File(PathBuf),
    MboxSlice { file: PathBuf, start: u64, end: u64 },
}

/// One message planned for import into a local Maildir destination folder.
#[derive(Debug, Clone)]
pub struct ImportItem {
    pub dest: String,
    pub source: ImportSource,
    pub flags: String,
    pub keywords: Vec<String>,
}

/// Decodes a Maildir or nested folder segment (Evolution `_XX` hex escapes, IMAP mUTF-7, slash stand-in).
pub fn folder_name(name: &str) -> String {
    let decoded = decode_name(name);
    let utf8 = if decoded.contains('&') {
        buzon_formats::folder_name::decode(&decoded)
    } else {
        decoded
    };
    utf8.replace('/', "\u{2215}")
}

fn collect_maildir_folder(dir: &Path, dest: &str, out: &mut Vec<ImportItem>) -> io::Result<()> {
    let kw_map = read_keywords(dir);
    for (sub, has_flags) in [("cur", true), ("new", false)] {
        let sub_dir = dir.join(sub);
        if !sub_dir.is_dir() {
            continue;
        }
        let mut entries: Vec<(String, PathBuf)> = fs::read_dir(&sub_dir)?
            .filter_map(Result::ok)
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    return None;
                }
                let path = e.path();
                path.is_file().then_some((name, path))
            })
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        for (name, path) in entries {
            let flags_raw = if has_flags { split_name(&name).1 } else { "" };
            if flags_raw.contains('T') {
                continue;
            }
            let flags: String = flags_raw
                .chars()
                .filter(|c| c.is_ascii_uppercase())
                .collect();
            let keywords = keywords_of(flags_raw, &kw_map);
            out.push(ImportItem {
                dest: dest.to_string(),
                source: ImportSource::File(path),
                flags,
                keywords,
            });
        }
    }
    Ok(())
}

fn walk_maildir(dir: &Path, prefix: &str, out: &mut Vec<ImportItem>) -> io::Result<()> {
    if dir.join("cur").is_dir() {
        let dest = if prefix.is_empty() { "INBOX" } else { prefix };
        collect_maildir_folder(dir, dest, out)?;
    }

    let mut children: Vec<(String, PathBuf)> = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if matches!(name.as_str(), "cur" | "new" | "tmp") {
                return None;
            }
            let path = e.path();
            path.is_dir().then_some((name, path))
        })
        .collect();
    children.sort_by(|a, b| a.0.cmp(&b.0));

    for (name, child) in children {
        if let Some(rest) = name.strip_prefix('.') {
            if rest.is_empty() || rest.starts_with('.') || rest.starts_with('#') {
                continue;
            }
            if child.join("cur").is_dir() {
                let decoded = rest
                    .split('.')
                    .map(folder_name)
                    .collect::<Vec<_>>()
                    .join("/");
                let dest = if prefix.is_empty() {
                    decoded
                } else {
                    format!("{prefix}/{decoded}")
                };
                collect_maildir_folder(&child, &dest, out)?;
            }
        } else {
            let seg = folder_name(&name);
            let next_prefix = if prefix.is_empty() {
                seg
            } else {
                format!("{prefix}/{seg}")
            };
            walk_maildir(&child, &next_prefix, out)?;
        }
    }
    Ok(())
}

/// Scans a Maildir/Maildir++ directory tree into ordered [`ImportItem`] entries.
pub fn plan_maildir(root: &Path) -> io::Result<Vec<ImportItem>> {
    if !root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("not a directory: {}", root.display()),
        ));
    }
    let mut out = Vec::new();
    walk_maildir(root, "", &mut out)?;
    Ok(out)
}

/// Derives the local destination folder path for an mbox file, supporting Thunderbird `.sbd` nesting.
pub fn mbox_folder(file: &Path) -> String {
    let raw_name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lower = raw_name.to_ascii_lowercase();
    let stem = if lower.ends_with(".mbox") {
        &raw_name[..raw_name.len() - 5]
    } else if lower.ends_with(".mbx") || lower.ends_with(".mbs") {
        &raw_name[..raw_name.len() - 4]
    } else {
        raw_name.as_str()
    };
    let leaf = if stem.is_empty() {
        "Imported".to_string()
    } else {
        stem.replace('/', "\u{2215}")
    };

    let mut levels = vec![leaf];
    let mut cur = file.parent();
    while let Some(dir) = cur {
        let Some(dir_name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            break;
        };
        if dir_name.len() > 4 && dir_name[dir_name.len() - 4..].eq_ignore_ascii_case(".sbd") {
            let stripped = dir_name[..dir_name.len() - 4].replace('/', "\u{2215}");
            if !stripped.is_empty() {
                levels.insert(0, stripped);
            }
            cur = dir.parent();
        } else {
            break;
        }
    }

    if levels.len() == 1 && levels[0].eq_ignore_ascii_case("inbox") {
        "INBOX".to_string()
    } else {
        levels.join("/")
    }
}

/// Scans an mbox file into ordered [`ImportItem`] byte-range entries split on `"From "` separators.
pub fn plan_mbox(file: &Path) -> io::Result<Vec<ImportItem>> {
    let dest = mbox_folder(file);
    let f = File::open(file)?;
    let total_len = f.metadata()?.len();
    let mut reader = BufReader::new(f);

    let mut starts: Vec<(u64, u64)> = Vec::new();
    let mut offset = 0u64;
    let mut blank_before = true;
    let mut line = Vec::new();

    loop {
        line.clear();
        let n = reader.read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        if blank_before && line.starts_with(b"From ") {
            starts.push((offset + n as u64, offset));
        }
        blank_before = line == b"\n" || line == b"\r\n";
        offset += n as u64;
    }

    let mut out = Vec::with_capacity(starts.len());
    for i in 0..starts.len() {
        let start = starts[i].0;
        let end = starts.get(i + 1).map_or(total_len, |next| next.1);
        out.push(ImportItem {
            dest: dest.clone(),
            source: ImportSource::MboxSlice {
                file: file.to_path_buf(),
                start,
                end,
            },
            flags: String::new(),
            keywords: Vec::new(),
        });
    }
    Ok(out)
}

/// Plans an import from either a Maildir directory or an mbox file, refusing self-import of `store_root`.
pub fn plan_source(source: &Path, store_root: &Path) -> io::Result<Vec<ImportItem>> {
    if let (Ok(src_canon), Ok(root_canon)) =
        (fs::canonicalize(source), fs::canonicalize(store_root))
    {
        if src_canon == root_canon {
            return Ok(Vec::new());
        }
    }
    if source.is_dir() {
        plan_maildir(source)
    } else {
        plan_mbox(source)
    }
}

/// Reverses mbox `From `-quoting (`>From ` -> `From `, `>>From ` -> `>From `).
pub fn unescape_from(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    for chunk in raw.split_inclusive(|&b| b == b'\n') {
        let gt_count = chunk.iter().take_while(|&&b| b == b'>').count();
        if gt_count > 0 && chunk[gt_count..].starts_with(b"From ") {
            out.extend_from_slice(&chunk[1..]);
        } else {
            out.extend_from_slice(chunk);
        }
    }
    out
}

/// Extracts Maildir flags from mbox `Status`, `X-Status`, and `X-Mozilla-Status` headers.
/// Returns `None` when the message is marked deleted/expunged and must be skipped.
pub fn mbox_flags(raw: &[u8]) -> Option<String> {
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .or_else(|| raw.windows(2).position(|w| w == b"\n\n"))
        .unwrap_or(raw.len());
    let headers = String::from_utf8_lossy(&raw[..header_end]);

    let mut flags = BTreeSet::new();
    for line in headers.lines() {
        let Some((name, val)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let val = val.trim();
        if name.eq_ignore_ascii_case("status") {
            if val.contains('R') {
                flags.insert('S');
            }
        } else if name.eq_ignore_ascii_case("x-status") {
            if val.contains('D') {
                return None;
            }
            if val.contains('F') {
                flags.insert('F');
            }
            if val.contains('A') {
                flags.insert('R');
            }
        } else if name.eq_ignore_ascii_case("x-mozilla-status") {
            let bits = u16::from_str_radix(val, 16).unwrap_or(0);
            if bits & 0x0008 != 0 {
                return None;
            }
            if bits & 0x0001 != 0 {
                flags.insert('S');
            }
            if bits & 0x0002 != 0 {
                flags.insert('R');
            }
            if bits & 0x0004 != 0 {
                flags.insert('F');
            }
            if bits & 0x1000 != 0 {
                flags.insert('P');
            }
        }
    }
    Some(flags.into_iter().collect())
}

/// Decoded raw bytes, Maildir system flags, and custom keywords for one imported message.
pub type ReadImportItem = (Vec<u8>, String, Vec<String>);

/// Loads one planned [`ImportItem`] into `(raw_bytes, flags, keywords)`, or `Ok(None)` if deleted/skipped.
pub fn read_item(item: &ImportItem) -> io::Result<Option<ReadImportItem>> {
    match &item.source {
        ImportSource::File(path) => {
            let raw = fs::read(path)?;
            Ok(Some((raw, item.flags.clone(), item.keywords.clone())))
        }
        ImportSource::MboxSlice { file, start, end } => {
            let mut f = File::open(file)?;
            f.seek(SeekFrom::Start(*start))?;
            let len = end.saturating_sub(*start) as usize;
            let mut buf = vec![0u8; len];
            f.read_exact(&mut buf)?;
            if buf.ends_with(b"\r\n") {
                buf.truncate(buf.len() - 2);
            } else if buf.ends_with(b"\n") {
                buf.truncate(buf.len() - 1);
            }
            let raw = unescape_from(&buf);
            let Some(flags) = mbox_flags(&raw) else {
                return Ok(None);
            };
            Ok(Some((raw, flags, Vec::new())))
        }
    }
}

/// Extracts a normalized lowercased `Message-ID` from raw RFC 5322 headers for import deduplication.
pub fn message_id_of(raw: &[u8]) -> Option<String> {
    let parsed = MessageParser::default().parse_headers(raw)?;
    let mid = parsed
        .message_id()?
        .trim()
        .trim_matches(|c| c == '<' || c == '>')
        .trim();
    if mid.is_empty() {
        None
    } else {
        Some(mid.to_ascii_lowercase())
    }
}
