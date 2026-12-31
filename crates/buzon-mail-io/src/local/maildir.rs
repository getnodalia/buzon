// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Maildir++ on-disk store (`cur/`, `new/`, `tmp/`, `buzon-uids`, `dovecot-keywords`).

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Canonical inbox folder path mapped directly to the Maildir root directory.
pub const INBOX: &str = "INBOX";

const MAX_KEYWORDS: usize = 26;
static DELIVERY_SEQ: AtomicU32 = AtomicU32::new(1);

/// One scanned message entry in a Maildir folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub uid: u32,
    pub flags: String,
    pub keywords: Vec<String>,
}

impl Entry {
    /// True when the entry carries system flag character `flag` (e.g. `'S'`, `'F'`, `'R'`, `'P'`).
    pub fn has(&self, flag: char) -> bool {
        self.flags.contains(flag)
    }
}

struct FolderIndex {
    next_uid: u32,
    by_uid: BTreeMap<u32, String>,
    dirty: bool,
}

/// Maildir++ storage engine compatible with `~/.local/share/buzon/local`.
pub struct Maildir {
    root: PathBuf,
    indices: HashMap<String, FolderIndex>,
    hold_uid_files: bool,
}

/// Encodes one Maildir++ folder segment using Evolution's `_5F` / `_2E` convention.
pub fn encode_name(segment: &str) -> String {
    segment.replace('_', "_5F").replace('.', "_2E")
}

/// Decodes Evolution `_XX` ASCII hex escapes in a Maildir++ folder segment.
pub fn decode_name(encoded: &str) -> String {
    let bytes = encoded.as_bytes();
    let mut out = String::with_capacity(encoded.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'_' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                let val = (hi << 4) | lo;
                if val <= 0x7f {
                    out.push(val as char);
                    i += 3;
                    continue;
                }
            }
        }
        if let Some(ch) = encoded[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Splits a Maildir filename into `(unique_part, flags_after_2_comma)`.
pub fn split_name(name: &str) -> (&str, &str) {
    if let Some((unique, flags)) = name.split_once(":2,") {
        (unique, flags)
    } else if let Some((unique, _)) = name.split_once(':') {
        (unique, "")
    } else {
        (name, "")
    }
}

fn sort_dedup_flags(flags: &str) -> String {
    let mut chars: Vec<char> = flags.chars().collect();
    chars.sort_unstable();
    chars.dedup();
    chars.into_iter().collect()
}

fn hostname_sanitized() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "localhost".to_string())
        .replace(['/', ':'], "_")
}

fn unique_filename() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs();
    let micros = dur.subsec_micros();
    let pid = std::process::id();
    let seq = DELIVERY_SEQ.fetch_add(1, Ordering::Relaxed);
    let host = hostname_sanitized();
    format!("{secs}.M{micros}P{pid}Q{seq}.{host}")
}

fn open_private_new(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    Ok(file)
}

fn sync_dir(dir: &Path) {
    let _ = File::open(dir).and_then(|d| d.sync_all());
}

fn write_atomic_0600(path: &Path, tmp_path: &Path, contents: &[u8]) -> io::Result<()> {
    let mut file = open_private_new(tmp_path)?;
    file.write_all(contents)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp_path, path)?;
    if let Some(parent) = path.parent() {
        sync_dir(parent);
    }
    Ok(())
}

fn ensure_maildir_subdirs(dir: &Path) -> io::Result<()> {
    buzon_config::private_dir(dir)?;
    for sub in ["cur", "new", "tmp"] {
        buzon_config::private_dir(&dir.join(sub))?;
    }
    Ok(())
}

fn folder_dir(root: &Path, path: &str) -> PathBuf {
    if path == INBOX {
        root.to_path_buf()
    } else {
        let mut name = String::new();
        for seg in path.split('/') {
            name.push('.');
            name.push_str(&encode_name(seg));
        }
        root.join(name)
    }
}

fn check_path(path: &str) -> io::Result<()> {
    if path.is_empty() || path == INBOX {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid folder path: {path:?}"),
        ));
    }
    if path.split('/').any(|seg| seg.trim().is_empty()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("empty folder segment in {path:?}"),
        ));
    }
    Ok(())
}

/// Reads `dovecot-keywords` from `dir` as `(slot_0_to_25, keyword_name)` entries.
pub fn read_keywords(dir: &Path) -> HashMap<u8, String> {
    let mut out = HashMap::new();
    let Ok(text) = fs::read_to_string(dir.join("dovecot-keywords")) else {
        return out;
    };
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(n_str), Some(kw)) = (parts.next(), parts.next()) else {
            continue;
        };
        if let Ok(slot) = n_str.parse::<u8>() {
            if usize::from(slot) < MAX_KEYWORDS {
                out.insert(slot, kw.to_string());
            }
        }
    }
    out
}

fn write_keywords(dir: &Path, map: &HashMap<u8, String>) -> io::Result<()> {
    let mut sorted: Vec<(u8, &str)> = map.iter().map(|(&k, v)| (k, v.as_str())).collect();
    sorted.sort_by_key(|(k, _)| *k);
    let mut buf = String::new();
    for (slot, kw) in sorted {
        use std::fmt::Write as _;
        let _ = writeln!(&mut buf, "{slot} {kw}");
    }
    write_atomic_0600(
        &dir.join("dovecot-keywords"),
        &dir.join("dovecot-keywords.tmp"),
        buf.as_bytes(),
    )
}

/// Maps lowercase flag letters `'a'..='z'` in `flags` to keyword names via `keywords_map`.
pub fn keywords_of(flags: &str, keywords_map: &HashMap<u8, String>) -> Vec<String> {
    let mut out = Vec::new();
    for ch in flags.chars() {
        if ch.is_ascii_lowercase() {
            let slot = (ch as u8) - b'a';
            if let Some(kw) = keywords_map.get(&slot) {
                if !out
                    .iter()
                    .any(|existing: &String| existing.eq_ignore_ascii_case(kw))
                {
                    out.push(kw.clone());
                }
            }
        }
    }
    out
}

fn keyword_letters(dir: &Path, keywords: &[String], add: bool) -> io::Result<String> {
    if keywords.is_empty() {
        return Ok(String::new());
    }
    let mut map = read_keywords(dir);
    let mut changed = false;
    let mut letters = String::new();

    for kw in keywords {
        let trimmed = kw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let existing = map
            .iter()
            .find(|(_, v)| v.eq_ignore_ascii_case(trimmed))
            .map(|(&slot, _)| slot);
        if let Some(slot) = existing {
            letters.push((b'a' + slot) as char);
        } else if add {
            let free_slot = (0..MAX_KEYWORDS as u8).find(|slot| !map.contains_key(slot));
            if let Some(slot) = free_slot {
                map.insert(slot, trimmed.to_string());
                changed = true;
                letters.push((b'a' + slot) as char);
            } else {
                tracing::warn!(
                    "Maildir folder {} reached 26-keyword limit; skipping {trimmed}",
                    dir.display()
                );
            }
        }
    }

    if changed {
        write_keywords(dir, &map)?;
    }
    Ok(letters)
}

fn read_uid_file(dir: &Path) -> (u32, BTreeMap<u32, String>) {
    let mut map = BTreeMap::new();
    let mut next_uid = 1u32;
    let Ok(text) = fs::read_to_string(dir.join("buzon-uids")) else {
        return (next_uid, map);
    };
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(a), Some(b)) = (parts.next(), parts.next()) else {
            continue;
        };
        if a == "next" {
            if let Ok(n) = b.parse::<u32>() {
                next_uid = next_uid.max(n);
            }
        } else if let Ok(uid) = a.parse::<u32>() {
            map.insert(uid, b.to_string());
            next_uid = next_uid.max(uid.saturating_add(1));
        }
    }
    (next_uid.max(1), map)
}

fn write_uid_file(dir: &Path, index: &FolderIndex) -> io::Result<()> {
    let mut buf = format!("next {}\n", index.next_uid.max(1));
    for (uid, filename) in &index.by_uid {
        let unique = split_name(filename).0;
        use std::fmt::Write as _;
        let _ = writeln!(&mut buf, "{uid} {unique}");
    }
    write_atomic_0600(
        &dir.join("buzon-uids"),
        &dir.join("buzon-uids.tmp"),
        buf.as_bytes(),
    )
}

fn atomic_deliver_file(dir: &Path, raw: &[u8], flags: &str) -> io::Result<String> {
    let unique = unique_filename();
    let tmp_path = dir.join("tmp").join(&unique);
    let sorted = sort_dedup_flags(flags);
    let final_name = format!("{unique}:2,{sorted}");
    let cur_dir = dir.join("cur");
    let final_path = cur_dir.join(&final_name);

    let mut file = open_private_new(&tmp_path)?;
    file.write_all(raw)?;
    file.sync_all()?;
    drop(file);

    fs::rename(&tmp_path, &final_path)?;
    sync_dir(&cur_dir);
    Ok(final_name)
}

/// Atomically delivers `raw` into `path` under `root`, creating `path` and every ancestor prefix.
pub fn deliver_into(root: &Path, path: &str, raw: &[u8], flags: &str) -> io::Result<()> {
    buzon_config::private_dir(root)?;
    if path == INBOX {
        let dir = folder_dir(root, INBOX);
        ensure_maildir_subdirs(&dir)?;
        atomic_deliver_file(&dir, raw, flags)?;
        return Ok(());
    }
    let mut prefix = String::new();
    for seg in path.split('/') {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(seg);
        ensure_maildir_subdirs(&folder_dir(root, &prefix))?;
    }
    let dir = folder_dir(root, path);
    atomic_deliver_file(&dir, raw, flags)?;
    Ok(())
}

impl Maildir {
    /// Opens or initializes a Maildir++ store at `root`, ensuring `0700` permissions and `INBOX`/`Trash`.
    pub fn open(root: PathBuf) -> io::Result<Self> {
        buzon_config::private_dir(&root)?;
        ensure_maildir_subdirs(&folder_dir(&root, INBOX))?;
        ensure_maildir_subdirs(&folder_dir(&root, "Trash"))?;
        Ok(Self {
            root,
            indices: HashMap::new(),
            hold_uid_files: false,
        })
    }

    /// Root directory of this Maildir++ store.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Lists `INBOX` followed by all sorted decoded folder paths present on disk.
    pub fn folder_paths(&self) -> Vec<String> {
        let mut others: Vec<String> = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.root) {
            for entry in entries.filter_map(Result::ok) {
                let name = entry.file_name().to_string_lossy().into_owned();
                let Some(rest) = name.strip_prefix('.') else {
                    continue;
                };
                if rest.is_empty() || !entry.path().join("cur").is_dir() {
                    continue;
                }
                let decoded = rest
                    .split('.')
                    .map(decode_name)
                    .collect::<Vec<_>>()
                    .join("/");
                if !decoded.is_empty() {
                    others.push(decoded);
                }
            }
        }
        others.sort();
        let mut out = Vec::with_capacity(others.len() + 1);
        out.push(INBOX.to_string());
        out.extend(others);
        out
    }

    /// True when `path` has a `cur/` directory on disk.
    pub fn has_folder(&self, path: &str) -> bool {
        folder_dir(&self.root, path).join("cur").is_dir()
    }

    /// Creates a new Maildir++ folder at `path`.
    pub fn create_folder(&self, path: &str) -> io::Result<()> {
        check_path(path)?;
        let dir = folder_dir(&self.root, path);
        if dir.join("cur").is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("folder already exists: {path}"),
            ));
        }
        ensure_maildir_subdirs(&dir)
    }

    /// Renames `old` and all of its nested subfolders to `new`, updating in-memory indices.
    pub fn rename_folder(&mut self, old: &str, new: &str) -> io::Result<()> {
        check_path(new)?;
        if old == INBOX {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "INBOX cannot be renamed",
            ));
        }
        if !self.has_folder(old) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("folder not found: {old}"),
            ));
        }
        if self.has_folder(new) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("folder already exists: {new}"),
            ));
        }

        let prefix = format!("{old}/");
        let affected: Vec<String> = self
            .folder_paths()
            .into_iter()
            .filter(|p| p == old || p.starts_with(&prefix))
            .collect();

        for src_path in affected {
            let dst_path = if src_path == old {
                new.to_string()
            } else {
                format!("{new}{}", &src_path[old.len()..])
            };
            fs::rename(
                folder_dir(&self.root, &src_path),
                folder_dir(&self.root, &dst_path),
            )?;
            self.indices.remove(&src_path);
            self.indices.remove(&dst_path);
        }
        Ok(())
    }

    /// Deletes an empty non-INBOX folder without touching its subfolders.
    pub fn delete_folder(&mut self, path: &str) -> io::Result<()> {
        if path == INBOX {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "INBOX cannot be deleted",
            ));
        }
        if !self.has_folder(path) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("folder not found: {path}"),
            ));
        }
        if self.counts(path).0 > 0 {
            return Err(io::Error::new(
                io::ErrorKind::DirectoryNotEmpty,
                "folder still holds mail",
            ));
        }
        let dir = folder_dir(&self.root, path);
        fs::remove_dir_all(&dir)?;
        self.indices.remove(path);
        Ok(())
    }

    /// Enables or disables batching of `buzon-uids` flushes; flushes all dirty folders when turned off.
    pub fn hold_uid_files(&mut self, hold: bool) {
        self.hold_uid_files = hold;
        if !hold {
            let dirty_paths: Vec<String> = self
                .indices
                .iter()
                .filter(|(_, idx)| idx.dirty)
                .map(|(p, _)| p.clone())
                .collect();
            for path in dirty_paths {
                let _ = self.flush_folder(&path);
            }
        }
    }

    fn flush_folder(&mut self, path: &str) -> io::Result<()> {
        if self.hold_uid_files {
            return Ok(());
        }
        let dir = folder_dir(&self.root, path);
        if let Some(index) = self.indices.get_mut(path) {
            if index.dirty {
                write_uid_file(&dir, index)?;
                index.dirty = false;
            }
        }
        Ok(())
    }

    fn ensure_loaded(&mut self, path: &str) -> io::Result<()> {
        if !self.indices.contains_key(path) {
            self.scan(path)?;
        }
        Ok(())
    }

    /// Scans `new/` and `cur/` in `path`, promotes new arrivals, updates `buzon-uids`,
    /// and returns entries ordered by ascending UID.
    pub fn scan(&mut self, path: &str) -> io::Result<Vec<Entry>> {
        let dir = folder_dir(&self.root, path);
        let cur_dir = dir.join("cur");
        if !cur_dir.is_dir() {
            return Ok(Vec::new());
        }

        // Promote messages from new/ into cur/<unique>:2,
        let new_dir = dir.join("new");
        if new_dir.is_dir() {
            if let Ok(entries) = fs::read_dir(&new_dir) {
                for entry in entries.filter_map(Result::ok) {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with('.') {
                        continue;
                    }
                    let unique = split_name(&name).0;
                    let dst = cur_dir.join(format!("{unique}:2,"));
                    let _ = fs::rename(entry.path(), dst);
                }
            }
        }

        let mut cur_names: Vec<String> = fs::read_dir(&cur_dir)?
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.'))
            .collect();
        cur_names.sort();

        let mut by_unique: HashMap<String, String> = HashMap::with_capacity(cur_names.len());
        for name in &cur_names {
            by_unique.insert(split_name(name).0.to_string(), name.clone());
        }

        let (mut next_uid, stored) = read_uid_file(&dir);
        let stored_len = stored.len();
        let mut by_uid: BTreeMap<u32, String> = BTreeMap::new();
        let mut assigned_uniques: HashMap<String, u32> = HashMap::new();

        for (uid, unique) in stored {
            if let Some(actual_name) = by_unique.get(&unique) {
                by_uid.insert(uid, actual_name.clone());
                assigned_uniques.insert(unique, uid);
            }
        }

        let mut dirty = by_uid.len() != stored_len;
        for name in &cur_names {
            let unique = split_name(name).0;
            if !assigned_uniques.contains_key(unique) {
                let uid = next_uid.max(1);
                next_uid = uid.saturating_add(1);
                by_uid.insert(uid, name.clone());
                assigned_uniques.insert(unique.to_string(), uid);
                dirty = true;
            }
        }

        let kw_map = read_keywords(&dir);
        let entries: Vec<Entry> = by_uid
            .iter()
            .map(|(&uid, filename)| {
                let flags_raw = split_name(filename).1;
                Entry {
                    uid,
                    flags: flags_raw.to_string(),
                    keywords: keywords_of(flags_raw, &kw_map),
                }
            })
            .collect();

        self.indices.insert(
            path.to_string(),
            FolderIndex {
                next_uid,
                by_uid,
                dirty,
            },
        );
        self.flush_folder(path)?;
        Ok(entries)
    }

    fn resolve_file(&mut self, path: &str, uid: u32) -> io::Result<PathBuf> {
        self.ensure_loaded(path)?;
        let cur_dir = folder_dir(&self.root, path).join("cur");
        if let Some(name) = self.indices.get(path).and_then(|idx| idx.by_uid.get(&uid)) {
            let candidate = cur_dir.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        // Rescan once if renamed externally.
        self.scan(path)?;
        if let Some(name) = self.indices.get(path).and_then(|idx| idx.by_uid.get(&uid)) {
            let candidate = cur_dir.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("message {uid} not found in {path}"),
        ))
    }

    /// Reads the raw RFC 5322 bytes of message `uid` in `path`.
    pub fn read(&mut self, path: &str, uid: u32) -> io::Result<Vec<u8>> {
        let file = self.resolve_file(path, uid)?;
        fs::read(file)
    }

    /// Reads the current flags and keywords of message `uid` in `path`.
    pub fn entry(&mut self, path: &str, uid: u32) -> io::Result<Entry> {
        let file = self.resolve_file(path, uid)?;
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let flags_raw = split_name(&name).1;
        let kw_map = read_keywords(&folder_dir(&self.root, path));
        Ok(Entry {
            uid,
            flags: flags_raw.to_string(),
            keywords: keywords_of(flags_raw, &kw_map),
        })
    }

    /// Delivers a new message into `path` with `flags` and `keywords`, returning its assigned UID.
    pub fn deliver(
        &mut self,
        path: &str,
        raw: &[u8],
        flags: &str,
        keywords: &[String],
    ) -> io::Result<u32> {
        let dir = folder_dir(&self.root, path);
        ensure_maildir_subdirs(&dir)?;
        // Load existing index BEFORE writing so scan() cannot double-number the new file.
        self.ensure_loaded(path)?;

        let kw_letters = keyword_letters(&dir, keywords, true)?;
        let mut combined_flags = flags.to_string();
        combined_flags.push_str(&kw_letters);

        let filename = atomic_deliver_file(&dir, raw, &combined_flags)?;
        let uid = {
            let index = self
                .indices
                .entry(path.to_string())
                .or_insert_with(|| FolderIndex {
                    next_uid: 1,
                    by_uid: BTreeMap::new(),
                    dirty: true,
                });
            let uid = index.next_uid.max(1);
            index.next_uid = uid.saturating_add(1);
            index.by_uid.insert(uid, filename);
            index.dirty = true;
            uid
        };
        self.flush_folder(path)?;
        Ok(uid)
    }

    /// Adds and removes Maildir flag letters on message `uid`, keeping flags sorted and deduplicated.
    pub fn set_flags(&mut self, path: &str, uid: u32, add: &str, remove: &str) -> io::Result<()> {
        let old_path = self.resolve_file(path, uid)?;
        let old_name = old_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (unique, existing_flags) = split_name(&old_name);

        let mut next: String = existing_flags
            .chars()
            .filter(|&c| !remove.contains(c) && !add.contains(c))
            .collect();
        next.push_str(add);
        let sorted = sort_dedup_flags(&next);
        let new_name = format!("{unique}:2,{sorted}");

        if new_name != old_name {
            let new_path = folder_dir(&self.root, path).join("cur").join(&new_name);
            fs::rename(&old_path, &new_path)?;
            if let Some(index) = self.indices.get_mut(path) {
                index.by_uid.insert(uid, new_name);
            }
        }
        Ok(())
    }

    /// Sets or clears a named custom keyword in `dovecot-keywords` and updates the message filename.
    /// Returns `Ok(false)` only when adding fails due to the 26-keyword per-folder limit.
    pub fn set_keyword(
        &mut self,
        path: &str,
        uid: u32,
        keyword: &str,
        add: bool,
    ) -> io::Result<bool> {
        let dir = folder_dir(&self.root, path);
        let letters = keyword_letters(&dir, &[keyword.to_string()], add)?;
        if letters.is_empty() {
            return Ok(!add);
        }
        if add {
            self.set_flags(path, uid, &letters, "")?;
        } else {
            self.set_flags(path, uid, "", &letters)?;
        }
        Ok(true)
    }

    /// Moves message `uid` from `path` to `dest`, remapping custom keyword letters across folders.
    pub fn move_to(&mut self, path: &str, uid: u32, dest: &str) -> io::Result<u32> {
        if path == dest {
            return Ok(uid);
        }
        let dst_dir = folder_dir(&self.root, dest);
        ensure_maildir_subdirs(&dst_dir)?;
        self.ensure_loaded(dest)?;

        let src_file = self.resolve_file(path, uid)?;
        let src_name = src_file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (unique, src_flags) = split_name(&src_name);

        let src_kw_map = read_keywords(&folder_dir(&self.root, path));
        let keywords = keywords_of(src_flags, &src_kw_map);
        let dst_kw_letters = keyword_letters(&dst_dir, &keywords, true)?;

        let mut new_flags: String = src_flags
            .chars()
            .filter(|c| c.is_ascii_uppercase())
            .collect();
        new_flags.push_str(&dst_kw_letters);
        let sorted = sort_dedup_flags(&new_flags);
        let dst_name = format!("{unique}:2,{sorted}");
        let dst_file = dst_dir.join("cur").join(&dst_name);

        fs::rename(&src_file, &dst_file)?;
        if let Some(src_index) = self.indices.get_mut(path) {
            src_index.by_uid.remove(&uid);
            src_index.dirty = true;
        }
        let new_uid = {
            let dst_index = self
                .indices
                .entry(dest.to_string())
                .or_insert_with(|| FolderIndex {
                    next_uid: 1,
                    by_uid: BTreeMap::new(),
                    dirty: true,
                });
            let new_uid = dst_index.next_uid.max(1);
            dst_index.next_uid = new_uid.saturating_add(1);
            dst_index.by_uid.insert(new_uid, dst_name);
            dst_index.dirty = true;
            new_uid
        };
        self.flush_folder(path)?;
        self.flush_folder(dest)?;
        Ok(new_uid)
    }

    /// Deletes message `uid` from disk and the in-memory index without reusing its UID.
    pub fn delete(&mut self, path: &str, uid: u32) -> io::Result<()> {
        let file = self.resolve_file(path, uid)?;
        fs::remove_file(file)?;
        if let Some(index) = self.indices.get_mut(path) {
            index.by_uid.remove(&uid);
            index.dirty = true;
        }
        self.flush_folder(path)?;
        Ok(())
    }

    /// Returns ascending UIDs in `path` whose file metadata `ctime` is strictly older than `cutoff`.
    pub fn older_than(&mut self, path: &str, cutoff: i64) -> Vec<u32> {
        let Ok(entries) = self.scan(path) else {
            return Vec::new();
        };
        let cur_dir = folder_dir(&self.root, path).join("cur");
        let mut out = Vec::new();
        for entry in entries {
            let Some(name) = self
                .indices
                .get(path)
                .and_then(|idx| idx.by_uid.get(&entry.uid))
            else {
                continue;
            };
            let Ok(meta) = fs::metadata(cur_dir.join(name)) else {
                continue;
            };
            let ts = file_ctime(&meta);
            if ts < cutoff {
                out.push(entry.uid);
            }
        }
        out
    }

    /// Counts `(total, unread)` messages in `path` across `cur/` and `new/`.
    pub fn counts(&self, path: &str) -> (u32, u32) {
        let dir = folder_dir(&self.root, path);
        let mut total = 0u32;
        let mut unread = 0u32;

        if let Ok(entries) = fs::read_dir(dir.join("new")) {
            for entry in entries.filter_map(Result::ok) {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with('.') {
                    total = total.saturating_add(1);
                    unread = unread.saturating_add(1);
                }
            }
        }
        if let Ok(entries) = fs::read_dir(dir.join("cur")) {
            for entry in entries.filter_map(Result::ok) {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with('.') {
                    total = total.saturating_add(1);
                    if !split_name(&name).1.contains('S') {
                        unread = unread.saturating_add(1);
                    }
                }
            }
        }
        (total, unread)
    }
}

#[cfg(unix)]
fn file_ctime(meta: &fs::Metadata) -> i64 {
    use std::os::unix::fs::MetadataExt;
    meta.ctime()
}

#[cfg(not(unix))]
fn file_ctime(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
