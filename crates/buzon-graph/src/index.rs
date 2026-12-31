// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Microsoft Graph state tracking, folder sync cache reconciliation, and incremental
//! background indexing (`GraphState`, `GraphRun`, `GraphBackfill`).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use buzon_cache::Cache;
use buzon_formats::percent::encode as percent_encode;
use buzon_mail_io::ids::hash_uid;
use buzon_mail_io::sync::{listing_gone, window_gone, IndexJob, IndexQueue};
use buzon_models::{folder_is_hidden, FolderKind, Message};

use crate::folders::{graph_list_folders, GraphFolder};
use crate::http::{graph_get_json_opt, graph_paged, GRAPH_BASE};
use crate::messages::{
    graph_id_page, graph_ids_url, graph_list_messages, graph_message, GRAPH_MSG_SELECT,
};

/// Maximum missing messages grouped into a single backfill fetch run.
pub const GRAPH_BACKFILL_CHUNK: usize = 500;

/// Minimum missing run length before switching from per-message GET to date-range `$filter`.
pub const GRAPH_RANGE_MIN: usize = 3;

/// Trust window before re-listing all IDs in a folder during UID resolution or re-open (15 min).
pub const GRAPH_RELIST_AFTER: Duration = Duration::from_secs(15 * 60);

/// Backoff pause after a failed backfill step (60 s).
pub const GRAPH_BACKFILL_BACKOFF: Duration = Duration::from_secs(60);

/// A contiguous run of missing server message IDs bounded by `[oldest, newest]` timestamps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphRun {
    pub ids: Vec<String>,
    pub newest: String,
    pub oldest: String,
}

/// Phase of a folder's incremental background index job.
#[derive(Debug, Clone)]
pub enum GraphBackfillPhase {
    Listing {
        next: Option<String>,
        ids: Vec<(String, String)>,
        since: i64,
    },
    Fetching {
        runs: VecDeque<GraphRun>,
    },
}

/// Incremental background index job for one Microsoft Graph folder.
#[derive(Debug, Clone)]
pub struct GraphBackfill {
    pub path: String,
    pub phase: GraphBackfillPhase,
    pub told: bool,
    pub failures: u32,
}

impl GraphBackfill {
    /// Creates a new backfill job starting at the `Listing` phase.
    pub fn new(path: String, told: bool, since: i64) -> Self {
        Self {
            path,
            phase: GraphBackfillPhase::Listing {
                next: None,
                ids: Vec::new(),
                since,
            },
            told,
            failures: 0,
        }
    }
}

impl IndexJob for GraphBackfill {
    fn path(&self) -> &str {
        &self.path
    }

    fn new_job(path: String, told: bool, now_unix: i64) -> Self {
        Self::new(path, told, now_unix)
    }
}

/// Mutable runtime state for a Microsoft Graph Mail account.
#[derive(Debug)]
pub struct GraphState {
    pub folders: HashMap<String, (u32, String)>,
    pub uids: HashMap<u32, String>,
    pub drafts: Option<(u32, String)>,
    pub inbox: Option<(u32, String)>,
    pub roles: BTreeMap<String, String>,
    pub hidden: Vec<String>,
    pub base: String,
    pub backfill: VecDeque<GraphBackfill>,
    pub listed: HashMap<String, Instant>,
    pub looked_up: HashMap<String, Instant>,
    pub backfill_wait: Option<Instant>,
}

impl GraphState {
    /// Creates a new state using the default Microsoft Graph base URL.
    pub fn new(roles: BTreeMap<String, String>, hidden: Vec<String>) -> Self {
        Self {
            folders: HashMap::new(),
            uids: HashMap::new(),
            drafts: None,
            inbox: None,
            roles,
            hidden,
            base: GRAPH_BASE.to_string(),
            backfill: VecDeque::new(),
            listed: HashMap::new(),
            looked_up: HashMap::new(),
            backfill_wait: None,
        }
    }

    /// Adopts a refreshed folder list, updating lookup tables and queueing unindexed folders.
    pub fn adopt_folders(&mut self, list: &[GraphFolder], now_unix: i64) {
        self.folders.clear();
        self.drafts = None;
        self.inbox = None;

        let mut to_queue: Vec<(u32, String)> = Vec::new();
        for gf in list {
            let path = gf.folder.path.clone();
            let id = gf.folder.id;
            self.folders.insert(path.clone(), (id, gf.graph_id.clone()));
            if self.drafts.is_none() && gf.folder.kind == FolderKind::Drafts {
                self.drafts = Some((id, path.clone()));
            }
            if self.inbox.is_none() && gf.folder.kind == FolderKind::Inbox {
                self.inbox = Some((id, path.clone()));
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

    /// Looks up the Buzón folder path for a given Graph folder ID.
    pub fn path_of(&self, graph_folder_id: &str) -> Option<String> {
        self.folders
            .iter()
            .find(|(_, (_, gid))| gid == graph_folder_id)
            .map(|(path, _)| path.clone())
    }
}

impl IndexQueue for GraphState {
    type Job = GraphBackfill;

    fn queue_mut(&mut self) -> &mut VecDeque<GraphBackfill> {
        &mut self.backfill
    }

    fn listed(&self) -> &HashMap<String, Instant> {
        &self.listed
    }

    fn listed_mut(&mut self) -> &mut HashMap<String, Instant> {
        &mut self.listed
    }
}

/// Events emitted by a single [`graph_backfill_step_with`] invocation.
#[derive(Debug, Clone)]
pub enum BackfillUpdate {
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

/// Computes `(gone_uids, missing_runs)` by reconciling a complete server `(id, receivedDateTime)`
/// listing against cached `(uid -> timestamp)` rows captured at `since`.
pub fn graph_index_plan(
    server_ids: &[(String, String)],
    cached: &HashMap<u32, i64>,
    since: i64,
) -> (Vec<u32>, Vec<GraphRun>) {
    let server_uids: HashSet<u32> = server_ids.iter().map(|(id, _)| hash_uid(id)).collect();
    let gone = listing_gone(cached, &server_uids, since);

    let mut runs: Vec<GraphRun> = Vec::new();
    let mut cur: Option<GraphRun> = None;

    for (id, dt) in server_ids {
        let uid = hash_uid(id);
        if cached.contains_key(&uid) {
            if let Some(run) = cur.take() {
                runs.push(run);
            }
            continue;
        }
        let flush = cur
            .as_ref()
            .is_some_and(|r| r.ids.len() >= GRAPH_BACKFILL_CHUNK);
        if flush {
            if let Some(run) = cur.take() {
                runs.push(run);
            }
        }
        match cur.as_mut() {
            Some(run) => {
                run.ids.push(id.clone());
                if !dt.is_empty() {
                    run.oldest = dt.clone();
                }
            }
            None => {
                cur = Some(GraphRun {
                    ids: vec![id.clone()],
                    newest: dt.clone(),
                    oldest: dt.clone(),
                });
            }
        }
    }
    if let Some(run) = cur {
        runs.push(run);
    }

    (gone, runs)
}

/// Fetches all messages in a [`GraphRun`] via date-range `$filter` (when `len >= 3` and dates are
/// present) or per-message `GET /me/messages/{id}` skipping 404s.
pub fn graph_fetch_run<F>(
    base: &str,
    token: &str,
    graph_folder_id: &str,
    run: &GraphRun,
    account_id: u32,
    folder_id: u32,
    mut format_date: F,
) -> Result<Vec<(Message, String)>, String>
where
    F: FnMut(i64) -> String,
{
    if run.ids.len() >= GRAPH_RANGE_MIN && !run.newest.is_empty() && !run.oldest.is_empty() {
        let url = format!(
            "{base}/me/mailFolders/{graph_folder_id}/messages?$filter=receivedDateTime%20ge%20{}%20and%20receivedDateTime%20le%20{}&$orderby=receivedDateTime%20desc&$top=500&{GRAPH_MSG_SELECT}",
            percent_encode(&run.oldest),
            percent_encode(&run.newest),
        );
        let items = graph_paged(token, &url, run.ids.len() + GRAPH_BACKFILL_CHUNK)?;
        let out = items
            .iter()
            .filter_map(|v| graph_message(v, account_id, folder_id, &mut format_date))
            .collect();
        return Ok(out);
    }

    let mut out = Vec::new();
    for id in &run.ids {
        let url = format!("{base}/me/messages/{id}?{GRAPH_MSG_SELECT}");
        if let Some(val) = graph_get_json_opt(token, &url)? {
            if let Some(entry) = graph_message(&val, account_id, folder_id, &mut format_date) {
                out.push(entry);
            }
        }
    }
    Ok(out)
}

/// Synchronizes a folder's newest page against `cache`, deleting window-gone entries and
/// returning `(merged_messages, complete)`.
#[allow(clippy::too_many_arguments)]
pub fn graph_sync_folder<F>(
    token: &str,
    account_id: u32,
    folder_id: u32,
    path: &str,
    cache: Option<&Cache>,
    state: &mut GraphState,
    now_unix: i64,
    mut format_date: F,
) -> Result<(Vec<Message>, bool), String>
where
    F: FnMut(i64) -> String,
{
    if !state.folders.contains_key(path) {
        if let Ok(list) = graph_list_folders(&state.base, token, account_id, &state.roles) {
            state.adopt_folders(&list, now_unix);
        }
    }
    let Some((_, graph_folder_id)) = state.folders.get(path).cloned() else {
        return Err(format!("unknown folder {path}"));
    };

    let (listed, more) = graph_list_messages(
        &state.base,
        token,
        &graph_folder_id,
        account_id,
        folder_id,
        &mut format_date,
    )?;
    let complete = !more;

    let mut messages = Vec::with_capacity(listed.len());
    for (msg, gid) in listed {
        state.uids.insert(msg.uid, gid);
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

/// Convenience wrapper around [`graph_sync_folder`] returning only the message list.
#[allow(clippy::too_many_arguments)]
pub fn graph_load_folder<F>(
    token: &str,
    account_id: u32,
    folder_id: u32,
    path: &str,
    cache: Option<&Cache>,
    state: &mut GraphState,
    now_unix: i64,
    format_date: F,
) -> Result<Vec<Message>, String>
where
    F: FnMut(i64) -> String,
{
    graph_sync_folder(
        token,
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
/// Returns any [`BackfillUpdate`] events produced by this step.
pub fn graph_backfill_step_with<F>(
    token: &str,
    account_id: u32,
    cache: Option<&Cache>,
    state: &mut GraphState,
    mut format_date: F,
) -> Vec<BackfillUpdate>
where
    F: FnMut(i64) -> String,
{
    let mut updates = Vec::new();
    let Some(mut job) = state.backfill.pop_front() else {
        return updates;
    };
    let Some((folder_id, graph_folder_id)) = state.folders.get(&job.path).cloned() else {
        return updates;
    };

    match &mut job.phase {
        GraphBackfillPhase::Listing { next, ids, since } => {
            let url = next
                .clone()
                .unwrap_or_else(|| graph_ids_url(&state.base, &graph_folder_id));
            match graph_id_page(token, &url) {
                Ok((page, next_link)) => {
                    job.failures = 0;
                    ids.extend(page);
                    if let Some(link) = next_link {
                        *next = Some(link);
                        state.backfill.push_front(job);
                        return updates;
                    }
                    for (gid, _) in ids.iter() {
                        state.uids.insert(hash_uid(gid), gid.clone());
                    }
                    let cached = cache
                        .map(|c| c.cached_uid_times(account_id, &job.path))
                        .unwrap_or_default();
                    let (gone, runs) = graph_index_plan(ids, &cached, *since);
                    if !gone.is_empty() {
                        if let Some(c) = cache {
                            for uid in gone {
                                c.delete_message(account_id, &job.path, uid);
                                state.uids.remove(&uid);
                            }
                            let reloaded = c.load_messages(account_id, &job.path, folder_id);
                            updates.push(BackfillUpdate::Messages {
                                folder_id,
                                messages: reloaded,
                            });
                        }
                    }
                    if runs.is_empty() {
                        state.listed.insert(job.path.clone(), Instant::now());
                        if !job.told {
                            updates.push(BackfillUpdate::BackfillDone { folder_id });
                        }
                    } else {
                        job.phase = GraphBackfillPhase::Fetching { runs: runs.into() };
                        state.backfill.push_front(job);
                    }
                }
                Err(_) => {
                    handle_backfill_failure(job, folder_id, state, &mut updates);
                }
            }
        }
        GraphBackfillPhase::Fetching { runs } => {
            let Some(run) = runs.front().cloned() else {
                state.listed.insert(job.path.clone(), Instant::now());
                if !job.told {
                    updates.push(BackfillUpdate::BackfillDone { folder_id });
                }
                return updates;
            };
            match graph_fetch_run(
                &state.base,
                token,
                &graph_folder_id,
                &run,
                account_id,
                folder_id,
                &mut format_date,
            ) {
                Ok(fetched) => {
                    job.failures = 0;
                    runs.pop_front();
                    let mut messages = Vec::with_capacity(fetched.len());
                    for (msg, gid) in fetched {
                        state.uids.insert(msg.uid, gid);
                        messages.push(msg);
                    }
                    if !messages.is_empty() {
                        if let Some(c) = cache {
                            c.upsert_messages(account_id, &job.path, &messages);
                        }
                        updates.push(BackfillUpdate::MessagesAppend {
                            folder_id,
                            messages,
                        });
                    }
                    if runs.is_empty() {
                        state.listed.insert(job.path.clone(), Instant::now());
                        if !job.told {
                            updates.push(BackfillUpdate::BackfillDone { folder_id });
                        }
                    } else {
                        state.backfill.push_front(job);
                    }
                }
                Err(_) => {
                    handle_backfill_failure(job, folder_id, state, &mut updates);
                }
            }
        }
    }

    updates
}

fn handle_backfill_failure(
    mut job: GraphBackfill,
    folder_id: u32,
    state: &mut GraphState,
    updates: &mut Vec<BackfillUpdate>,
) {
    state.backfill_wait = Some(Instant::now() + GRAPH_BACKFILL_BACKOFF);
    job.failures = job.failures.saturating_add(1);
    if job.failures >= 3 && !job.told {
        job.told = true;
        updates.push(BackfillUpdate::BackfillDone { folder_id });
    }
    state.backfill.push_front(job);
}
