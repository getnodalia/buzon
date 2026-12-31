// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Cross-account "On This Computer" archival copier and append-only copy ledger.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use buzon_cache::{Cache, CopyKey};
use buzon_config::accounts::{local_mail_dir, AccountConfig};
use buzon_models::FolderKind;
use tokio::sync::Notify;

use crate::local::maildir::deliver_into;

struct Target {
    root: PathBuf,
    top: String,
    ledger: PathBuf,
}

static TARGETS: LazyLock<Mutex<HashMap<u32, Target>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static PENDING: LazyLock<Mutex<HashMap<u32, usize>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Signaled whenever an archival copy is delivered or the pending count changes.
pub static DELIVERED: Notify = Notify::const_new();

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Sanitizes an account email address into a safe ledger filename under `buzon-copied/`.
pub fn ledger_name(email: &str) -> String {
    let mut name: String = email
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '-' | '_' | '+') {
                c
            } else {
                '_'
            }
        })
        .collect();
    name.push_str(".txt");
    name
}

/// Reads previously recorded copy keys from an append-only ledger file.
pub fn read_ledger(path: &Path) -> Vec<CopyKey> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.split('\t');
        match parts.next() {
            Some("id") => {
                if let Some(mid) = parts.next() {
                    if !mid.is_empty() {
                        out.push((mid.to_string(), String::new(), 0));
                    }
                }
            }
            Some("at") => {
                if let (Some(folder), Some(uid_str)) = (parts.next(), parts.next()) {
                    if let Ok(uid) = uid_str.parse::<u32>() {
                        out.push((String::new(), folder.to_string(), uid));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Appends one copy key to the `0600` ledger file, creating its parent `0700` directory if needed.
pub fn append_ledger(path: &Path, key: &CopyKey) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        buzon_config::private_dir(parent)?;
    }
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    if !key.0.is_empty() {
        writeln!(file, "id\t{}", key.0)?;
    } else {
        writeln!(file, "at\t{}\t{}", key.1, key.2)?;
    }
    Ok(())
}

fn top_folder(account: &AccountConfig) -> String {
    let label = account.display_label();
    let trimmed = label.trim();
    let base = if trimmed.is_empty() {
        account.email.as_str()
    } else {
        trimmed
    };
    base.replace('/', "\u{2215}")
}

/// Maps a remote server folder path and optional role to a clean local subfolder path.
pub fn local_name(path: &str, kind: Option<FolderKind>) -> String {
    if kind == Some(FolderKind::Inbox) || path.eq_ignore_ascii_case("INBOX") {
        return "Inbox".to_string();
    }
    let segments: Vec<&str> = if path.contains('/') {
        path.split('/').collect()
    } else if path.len() > 6 && path[..6].eq_ignore_ascii_case("INBOX.") {
        path[6..].split('.').collect()
    } else {
        vec![path]
    };
    let decoded: Vec<String> = segments
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(|s| buzon_formats::folder_name::decode(s).replace('/', "\u{2215}"))
        .collect();
    if decoded.is_empty() {
        "Inbox".to_string()
    } else {
        decoded.join("/")
    }
}

/// Registers an account for local archival copying under the default local Maildir root.
pub fn register(account_id: u32, account: &AccountConfig) {
    match local_mail_dir() {
        Some(root) => register_at(account_id, account, root),
        None => forget(account_id),
    }
}

/// Registers an account for local archival copying under an explicit Maildir `root`.
pub fn register_at(account_id: u32, account: &AccountConfig, root: PathBuf) {
    if !account.copy_to_local || account.is_local() {
        lock_unpoison(&TARGETS).remove(&account_id);
        set_pending(account_id, 0);
        return;
    }
    let ledger = root.join("buzon-copied").join(ledger_name(&account.email));
    let keys = read_ledger(&ledger);
    if !keys.is_empty() {
        if let Ok(cache) = Cache::open() {
            if cache.local_copy_count(account_id) < keys.len() {
                cache.note_local_copies(account_id, &keys);
            }
        }
    }
    let top = top_folder(account);
    lock_unpoison(&TARGETS).insert(account_id, Target { root, top, ledger });
}

/// Unregisters an account and clears its pending copy count.
pub fn forget(account_id: u32) {
    lock_unpoison(&TARGETS).remove(&account_id);
    set_pending(account_id, 0);
}

/// Updates the pending copy count for `account_id` and signals [`DELIVERED`] if it changed.
pub fn set_pending(account_id: u32, left: usize) {
    let changed = {
        let mut map = lock_unpoison(&PENDING);
        let prev = map.get(&account_id).copied().unwrap_or(0);
        if left == 0 {
            map.remove(&account_id);
        } else {
            map.insert(account_id, left);
        }
        prev != left
    };
    if changed {
        DELIVERED.notify_one();
    }
}

/// Total number of messages still waiting to be copied across all accounts.
pub fn pending_total() -> usize {
    lock_unpoison(&PENDING).values().sum()
}

/// Copies a fetched raw message into the local Maildir archive if registered and not yet copied.
pub fn copy(cache: &Cache, account_id: u32, path: &str, uid: u32, raw: &[u8]) {
    let (root, top, ledger) = {
        let map = lock_unpoison(&TARGETS);
        let Some(target) = map.get(&account_id) else {
            return;
        };
        (
            target.root.clone(),
            target.top.clone(),
            target.ledger.clone(),
        )
    };

    let (unread, starred, message_id) =
        cache
            .message_state(account_id, path, uid)
            .unwrap_or((false, false, String::new()));
    let key: CopyKey = (message_id, path.to_string(), uid);
    if cache.is_local_copy(account_id, &key) {
        return;
    }

    let kind = cache
        .load_folders(account_id)
        .into_iter()
        .find(|f| f.path == path)
        .map(|f| f.kind);
    let dest = format!("{top}/{}", local_name(path, kind));

    let mut flags = String::new();
    if starred {
        flags.push('F');
    }
    if !unread {
        flags.push('S');
    }

    match deliver_into(&root, &dest, raw, &flags) {
        Ok(()) => {
            if let Err(err) = append_ledger(&ledger, &key) {
                tracing::warn!("append copy ledger failed: {err}");
            }
            cache.note_local_copy(account_id, &key);
            {
                let mut pending = lock_unpoison(&PENDING);
                if let Some(left) = pending.get_mut(&account_id) {
                    *left = left.saturating_sub(1);
                    if *left == 0 {
                        pending.remove(&account_id);
                    }
                }
            }
            DELIVERED.notify_one();
        }
        Err(err) => {
            tracing::warn!("local archival copy to {dest} failed: {err}");
        }
    }
}
