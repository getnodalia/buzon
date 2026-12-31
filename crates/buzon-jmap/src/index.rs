// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! JMAP runtime state, cache reconciliation, and incremental `queryState`-guarded background index.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use buzon_cache::Cache;
use buzon_mail_io::ids::hash_uid;
use buzon_mail_io::sync::{listing_gone, window_gone, IndexJob, IndexQueue};
use buzon_models::{folder_is_hidden, FolderKind, Message};

use crate::folders::{jmap_list_folders, JmapFolder};
use crate::messages::{jmap_get_messages, jmap_id_page, jmap_list_newest};
use crate::wire::JmapSession;

/// Summaries fetched per `Email/get` step during background indexing.
pub const JMAP_BACKFILL_CHUNK: usize = 250;

/// Trust window before re-listing a folder (15 minutes).
pub const JMAP_RELIST_AFTER: Duration = Duration::from_secs(15 * 60);

/// Backoff pause after a failed backfill step (60 s).
pub const JMAP_BACKFILL_BACKOFF: Duration = Duration::from_secs(60);

/// Sentinel restart count indicating an unsteady mailbox (continue listing without pruning).
pub const JMAP_UNSTEADY: u32 = u32::MAX;

/// Phase of a JMAP mailbox's background index job.
#[derive(Debug, Clone)]
pub enum JmapBackfillPhase {
    Listing {
        ids: Vec<String>,
        query_state: Option<String>,
        since: i64,
        restarts: u32,
    },
    Fetching {
        missing: VecDeque<String>,
    },
}

/// Incremental background index job for one JMAP mailbox.
#[derive(Debug, Clone)]
pub struct JmapBackfill {
    pub path: String,
    pub phase: JmapBackfillPhase,
    pub told: bool,
    pub failures: u32,
}

impl JmapBackfill {
    /// Creates a new backfill job starting at the `Listing` phase.
    pub fn new(path: String, told: bool, since: i64) -> Self {
        Self {
            path,
            phase: JmapBackfillPhase::Listing {
                ids: Vec::new(),
                query_state: None,
                since,
                restarts: 0,
            },
            told,
            failures: 0,
        }
    }
}

impl IndexJob for JmapBackfill {
    fn path(&self) -> &str {
        &self.path
    }

    fn new_job(path: String, told: bool, now_unix: i64) -> Self {
        Self::new(path, told, now_unix)
    }
}

/// Mutable runtime state for a JMAP account.
#[derive(Debug)]
pub struct JmapState {
    pub session: Option<JmapSession>,
    pub folders: HashMap<String, (u32, String)>,
    pub uids: HashMap<u32, (String, String)>,
    pub drafts: Option<(u32, String)>,
    pub inbox: Option<(u32, String)>,
    pub sent: Option<(u32, String)>,
    pub roles: BTreeMap<String, String>,
    pub hidden: Vec<String>,
    pub backfill: VecDeque<JmapBackfill>,
    pub listed: HashMap<String, Instant>,
    pub listed_ids: HashMap<u32, String>,
    pub looked_up: HashMap<String, Instant>,
    pub backfill_wait: Option<Instant>,
}

impl JmapState {
    /// Creates an empty JMAP runtime state.
    pub fn new(roles: BTreeMap<String, String>, hidden: Vec<String>) -> Self {
        Self {
            session: None,
            folders: HashMap::new(),
            uids: HashMap::new(),
            drafts: None,
            inbox: None,
            sent: None,
            roles,
            hidden,
            backfill: VecDeque::new(),
            listed: HashMap::new(),
            listed_ids: HashMap::new(),
            looked_up: HashMap::new(),
            backfill_wait: None,
        }
    }

    /// Adopts a refreshed folder list, updating special-folder pointers and queueing unindexed folders.
    pub fn adopt_folders(&mut self, list: &[JmapFolder], now_unix: i64) {
        self.folders.clear();
        self.drafts = None;
        self.inbox = None;
        self.sent = None;

        let mut to_queue: Vec<(u32, String)> = Vec::new();
        for jf in list {
            let path = jf.folder.path.clone();
            let id = jf.folder.id;
            self.folders
                .insert(path.clone(), (id, jf.mailbox_id.clone()));
            if self.drafts.is_none() && jf.folder.kind == FolderKind::Drafts {
                self.drafts = Some((id, path.clone()));
            }
            if self.inbox.is_none() && jf.folder.kind == FolderKind::Inbox {
                self.inbox = Some((id, path.clone()));
            }
            if self.sent.is_none() && jf.folder.kind == FolderKind::Sent {
                self.sent = Some((id, path.clone()));
            }
            if !self.listed.contains_key(&path) && !folder_is_hidden(&path, Some("/"), &self.hidden)
            {
                to_queue.push((id, path));
            }
        }
        to_queue.sort();
        for (_, path) in to_queue {
            self.queue_backfill(path, false, false, now_unix);
        }
    }

    /// Looks up the Buzón folder path for a given JMAP mailbox ID.
    pub fn path_of(&self, mailbox_id: &str) -> Option<String> {
        self.folders
            .iter()
            .find(|(_, (_, mid))| mid == mailbox_id)
            .map(|(path, _)| path.clone())
    }
}

impl IndexQueue for JmapState {
    type Job = JmapBackfill;

    fn queue_mut(&mut self) -> &mut VecDeque<JmapBackfill> {
        &mut self.backfill
    }

    fn listed(&self) -> &HashMap<String, Instant> {
        &self.listed
    }

    fn listed_mut(&mut self) -> &mut HashMap<String, Instant> {
        &mut self.listed
    }
}

/// Updates emitted by a single [`jmap_backfill_step_with`] invocation.
#[derive(Debug, Clone)]
pub enum JmapBackfillUpdate {
    Messages {
        folder_id: u32,
        messages: Vec<Message>,
    },
    MessagesAppend {
        folder_id: u32,
        messages: Vec<Message>,
    },
    BackfillDone {
        folder_id: u32,
    },
}

/// Plans `(gone_uids, missing_ids)` from a complete server ID listing and cached `(uid -> ts)` map.
pub fn jmap_index_plan(
    server_ids: &[String],
    cached: &HashMap<u32, i64>,
    since: i64,
    prune: bool,
) -> (Vec<u32>, Vec<String>) {
    let server_uids: HashSet<u32> = server_ids.iter().map(|id| hash_uid(id)).collect();
    let gone = if prune {
        listing_gone(cached, &server_uids, since)
    } else {
        Vec::new()
    };

    let mut seen: HashSet<&str> = HashSet::new();
    let mut missing = Vec::new();
    for id in server_ids {
        if !seen.insert(id.as_str()) {
            continue;
        }
        if !cached.contains_key(&hash_uid(id)) {
            missing.push(id.clone());
        }
    }
    (gone, missing)
}

/// Synchronizes a mailbox's newest page against `cache`, returning `(merged_messages, complete)`.
#[allow(clippy::too_many_arguments)]
pub fn jmap_sync_folder<F>(
    s: &JmapSession,
    account_id: u32,
    folder_id: u32,
    path: &str,
    cache: Option<&Cache>,
    state: &mut JmapState,
    now_unix: i64,
    mut format_date: F,
) -> Result<(Vec<Message>, bool), String>
where
    F: FnMut(i64) -> String,
{
    if !state.folders.contains_key(path) {
        if let Ok(list) = jmap_list_folders(s, account_id, &state.roles) {
            state.adopt_folders(&list, now_unix);
        }
    }
    let Some((_, mailbox_id)) = state.folders.get(path).cloned() else {
        return Err(format!("unknown folder {path}"));
    };

    let (listed, more) = jmap_list_newest(s, &mailbox_id, account_id, folder_id, &mut format_date)?;
    let complete = !more;

    let mut messages = Vec::with_capacity(listed.len());
    for (msg, jmap_id, blob_id) in listed {
        state.uids.insert(msg.uid, (jmap_id, blob_id));
        messages.push(msg);
    }

    if let Some(c) = cache {
        let cached = c.cached_uid_times(account_id, path);
        let gone = window_gone(&cached, &messages, complete);
        for uid in gone {
            c.delete_message(account_id, path, uid);
            state.uids.remove(&uid);
        }
        c.upsert_messages(account_id, path, &messages);
        let merged = c.load_messages(account_id, path, folder_id);
        Ok((merged, complete))
    } else {
        Ok((messages, complete))
    }
}

/// Convenience wrapper around [`jmap_sync_folder`] returning only the message list.
#[allow(clippy::too_many_arguments)]
pub fn jmap_load_folder<F>(
    s: &JmapSession,
    account_id: u32,
    folder_id: u32,
    path: &str,
    cache: Option<&Cache>,
    state: &mut JmapState,
    now_unix: i64,
    format_date: F,
) -> Result<Vec<Message>, String>
where
    F: FnMut(i64) -> String,
{
    jmap_sync_folder(
        s,
        account_id,
        folder_id,
        path,
        cache,
        state,
        now_unix,
        format_date,
    )
    .map(|(msgs, _)| msgs)
}

/// Executes one incremental step of the front backfill job in `state.backfill`.
pub fn jmap_backfill_step_with<F, FNow>(
    s: &JmapSession,
    account_id: u32,
    cache: Option<&Cache>,
    state: &mut JmapState,
    mut now_unix: FNow,
    mut format_date: F,
) -> Vec<JmapBackfillUpdate>
where
    F: FnMut(i64) -> String,
    FNow: FnMut() -> i64,
{
    let mut updates = Vec::new();
    let Some(mut job) = state.backfill.pop_front() else {
        return updates;
    };
    let Some((folder_id, mailbox_id)) = state.folders.get(&job.path).cloned() else {
        return updates;
    };

    match &mut job.phase {
        JmapBackfillPhase::Listing {
            ids,
            query_state,
            since,
            restarts,
        } => {
            let pos = ids.len();
            match jmap_id_page(s, &mailbox_id, pos) {
                Ok((page_ids, page_state, total)) => {
                    job.failures = 0;
                    if pos == 0 {
                        *query_state = page_state;
                    } else if page_state != *query_state && *restarts != JMAP_UNSTEADY {
                        if *restarts < 3 {
                            *restarts += 1;
                            ids.clear();
                            *query_state = None;
                            *since = now_unix();
                            state.backfill.push_front(job);
                            return updates;
                        } else {
                            *restarts = JMAP_UNSTEADY;
                        }
                    }

                    let page_len = page_ids.len();
                    let last = page_len == 0 || total.is_some_and(|t| (pos + page_len) as u64 >= t);
                    ids.extend(page_ids);

                    if !last {
                        state.backfill.push_front(job);
                        return updates;
                    }

                    for id in ids.iter() {
                        state.listed_ids.insert(hash_uid(id), id.clone());
                    }
                    let prune = *restarts != JMAP_UNSTEADY;
                    let cached = cache
                        .map(|c| c.cached_uid_times(account_id, &job.path))
                        .unwrap_or_default();
                    let (gone, missing) = jmap_index_plan(ids, &cached, *since, prune);
                    if !gone.is_empty() {
                        if let Some(c) = cache {
                            for uid in gone {
                                c.delete_message(account_id, &job.path, uid);
                                state.uids.remove(&uid);
                            }
                            let reloaded = c.load_messages(account_id, &job.path, folder_id);
                            updates.push(JmapBackfillUpdate::Messages {
                                folder_id,
                                messages: reloaded,
                            });
                        }
                    }
                    if missing.is_empty() {
                        state.listed.insert(job.path.clone(), Instant::now());
                        if !job.told {
                            updates.push(JmapBackfillUpdate::BackfillDone { folder_id });
                        }
                    } else {
                        job.phase = JmapBackfillPhase::Fetching {
                            missing: missing.into(),
                        };
                        state.backfill.push_front(job);
                    }
                }
                Err(_) => {
                    handle_failure(job, folder_id, state, &mut updates);
                }
            }
        }
        JmapBackfillPhase::Fetching { missing } => {
            if missing.is_empty() {
                state.listed.insert(job.path.clone(), Instant::now());
                if !job.told {
                    updates.push(JmapBackfillUpdate::BackfillDone { folder_id });
                }
                return updates;
            }
            let take = missing.len().min(JMAP_BACKFILL_CHUNK);
            let chunk: Vec<String> = missing.iter().take(take).cloned().collect();
            match jmap_get_messages(s, &chunk, account_id, folder_id, &mut format_date) {
                Ok(fetched) => {
                    job.failures = 0;
                    for _ in 0..take {
                        missing.pop_front();
                    }
                    let mut messages = Vec::with_capacity(fetched.len());
                    for (msg, jmap_id, blob_id) in fetched {
                        state.uids.insert(msg.uid, (jmap_id, blob_id));
                        messages.push(msg);
                    }
                    if !messages.is_empty() {
                        if let Some(c) = cache {
                            c.upsert_messages(account_id, &job.path, &messages);
                        }
                        updates.push(JmapBackfillUpdate::MessagesAppend {
                            folder_id,
                            messages,
                        });
                    }
                    if missing.is_empty() {
                        state.listed.insert(job.path.clone(), Instant::now());
                        if !job.told {
                            updates.push(JmapBackfillUpdate::BackfillDone { folder_id });
                        }
                    } else {
                        state.backfill.push_front(job);
                    }
                }
                Err(_) => {
                    handle_failure(job, folder_id, state, &mut updates);
                }
            }
        }
    }

    updates
}

fn handle_failure(
    mut job: JmapBackfill,
    folder_id: u32,
    state: &mut JmapState,
    updates: &mut Vec<JmapBackfillUpdate>,
) {
    state.backfill_wait = Some(Instant::now() + JMAP_BACKFILL_BACKOFF);
    job.failures = job.failures.saturating_add(1);
    if job.failures >= 3 && !job.told {
        job.told = true;
        updates.push(JmapBackfillUpdate::BackfillDone { folder_id });
    }
    state.backfill.push_front(job);
}
