// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure-Rust sync helpers shared across IMAP, JMAP, and Microsoft Graph mail backends:
//! folder ordering, cache window/listing reconciliation, PGP preview detection, and backfill queueing.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use buzon_models::{FolderKind, Message, ENCRYPTED_PREVIEW};

/// Grace period before pruning cached messages absent from a full server listing (10 minutes).
pub const LISTING_GRACE_SECS: i64 = 600;

/// Trust window before re-opening a folder triggers another full server listing (15 minutes).
pub const RELIST_AFTER: Duration = Duration::from_secs(15 * 60);

/// Returns `Some(ENCRYPTED_PREVIEW)` if a collapsed body preview looks like a PGP stub or armor.
pub fn pgp_preview(collapsed: &str) -> Option<String> {
    let trimmed = collapsed.trim();
    let lower = trimmed.to_ascii_lowercase();
    let stub = lower.trim_start_matches("version:").trim();
    if stub == "1" || trimmed.starts_with("-----BEGIN PGP MESSAGE-----") {
        Some(ENCRYPTED_PREVIEW.to_string())
    } else {
        None
    }
}

/// Canonical sidebar sort position for a [`FolderKind`].
pub fn folder_order(kind: FolderKind) -> u8 {
    match kind {
        FolderKind::Inbox => 0,
        FolderKind::Starred => 1,
        FolderKind::Drafts => 2,
        FolderKind::Templates => 3,
        FolderKind::Sent => 4,
        FolderKind::Archive => 5,
        FolderKind::Junk => 6,
        FolderKind::Trash => 7,
        FolderKind::Snoozed => 8,
        FolderKind::Custom => 9,
    }
}

/// True when the sidebar badge for `kind` shows total message count rather than unread count.
pub fn chip_counts_all(kind: FolderKind) -> bool {
    matches!(kind, FolderKind::Drafts)
}

/// Computes cached UIDs to delete after loading a newest-first window of `messages`.
///
/// When `complete` is `true`, every cached UID absent from `messages` is returned.
/// When `complete` is `false`, only missing cached UIDs strictly newer than the oldest
/// timestamp in `messages` are returned (preserving older cached rows below the window).
pub fn window_gone(cached: &HashMap<u32, i64>, messages: &[Message], complete: bool) -> Vec<u32> {
    if !complete && messages.is_empty() {
        return Vec::new();
    }
    let present: HashSet<u32> = messages.iter().map(|m| m.uid).collect();
    let floor = if complete {
        i64::MIN
    } else {
        messages
            .iter()
            .map(|m| m.timestamp)
            .min()
            .unwrap_or(i64::MAX)
    };
    let mut gone: Vec<u32> = cached
        .iter()
        .filter(|&(&uid, &ts)| !present.contains(&uid) && (complete || ts > floor))
        .map(|(&uid, _)| uid)
        .collect();
    gone.sort_unstable();
    gone
}

/// Computes cached UIDs to delete after a complete server ID listing captured at `since`.
///
/// Spares cached messages with `timestamp >= since - LISTING_GRACE_SECS` so arrivals racing
/// with the listing are not prematurely pruned.
pub fn listing_gone(
    cached: &HashMap<u32, i64>,
    server_uids: &HashSet<u32>,
    since: i64,
) -> Vec<u32> {
    let cutoff = since.saturating_sub(LISTING_GRACE_SECS);
    let mut gone: Vec<u32> = cached
        .iter()
        .filter(|&(&uid, &ts)| !server_uids.contains(&uid) && ts < cutoff)
        .map(|(&uid, _)| uid)
        .collect();
    gone.sort_unstable();
    gone
}

/// A queued background folder-index job.
pub trait IndexJob: Sized {
    fn path(&self) -> &str;
    fn new_job(path: String, told: bool, now_unix: i64) -> Self;
}

/// Shared backfill queue management over a `VecDeque<Job>` and `listed: HashMap<String, Instant>`.
pub trait IndexQueue {
    type Job: IndexJob;

    fn queue_mut(&mut self) -> &mut VecDeque<Self::Job>;
    fn listed(&self) -> &HashMap<String, Instant>;
    fn listed_mut(&mut self) -> &mut HashMap<String, Instant>;

    /// Queues `path` for background indexing (deduplicating; promoting to front when `front`).
    fn queue_backfill(&mut self, path: String, front: bool, told: bool, now_unix: i64) {
        let q = self.queue_mut();
        if let Some(pos) = q.iter().position(|j| j.path() == path) {
            if front && pos > 0 {
                if let Some(job) = q.remove(pos) {
                    q.push_front(job);
                }
            }
            return;
        }
        let job = Self::Job::new_job(path, told, now_unix);
        if front {
            q.push_front(job);
        } else {
            q.push_back(job);
        }
    }

    /// Updates backfill state after loading a folder's newest page.
    ///
    /// Returns `true` when the UI should receive `BackfillDone` immediately.
    fn index_after_load(&mut self, path: &str, complete: bool, user: bool, now_unix: i64) -> bool {
        if complete {
            self.queue_mut().retain(|j| j.path() != path);
            self.listed_mut().insert(path.to_string(), Instant::now());
            return true;
        }
        if let Some(&at) = self.listed().get(path) {
            if user && at.elapsed() >= RELIST_AFTER {
                self.queue_backfill(path.to_string(), true, true, now_unix);
            }
            return true;
        }
        self.queue_backfill(path.to_string(), user, false, now_unix);
        false
    }
}

/// Async helper that sleeps until `wait` (if in the future), or yields immediately.
pub async fn index_pause(wait: Option<Instant>) {
    if let Some(until) = wait {
        let now = Instant::now();
        if until > now {
            tokio::time::sleep(until - now).await;
        }
    }
}
