// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Thin JMAP worker adapter over [`buzon_jmap`].

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use buzon_cache::Cache;
use buzon_jmap::{
    identity_pairs, jmap_all_ids_in, jmap_ask_server, jmap_backfill_step_with, jmap_base_url,
    jmap_body_hits, jmap_connect_with, jmap_create_mailbox, jmap_delete_mailbox, jmap_destroy_all,
    jmap_fetch_raw, jmap_find_text, jmap_get_messages, jmap_identities, jmap_import,
    jmap_import_draft, jmap_import_template, jmap_list_folders, jmap_list_unsubscribe_old,
    jmap_load_folder, jmap_locate_msgid, jmap_move_uids, jmap_patch_all, jmap_patch_message,
    jmap_purge_uids, jmap_query_quota, jmap_rename_mailbox, jmap_resolve, jmap_sent_target,
    jmap_strip_attachment_with, jmap_submit_filed, jmap_sync_folder, jmap_undo_move,
    spawn_jmap_push_with, test_jmap_with, JmapBackfillUpdate, JmapFolder, JmapSession, JmapState,
    JMAP_BACKFILL_BACKOFF, SUBMISSION_REFUSED,
};
use buzon_mail_io::ids::hash_uid;
use buzon_mail_io::sync::{index_pause, IndexQueue};
use buzon_models::{
    folder_is_hidden, Folder, FolderHierarchy, FolderKind, KeywordFinding, Message,
};
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;

use crate::config::{filter_body_needles, load_privacy, AccountConfig};
use crate::datefmt::now as now_unix;
use crate::desktop::power::{reaches_url, saving_data};
use crate::i18n::{i18n, i18n_f};

use super::auth::{resolve_keyring_passwords, sign_in_password_blocking};
use super::chores::{
    auto_empty_due, auto_empty_roles, clean_lists_due, graph_before_date, role_folder_path,
};
use super::compose::build::{build_draft, build_email, draft_message_id, restore_msgid_case};
use super::compose::editable::{queued_with_bcc, with_bcc};
use super::drafts::{draft_not_saved, saving_text};
use super::folders::{chip_count_of, restore_folders, snoozed_counts};
use super::headers::label_from_timestamp;
use super::lane::{related_from_cache, thread_summaries_with_members};
use super::offline::{keep as offline_keep, Offline, RECHECK};
use super::outbox::{
    answered_copies, delete_queued, drop_superseded_outbox, due_outbox_items, emit_outbox,
    note_answered, raw_in_reply_to, reply_copy_path, schedule_send, send_failed,
};
use super::render::attachments::extract_attachments;
use super::render::{body_cacheable, render_raw};
use super::strip::{cache_rewritten, note_date, strip_refused, without_attachment};
use super::{MailRequest, OutgoingMessage, ServerFound, ServerSearch, WorkerEvent};

const OFFLINE_RESOLVE_BATCH: usize = 50;

/// Tests JMAP connectivity and credentials for the account settings wizard.
pub(super) async fn test_jmap(account: &AccountConfig) -> Result<(), String> {
    let account = account.clone();
    super::blocking(move || test_jmap_with(&account, |acc| sign_in_password_blocking(acc, false)))
        .await
}

/// Runs the JMAP worker event loop for `account_id`.
pub(super) async fn run_jmap(
    account_id: u32,
    account: AccountConfig,
    rx: mpsc::UnboundedReceiver<MailRequest>,
    emit: impl Fn(WorkerEvent),
) {
    let mut worker = JmapWorker {
        account_id,
        account: account.clone(),
        cache: Cache::open()
            .map_err(|e| tracing::warn!("cache unavailable: {e}"))
            .ok(),
        state: JmapState::new(account.folder_roles.clone(), account.hidden_folders.clone()),
        offline: Offline::default(),
        last_auto_empty: None,
        status_up: Cell::new(false),
        last_clean_lists: None,
        push_started: false,
        emit,
    };
    worker.run(rx).await;
}

struct JmapWorker<E: Fn(WorkerEvent)> {
    account_id: u32,
    account: AccountConfig,
    cache: Option<Cache>,
    state: JmapState,
    offline: Offline,
    last_auto_empty: Option<Instant>,
    /// Set while a status line is up, so the request that put it up takes it down.
    status_up: Cell<bool>,
    last_clean_lists: Option<Instant>,
    push_started: bool,
    emit: E,
}

impl<E: Fn(WorkerEvent)> JmapWorker<E> {
    fn emit(&self, ev: WorkerEvent) {
        if let WorkerEvent::Status(ref text) = ev {
            self.status_up.set(!text.is_empty());
        }
        (self.emit)(ev);
    }

    fn push_enabled(&self) -> bool {
        self.account.push.unwrap_or_else(|| load_privacy().push)
    }

    async fn session(&mut self, quiet: bool) -> Option<JmapSession> {
        if let Some(ref s) = self.state.session {
            return Some(s.clone());
        }
        let base = jmap_base_url(&self.account);
        if !reaches_url(&base) {
            return None;
        }
        let acc = self.account.clone();
        let res = tokio::task::spawn_blocking(move || {
            jmap_connect_with(&acc, |a| sign_in_password_blocking(a, false))
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        match res {
            Ok(s) => {
                self.emit(WorkerEvent::Hierarchy(FolderHierarchy::slashed(
                    s.top_level,
                )));
                self.state.session = Some(s.clone());
                Some(s)
            }
            Err(e) => {
                if !quiet {
                    self.emit(WorkerEvent::net_error(i18n_f(
                        "Could not reach the JMAP server: {e}",
                        &[("e", &e)],
                    )));
                }
                None
            }
        }
    }

    fn emit_folders(&self, list: &[JmapFolder]) {
        let folders: Vec<Folder> = list.iter().map(|j| j.folder.clone()).collect();
        if let Some(ref c) = self.cache {
            c.save_folders(self.account_id, &folders);
        }
        self.emit(WorkerEvent::Folders(folders));
        for jf in list {
            self.emit(WorkerEvent::FolderUnread {
                folder_id: jf.folder.id,
                unread: jf.folder.unread,
            });
        }
        for ev in snoozed_counts(list, |j| (&j.folder, j.total)) {
            self.emit(ev);
        }
    }

    fn refresh_folders(&mut self, s: &JmapSession) -> Result<Vec<JmapFolder>, String> {
        let all = jmap_list_folders(s, self.account_id, &self.state.roles)?;
        let visible: Vec<JmapFolder> = all
            .into_iter()
            .filter(|j| !folder_is_hidden(&j.folder.path, Some("/"), &self.state.hidden))
            .collect();
        self.state.adopt_folders(&visible, now_unix());
        self.emit_folders(&visible);
        Ok(visible)
    }

    fn refresh_unread(&mut self, s: &JmapSession) {
        if let Ok(all) = jmap_list_folders(s, self.account_id, &self.state.roles) {
            let visible: Vec<JmapFolder> = all
                .into_iter()
                .filter(|j| !folder_is_hidden(&j.folder.path, Some("/"), &self.state.hidden))
                .collect();
            if !visible.is_empty() {
                self.state.adopt_folders(&visible, now_unix());
                self.emit_folders(&visible);
            }
        }
    }

    fn emit_identities(&self, s: &JmapSession) {
        match jmap_identities(s) {
            Ok(list) => {
                let pairs = identity_pairs(&list);
                if !pairs.is_empty() {
                    self.emit(WorkerEvent::Identities(pairs));
                }
            }
            Err(e) => {
                tracing::info!(target: "buzon::jmap", "Identity/get failed: {e}");
            }
        }
    }

    fn ensure_mailbox(&mut self, s: &JmapSession, path: &str) {
        if self.state.folders.contains_key(path) || path.contains('/') {
            return;
        }
        match jmap_create_mailbox(s, path, None) {
            Ok(_) => {
                let _ = self.refresh_folders(s);
            }
            Err(e) => {
                tracing::warn!(target: "buzon::jmap", "could not create mailbox {path}: {e}");
            }
        }
    }

    fn emit_body_hits(&self, s: &JmapSession, path: &str, folder_id: u32, messages: &[Message]) {
        if messages.is_empty() {
            return;
        }
        let is_inbox = self.state.inbox.as_ref().is_some_and(|(_, p)| p == path);
        if !is_inbox {
            return;
        }
        let needles = filter_body_needles(&self.account.email);
        if needles.is_empty() {
            return;
        }
        let Some((_, inbox_mid)) = self.state.folders.get(path) else {
            return;
        };
        let listed: HashSet<u32> = messages.iter().map(|m| m.uid).collect();
        let hits = jmap_body_hits(s, inbox_mid, &needles, &listed);
        self.emit(WorkerEvent::BodyHits { folder_id, hits });
    }

    fn auto_empty(&mut self, s: &JmapSession) {
        if !auto_empty_due(&self.account, &mut self.last_auto_empty) {
            return;
        }
        let cached_folders = self
            .cache
            .as_ref()
            .map(|c| c.load_folders(self.account_id))
            .unwrap_or_default();
        let mut purged_any = false;
        for (kind, role, days) in auto_empty_roles(&self.account) {
            let Some(path) = role_folder_path(&self.account, &cached_folders, kind, role) else {
                continue;
            };
            let Some((_, mid)) = self.state.folders.get(&path).cloned() else {
                continue;
            };
            let before = graph_before_date(days);
            let Ok(ids) = jmap_all_ids_in(s, &mid, json!({ "before": before })) else {
                continue;
            };
            if ids.is_empty() {
                continue;
            }
            if jmap_destroy_all(s, &ids).is_ok() {
                for id in ids {
                    let uid = hash_uid(&id);
                    self.state.uids.remove(&uid);
                    if let Some(ref c) = self.cache {
                        c.delete_message(self.account_id, &path, uid);
                    }
                }
                purged_any = true;
            }
        }
        if purged_any {
            self.refresh_unread(s);
        }
    }

    fn clean_lists(&mut self, s: &JmapSession) {
        if !clean_lists_due(&self.account, &mut self.last_clean_lists) {
            return;
        }
        let days = self.account.clean_lists_days;
        if days == 0 {
            return;
        }
        let Some((inbox_fid, inbox_path)) = self.state.inbox.clone() else {
            return;
        };
        let Some((_, inbox_mid)) = self.state.folders.get(&inbox_path).cloned() else {
            return;
        };
        let cached_folders = self
            .cache
            .as_ref()
            .map(|c| c.load_folders(self.account_id))
            .unwrap_or_default();
        let Some(trash_path) =
            role_folder_path(&self.account, &cached_folders, FolderKind::Trash, "trash")
        else {
            return;
        };
        let Some((_, trash_mid)) = self.state.folders.get(&trash_path).cloned() else {
            return;
        };

        let before = graph_before_date(days);
        let Ok(ids) = jmap_list_unsubscribe_old(s, &inbox_mid, &before) else {
            return;
        };
        if ids.is_empty() {
            return;
        }
        let patch = json!({ "mailboxIds": { trash_mid: true } });
        if jmap_patch_all(s, &ids, patch).is_ok() {
            for id in ids {
                let uid = hash_uid(&id);
                self.state.uids.remove(&uid);
                if let Some(ref c) = self.cache {
                    c.delete_message(self.account_id, &inbox_path, uid);
                }
            }
            if let Some(ref c) = self.cache {
                let messages = c.load_messages(self.account_id, &inbox_path, inbox_fid);
                self.emit(WorkerEvent::Messages {
                    folder_id: inbox_fid,
                    messages,
                });
            }
        }
    }

    fn poll_inbox(&mut self, s: &JmapSession) {
        if self.state.inbox.is_none() {
            let _ = self.refresh_folders(s);
        }
        if let Some((folder_id, path)) = self.state.inbox.clone() {
            if let Ok(messages) = jmap_load_folder(
                s,
                self.account_id,
                folder_id,
                &path,
                self.cache.as_ref(),
                &mut self.state,
                now_unix(),
                label_from_timestamp,
            ) {
                self.emit_body_hits(s, &path, folder_id, &messages);
                let unread = chip_count_of(FolderKind::Inbox, &messages);
                self.emit(WorkerEvent::Messages {
                    folder_id,
                    messages,
                });
                self.emit(WorkerEvent::FolderUnread { folder_id, unread });
            }
        }
        self.refresh_unread(s);
    }

    fn deliver_body(&mut self, s: &JmapSession, message_id: u32, path: &str, uid: u32) {
        let Some((_, blob_id)) = jmap_resolve(
            s,
            &mut self.state,
            path,
            uid,
            now_unix(),
            label_from_timestamp,
        ) else {
            self.emit(WorkerEvent::Gone {
                message_id,
                path: path.to_string(),
                uid,
            });
            return;
        };
        match jmap_fetch_raw(s, &blob_id) {
            Ok(raw) => {
                let (body, check, has_att) = render_raw(&raw);
                if let Some(ref c) = self.cache {
                    if body_cacheable(&check) {
                        c.save_body(self.account_id, path, uid, &body);
                    }
                    c.save_sender_check(self.account_id, path, uid, &check);
                    c.set_has_attachment(self.account_id, path, uid, has_att);
                }
                self.emit(WorkerEvent::Body {
                    message_id,
                    path: path.to_string(),
                    body,
                });
                self.emit(WorkerEvent::SenderChecked {
                    path: path.to_string(),
                    message_id,
                    check,
                });
            }
            Err(e) => {
                self.emit(WorkerEvent::net_error(i18n_f(
                    "Could not load message: {e}",
                    &[("e", &e)],
                )));
            }
        }
    }

    fn drop_draft_origin(&mut self, s: &JmapSession, msg: &OutgoingMessage) {
        let Some(ref origin) = msg.draft_origin else {
            return;
        };
        if origin.account_id != self.account_id {
            return;
        }
        let _ = jmap_purge_uids(
            s,
            self.account_id,
            &origin.path,
            &[origin.uid],
            self.cache.as_ref(),
            &mut self.state,
            now_unix(),
            label_from_timestamp,
        );
        if let Some((drafts_id, drafts_path)) = self.state.drafts.clone() {
            if drafts_path == origin.path {
                if let Ok(messages) = jmap_load_folder(
                    s,
                    self.account_id,
                    drafts_id,
                    &drafts_path,
                    self.cache.as_ref(),
                    &mut self.state,
                    now_unix(),
                    label_from_timestamp,
                ) {
                    let unread = messages.len() as u32;
                    self.emit(WorkerEvent::Messages {
                        folder_id: drafts_id,
                        messages,
                    });
                    self.emit(WorkerEvent::FolderUnread {
                        folder_id: drafts_id,
                        unread,
                    });
                }
            }
        }
    }

    fn mark_answered(&mut self, s: &JmapSession, in_reply_to: &str, forwards: &str) {
        for (path, uid, forwarded) in
            answered_copies(self.cache.as_ref(), self.account_id, in_reply_to, forwards)
        {
            if let Some((jid, _)) = jmap_resolve(
                s,
                &mut self.state,
                &path,
                uid,
                now_unix(),
                label_from_timestamp,
            ) {
                let key = if forwarded {
                    "keywords/$forwarded"
                } else {
                    "keywords/$answered"
                };
                let _ = jmap_patch_message(s, &jid, json!({ key: true }));
                note_answered(
                    self.cache.as_ref(),
                    self.account_id,
                    path,
                    uid,
                    forwarded,
                    &self.emit,
                );
            }
        }
    }

    fn index_sent_copy(&mut self, s: &JmapSession, email_id: &str, folder_id: u32, path: &str) {
        if let Ok(fetched) = jmap_get_messages(
            s,
            &[email_id.to_string()],
            self.account_id,
            folder_id,
            label_from_timestamp,
        ) {
            let mut msgs = Vec::with_capacity(fetched.len());
            for (m, jid, bid) in fetched {
                self.state.uids.insert(m.uid, (jid, bid));
                msgs.push(m);
            }
            if let Some(ref c) = self.cache {
                c.upsert_messages(self.account_id, path, &msgs);
                let all = c.load_messages(self.account_id, path, folder_id);
                self.emit(WorkerEvent::Messages {
                    folder_id,
                    messages: all,
                });
            }
        }
    }

    fn maybe_start_push(&mut self, s: &JmapSession, push_tx: &mpsc::UnboundedSender<()>) {
        if self.push_started || !self.push_enabled() || s.event_source_url.is_none() {
            return;
        }
        self.push_started = true;
        spawn_jmap_push_with(s.clone(), push_tx.clone(), reaches_url);
    }

    async fn offline_step(&mut self) {
        let Some(ref c) = self.cache else {
            self.offline.rest(RECHECK);
            return;
        };
        if !self.offline.fill(c, self.account_id, &self.account) {
            return;
        }
        let Some((path, uid)) = self.offline.next() else {
            return;
        };
        let Some(s) = self.session(true).await else {
            self.offline.restore(&path, &[uid]);
            self.offline.rest(JMAP_BACKFILL_BACKOFF);
            return;
        };

        if !self.state.uids.contains_key(&uid) {
            let mut batch = Vec::new();
            if let Some(id) = self.state.listed_ids.get(&uid) {
                batch.push(id.clone());
            }
            for q_uid in self.offline.queued_in(&path) {
                if batch.len() >= OFFLINE_RESOLVE_BATCH {
                    break;
                }
                if !self.state.uids.contains_key(&q_uid) {
                    if let Some(id) = self.state.listed_ids.get(&q_uid) {
                        batch.push(id.clone());
                    }
                }
            }
            if !batch.is_empty() {
                match jmap_get_messages(&s, &batch, self.account_id, 0, label_from_timestamp) {
                    Ok(fetched) => {
                        for (m, jid, bid) in fetched {
                            self.state.uids.insert(m.uid, (jid, bid));
                        }
                    }
                    Err(e) => {
                        self.offline.failed(&path, &[uid], &e);
                        return;
                    }
                }
            }
        }

        let Some((_, blob_id)) = self.state.uids.get(&uid).cloned() else {
            self.offline.not_kept(&path, uid);
            return;
        };
        if blob_id.is_empty() {
            self.offline.not_kept(&path, uid);
            return;
        }

        match jmap_fetch_raw(&s, &blob_id) {
            Ok(raw) => {
                self.offline.succeeded();
                if let Some(ref c) = self.cache {
                    if !offline_keep(
                        c,
                        self.account_id,
                        &path,
                        uid,
                        &raw,
                        self.account.offline_attachments,
                    ) {
                        self.offline.not_kept(&path, uid);
                    }
                }
            }
            Err(e) => {
                self.offline.failed(&path, &[uid], &e);
            }
        }
    }

    async fn run(&mut self, mut rx: mpsc::UnboundedReceiver<MailRequest>) {
        self.emit(WorkerEvent::account(self.account_id, &self.account));
        self.emit(WorkerEvent::Hierarchy(FolderHierarchy::slashed(true)));
        if let Some(ref c) = self.cache {
            let cached = c.load_folders(self.account_id);
            if !cached.is_empty() {
                self.emit(WorkerEvent::Folders(cached));
            }
        }
        emit_outbox(self.cache.as_ref(), self.account_id, &self.emit);
        resolve_keyring_passwords(&mut self.account, &self.emit).await;

        let (push_tx, mut push_rx) = mpsc::unbounded_channel::<()>();

        if let Some(s) = self.session(false).await {
            if let Err(e) = self.refresh_folders(&s) {
                self.emit(WorkerEvent::net_error(i18n_f(
                    "Could not list folders: {e}",
                    &[("e", &e)],
                )));
            }
            self.emit_identities(&s);
            self.maybe_start_push(&s, &push_tx);
        }

        let poll_secs = match load_privacy().fetch_interval_secs {
            0 => 120,
            s => s.max(60),
        };
        let mut poll = tokio::time::interval(Duration::from_secs(poll_secs));
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        poll.tick().await;

        loop {
            let base = jmap_base_url(&self.account);
            let reachable = reaches_url(&base);
            let can_backfill = !self.state.backfill.is_empty() && reachable && !saving_data();
            let can_offline = self.state.backfill.is_empty()
                && reachable
                && !saving_data()
                && Offline::wanted(&self.account);

            tokio::select! {
                biased;
                req = rx.recv() => {
                    let Some(req) = req else { break };
                    self.serve(req, &push_tx).await;
                }
                _ = poll.tick() => {
                    if reaches_url(&jmap_base_url(&self.account)) {
                        if let Some(s) = self.session(true).await {
                            self.poll_inbox(&s);
                            self.maybe_start_push(&s, &push_tx);
                        }
                    }
                }
                Some(()) = push_rx.recv() => {
                    while push_rx.try_recv().is_ok() {}
                    if let Some(s) = self.session(true).await {
                        self.poll_inbox(&s);
                    }
                }
                _ = index_pause(self.state.backfill_wait), if can_backfill => {
                    self.state.backfill_wait = None;
                    if let Some(s) = self.session(true).await {
                        let updates = jmap_backfill_step_with(
                            &s,
                            self.account_id,
                            self.cache.as_ref(),
                            &mut self.state,
                            now_unix,
                            label_from_timestamp,
                        );
                        for upd in updates {
                            match upd {
                                JmapBackfillUpdate::Messages { folder_id, messages } => {
                                    self.emit(WorkerEvent::Messages { folder_id, messages });
                                }
                                JmapBackfillUpdate::MessagesAppend { folder_id, messages } => {
                                    self.emit(WorkerEvent::MessagesAppend { folder_id, messages });
                                }
                                JmapBackfillUpdate::BackfillDone { folder_id } => {
                                    self.emit(WorkerEvent::BackfillDone { folder_id });
                                }
                            }
                        }
                    } else {
                        self.state.backfill_wait = Some(Instant::now() + JMAP_BACKFILL_BACKOFF);
                    }
                }
                _ = index_pause(self.offline.wait()), if can_offline => {
                    self.offline_step().await;
                }
            }
        }
    }

    /// Serves one request and leaves no status line behind, however it ended:
    /// the app keeps the account busy until it is taken down.
    async fn serve(&mut self, req: MailRequest, push_tx: &mpsc::UnboundedSender<()>) {
        self.handle(req, push_tx).await;
        if self.status_up.get() {
            self.emit(WorkerEvent::Status(String::new()));
        }
    }

    async fn handle(&mut self, req: MailRequest, push_tx: &mpsc::UnboundedSender<()>) {
        let opened = matches!(req, MailRequest::LoadMessages { .. });
        match req {
            MailRequest::LoadMessages { folder_id, path }
            | MailRequest::SyncFolder { folder_id, path } => {
                if let Some(ref c) = self.cache {
                    let cached = c.load_messages(self.account_id, &path, folder_id);
                    if !cached.is_empty() {
                        self.emit(WorkerEvent::Messages {
                            folder_id,
                            messages: cached,
                        });
                    }
                }
                let Some(s) = self.session(false).await else {
                    self.emit(WorkerEvent::BackfillDone { folder_id });
                    return;
                };
                self.emit(WorkerEvent::Status(i18n("Syncing…")));
                match jmap_sync_folder(
                    &s,
                    self.account_id,
                    folder_id,
                    &path,
                    self.cache.as_ref(),
                    &mut self.state,
                    now_unix(),
                    label_from_timestamp,
                ) {
                    Ok((messages, complete)) => {
                        self.emit_body_hits(&s, &path, folder_id, &messages);
                        let kind = if self
                            .state
                            .drafts
                            .as_ref()
                            .is_some_and(|(id, _)| *id == folder_id)
                        {
                            FolderKind::Drafts
                        } else {
                            FolderKind::Custom
                        };
                        let unread = chip_count_of(kind, &messages);
                        self.emit(WorkerEvent::Messages {
                            folder_id,
                            messages,
                        });
                        self.emit(WorkerEvent::FolderUnread { folder_id, unread });
                        self.emit(WorkerEvent::FolderSynced { folder_id });
                        if self
                            .state
                            .index_after_load(&path, complete, opened, now_unix())
                        {
                            self.emit(WorkerEvent::BackfillDone { folder_id });
                        }
                    }
                    Err(e) => {
                        self.emit(WorkerEvent::net_error(i18n_f(
                            "Could not fetch mail: {e}",
                            &[("e", &e)],
                        )));
                        self.emit(WorkerEvent::BackfillDone { folder_id });
                    }
                }
            }
            MailRequest::LoadBody {
                message_id,
                path,
                uid,
            } => {
                if let Some(ref c) = self.cache {
                    if let Some(body) = c.load_body(self.account_id, &path, uid) {
                        self.emit(WorkerEvent::Body {
                            message_id,
                            path: path.clone(),
                            body,
                        });
                        if let Some(check) = c.load_sender_check(self.account_id, &path, uid) {
                            self.emit(WorkerEvent::SenderChecked {
                                path,
                                message_id,
                                check,
                            });
                        }
                        return;
                    }
                }
                if let Some(s) = self.session(false).await {
                    self.deliver_body(&s, message_id, &path, uid);
                }
            }
            MailRequest::LoadBodies { items, path } => {
                let mut missing = Vec::new();
                for (message_id, uid) in items {
                    if let Some(ref c) = self.cache {
                        if let Some(body) = c.load_body(self.account_id, &path, uid) {
                            self.emit(WorkerEvent::Body {
                                message_id,
                                path: path.clone(),
                                body,
                            });
                            if let Some(check) = c.load_sender_check(self.account_id, &path, uid) {
                                self.emit(WorkerEvent::SenderChecked {
                                    path: path.clone(),
                                    message_id,
                                    check,
                                });
                            }
                            continue;
                        }
                    }
                    missing.push((message_id, uid));
                }
                if !missing.is_empty() {
                    if let Some(s) = self.session(false).await {
                        for (message_id, uid) in missing {
                            self.deliver_body(&s, message_id, &path, uid);
                        }
                    }
                }
            }
            MailRequest::LoadSource { path, uid, .. } => {
                let Some(s) = self.session(false).await else {
                    return;
                };
                let Some((_, blob)) = jmap_resolve(
                    &s,
                    &mut self.state,
                    &path,
                    uid,
                    now_unix(),
                    label_from_timestamp,
                ) else {
                    self.emit(WorkerEvent::net_error(i18n_f(
                        "Could not load source: {e}",
                        &[("e", "the message is no longer on the server")],
                    )));
                    return;
                };
                match jmap_fetch_raw(&s, &blob) {
                    Ok(raw) => {
                        let text = String::from_utf8_lossy(&raw).into_owned();
                        self.emit(WorkerEvent::Source { text });
                    }
                    Err(e) => self.emit(WorkerEvent::net_error(i18n_f(
                        "Could not load source: {e}",
                        &[("e", &e)],
                    ))),
                }
            }
            MailRequest::LoadAttachments {
                message_id,
                path,
                uid,
                download,
            } => {
                if let Some(ref c) = self.cache {
                    let items = c.load_attachments(self.account_id, &path, uid);
                    if !items.is_empty() {
                        self.emit(WorkerEvent::Attachments {
                            path,
                            message_id,
                            items,
                        });
                        return;
                    }
                }
                if !download {
                    self.emit(WorkerEvent::AttachmentsPending { path, message_id });
                    return;
                }
                let Some(s) = self.session(false).await else {
                    return;
                };
                let Some((_, blob)) = jmap_resolve(
                    &s,
                    &mut self.state,
                    &path,
                    uid,
                    now_unix(),
                    label_from_timestamp,
                ) else {
                    self.emit(WorkerEvent::net_error(i18n_f(
                        "Could not load attachments: {e}",
                        &[("e", "the message is no longer on the server")],
                    )));
                    return;
                };
                match jmap_fetch_raw(&s, &blob) {
                    Ok(raw) => {
                        let items = extract_attachments(&raw);
                        if let Some(ref c) = self.cache {
                            c.save_attachments(self.account_id, &path, uid, &items);
                        }
                        self.emit(WorkerEvent::Attachments {
                            path,
                            message_id,
                            items,
                        });
                    }
                    Err(e) => self.emit(WorkerEvent::net_error(i18n_f(
                        "Could not load attachments: {e}",
                        &[("e", &e)],
                    ))),
                }
            }
            MailRequest::ExportRaw {
                token, path, uid, ..
            } => {
                let raw = match self.session(false).await {
                    Some(s) => match jmap_resolve(
                        &s,
                        &mut self.state,
                        &path,
                        uid,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        Some((_, blob)) => jmap_fetch_raw(&s, &blob),
                        None => Err(i18n("Could not reach the server")),
                    },
                    None => Err(i18n("Could not reach the server")),
                };
                self.emit(WorkerEvent::RawExported { token, raw });
            }
            MailRequest::ImportRaw {
                token,
                path,
                raw,
                seen,
                flagged,
            } => {
                let result = match self.session(false).await {
                    Some(s) => match self.state.folders.get(&path).cloned() {
                        Some((_, mid)) => {
                            let mut kw = Map::new();
                            if seen {
                                kw.insert("$seen".into(), Value::Bool(true));
                            }
                            if flagged {
                                kw.insert("$flagged".into(), Value::Bool(true));
                            }
                            jmap_import(&s, &mid, &raw, kw).map(|_| ())
                        }
                        None => Err(i18n("That folder is not on the server")),
                    },
                    None => Err(i18n("Could not reach the server")),
                };
                self.emit(WorkerEvent::RawImported { token, result });
            }
            MailRequest::SetSeen { path, uid, seen } => {
                if let Some(ref c) = self.cache {
                    c.set_unread(self.account_id, &path, uid, !seen);
                }
                if let Some(s) = self.session(true).await {
                    if let Some((jid, _)) = jmap_resolve(
                        &s,
                        &mut self.state,
                        &path,
                        uid,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        let val = if seen { Value::Bool(true) } else { Value::Null };
                        let _ = jmap_patch_message(&s, &jid, json!({ "keywords/$seen": val }));
                    }
                }
                self.emit(WorkerEvent::SeenSettled { path, uid });
            }
            MailRequest::MarkAllRead { folder_id, path } => {
                if let Some(s) = self.session(false).await {
                    if let Some((_, mid)) = self.state.folders.get(&path).cloned() {
                        if let Ok(ids) = jmap_all_ids_in(&s, &mid, json!({ "notKeyword": "$seen" }))
                        {
                            let _ = jmap_patch_all(&s, &ids, json!({ "keywords/$seen": true }));
                        }
                    }
                }
                if let Some(ref c) = self.cache {
                    c.mark_folder_read(self.account_id, &path);
                }
                self.emit(WorkerEvent::FolderUnread {
                    folder_id,
                    unread: 0,
                });
            }
            MailRequest::SetFlagged { path, uid, flagged } => {
                if let Some(ref c) = self.cache {
                    c.set_starred(self.account_id, &path, uid, flagged);
                }
                if let Some(s) = self.session(true).await {
                    if let Some((jid, _)) = jmap_resolve(
                        &s,
                        &mut self.state,
                        &path,
                        uid,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        let val = if flagged {
                            Value::Bool(true)
                        } else {
                            Value::Null
                        };
                        let _ = jmap_patch_message(&s, &jid, json!({ "keywords/$flagged": val }));
                    }
                }
            }
            MailRequest::SetKeyword {
                path,
                uid,
                keyword,
                add,
                ..
            } => {
                if let Some(ref c) = self.cache {
                    c.set_keyword(self.account_id, &path, uid, &keyword, add);
                }
                if let Some(s) = self.session(true).await {
                    if let Some((jid, _)) = jmap_resolve(
                        &s,
                        &mut self.state,
                        &path,
                        uid,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        let key = format!("keywords/{keyword}");
                        let val = if add { Value::Bool(true) } else { Value::Null };
                        let _ = jmap_patch_message(&s, &jid, json!({ key: val }));
                    }
                }
                self.emit(WorkerEvent::TagSettled { path, uid, keyword });
            }
            MailRequest::FindKeywords => {
                let mut counts: BTreeMap<String, usize> = BTreeMap::new();
                if let Some(ref c) = self.cache {
                    for folder in c.load_folders(self.account_id) {
                        for msg in c.load_messages(self.account_id, &folder.path, folder.id) {
                            for kw in msg.keywords {
                                *counts.entry(kw).or_insert(0) += 1;
                            }
                        }
                    }
                }
                let findings = counts
                    .into_iter()
                    .map(|(keyword, count)| KeywordFinding {
                        keyword,
                        name: None,
                        color: None,
                        count,
                        folders: Vec::new(),
                    })
                    .collect();
                self.emit(WorkerEvent::KeywordsFound(findings));
            }
            MailRequest::RefreshKeywords { .. } => {
                let mut paths = Vec::new();
                if let Some(s) = self.session(true).await {
                    let entries: Vec<(String, u32)> = self
                        .state
                        .folders
                        .iter()
                        .map(|(p, (fid, _))| (p.clone(), *fid))
                        .collect();
                    for (path, fid) in entries {
                        if jmap_load_folder(
                            &s,
                            self.account_id,
                            fid,
                            &path,
                            self.cache.as_ref(),
                            &mut self.state,
                            now_unix(),
                            label_from_timestamp,
                        )
                        .is_ok()
                        {
                            paths.push(path);
                        }
                    }
                }
                self.emit(WorkerEvent::KeywordsSynced { paths });
            }
            MailRequest::MoveMessage { path, uid, dest } => {
                if let Some(s) = self.session(false).await {
                    self.ensure_mailbox(&s, &dest);
                    if let Err(e) = jmap_move_uids(
                        &s,
                        self.account_id,
                        &path,
                        &[uid],
                        &dest,
                        &Map::new(),
                        self.cache.as_ref(),
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not move message: {e}",
                            &[("e", &e)],
                        )));
                    }
                }
            }
            MailRequest::MarkSpam { path, uid, dest } => {
                if let Some(s) = self.session(false).await {
                    let mut extra = Map::new();
                    extra.insert("keywords/$junk".into(), Value::Bool(true));
                    extra.insert("keywords/$notjunk".into(), Value::Null);
                    if let Err(e) = jmap_move_uids(
                        &s,
                        self.account_id,
                        &path,
                        &[uid],
                        &dest,
                        &extra,
                        self.cache.as_ref(),
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not mark as spam: {e}",
                            &[("e", &e)],
                        )));
                    }
                }
            }
            MailRequest::MarkHam { path, uid, dest } => {
                if let Some(s) = self.session(false).await {
                    let mut extra = Map::new();
                    extra.insert("keywords/$junk".into(), Value::Null);
                    extra.insert("keywords/$notjunk".into(), Value::Bool(true));
                    if let Err(e) = jmap_move_uids(
                        &s,
                        self.account_id,
                        &path,
                        &[uid],
                        &dest,
                        &extra,
                        self.cache.as_ref(),
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not mark as not spam: {e}",
                            &[("e", &e)],
                        )));
                    }
                }
            }
            MailRequest::MarkHamMany { path, uids, dest } => {
                if let Some(s) = self.session(false).await {
                    let mut extra = Map::new();
                    extra.insert("keywords/$junk".into(), Value::Null);
                    extra.insert("keywords/$notjunk".into(), Value::Bool(true));
                    if let Err(e) = jmap_move_uids(
                        &s,
                        self.account_id,
                        &path,
                        &uids,
                        &dest,
                        &extra,
                        self.cache.as_ref(),
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not mark {len} messages as not spam: {e}",
                            &[("len", &uids.len().to_string()), ("e", &e)],
                        )));
                    }
                }
                self.emit(WorkerEvent::BulkComplete);
            }
            MailRequest::MoveMessages { path, uids, dest } => {
                if let Some(s) = self.session(false).await {
                    self.ensure_mailbox(&s, &dest);
                    if let Err(e) = jmap_move_uids(
                        &s,
                        self.account_id,
                        &path,
                        &uids,
                        &dest,
                        &Map::new(),
                        self.cache.as_ref(),
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not move messages: {e}",
                            &[("e", &e)],
                        )));
                    }
                }
                self.emit(WorkerEvent::BulkComplete);
            }
            MailRequest::PurgeMessages { path, uids } => {
                if let Some(s) = self.session(false).await {
                    let _ = jmap_purge_uids(
                        &s,
                        self.account_id,
                        &path,
                        &uids,
                        self.cache.as_ref(),
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    );
                }
                self.emit(WorkerEvent::BulkComplete);
            }
            MailRequest::EmptyFolder { folder_id, path } => {
                if let Some(s) = self.session(false).await {
                    if let Some((_, mid)) = self.state.folders.get(&path).cloned() {
                        match jmap_all_ids_in(&s, &mid, json!({}))
                            .and_then(|ids| jmap_destroy_all(&s, &ids).map(|()| ids))
                        {
                            Ok(ids) => {
                                for id in ids {
                                    let uid = hash_uid(&id);
                                    self.state.uids.remove(&uid);
                                    if let Some(ref c) = self.cache {
                                        c.delete_message(self.account_id, &path, uid);
                                    }
                                }
                                self.emit(WorkerEvent::Messages {
                                    folder_id,
                                    messages: Vec::new(),
                                });
                                self.emit(WorkerEvent::FolderUnread {
                                    folder_id,
                                    unread: 0,
                                });
                            }
                            Err(e) => {
                                self.emit(WorkerEvent::error(i18n_f(
                                    "Could not empty the folder: {e}",
                                    &[("e", &e)],
                                )));
                            }
                        }
                    }
                }
            }
            MailRequest::UndoMove {
                path,
                dest,
                dest_folder_id,
                message_ids,
            } => {
                if let Some(s) = self.session(false).await {
                    match jmap_undo_move(
                        &s,
                        self.account_id,
                        &path,
                        &dest,
                        &message_ids,
                        &Map::new(),
                        self.cache.as_ref(),
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        Ok(_) => {
                            if let Ok(messages) = jmap_load_folder(
                                &s,
                                self.account_id,
                                dest_folder_id,
                                &dest,
                                self.cache.as_ref(),
                                &mut self.state,
                                now_unix(),
                                label_from_timestamp,
                            ) {
                                let unread = chip_count_of(FolderKind::Custom, &messages);
                                self.emit(WorkerEvent::Messages {
                                    folder_id: dest_folder_id,
                                    messages,
                                });
                                self.emit(WorkerEvent::FolderUnread {
                                    folder_id: dest_folder_id,
                                    unread,
                                });
                            }
                        }
                        Err(e) => {
                            self.emit(WorkerEvent::error(i18n_f("Undo failed: {e}", &[("e", &e)])));
                        }
                    }
                }
                self.emit(WorkerEvent::BulkComplete);
            }
            MailRequest::Unsnooze {
                path,
                dest,
                dest_folder_id,
                message_ids,
            } => {
                let done = if let Some(s) = self.session(true).await {
                    let mut extra = Map::new();
                    extra.insert("keywords/$seen".into(), Value::Null);
                    match jmap_undo_move(
                        &s,
                        self.account_id,
                        &path,
                        &dest,
                        &message_ids,
                        &extra,
                        self.cache.as_ref(),
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        Ok(_) => {
                            if let Ok(messages) = jmap_load_folder(
                                &s,
                                self.account_id,
                                dest_folder_id,
                                &dest,
                                self.cache.as_ref(),
                                &mut self.state,
                                now_unix(),
                                label_from_timestamp,
                            ) {
                                let unread = chip_count_of(FolderKind::Inbox, &messages);
                                self.emit(WorkerEvent::Messages {
                                    folder_id: dest_folder_id,
                                    messages,
                                });
                                self.emit(WorkerEvent::FolderUnread {
                                    folder_id: dest_folder_id,
                                    unread,
                                });
                            }
                            true
                        }
                        Err(_) => false,
                    }
                } else {
                    false
                };
                self.emit(WorkerEvent::Unsnoozed { message_ids, done });
            }
            MailRequest::CreateFolder { path } => {
                let Some(s) = self.session(false).await else {
                    restore_folders(self.cache.as_ref(), self.account_id, &self.emit);
                    return;
                };
                let res = if let Some((parent, leaf)) = path.rsplit_once('/') {
                    match self.state.folders.get(parent).cloned() {
                        Some((_, pid)) => jmap_create_mailbox(&s, leaf, Some(&pid)),
                        None => Err(i18n("the folder it goes in is gone")),
                    }
                } else {
                    jmap_create_mailbox(&s, &path, None)
                };
                match res {
                    Ok(_) => {
                        let _ = self.refresh_folders(&s);
                    }
                    Err(e) => {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not create folder: {e}",
                            &[("e", &e)],
                        )));
                        restore_folders(self.cache.as_ref(), self.account_id, &self.emit);
                    }
                }
            }
            MailRequest::RenameFolder { old_path, new_path } => {
                let Some(s) = self.session(false).await else {
                    restore_folders(self.cache.as_ref(), self.account_id, &self.emit);
                    return;
                };
                let Some((_, mid)) = self.state.folders.get(&old_path).cloned() else {
                    self.emit(WorkerEvent::error(i18n("unknown folder")));
                    restore_folders(self.cache.as_ref(), self.account_id, &self.emit);
                    return;
                };
                let (old_parent, old_leaf) = old_path.rsplit_once('/').unwrap_or(("", &old_path));
                let (new_parent, new_leaf) = new_path.rsplit_once('/').unwrap_or(("", &new_path));
                let leaf_change = (new_leaf != old_leaf).then_some(new_leaf);
                let parent_change = if new_parent != old_parent {
                    if new_parent.is_empty() {
                        Some(None)
                    } else {
                        match self.state.folders.get(new_parent) {
                            Some((_, pid)) => Some(Some(pid.as_str())),
                            None => {
                                self.emit(WorkerEvent::error(i18n(
                                    "the folder it goes in is gone",
                                )));
                                restore_folders(self.cache.as_ref(), self.account_id, &self.emit);
                                return;
                            }
                        }
                    }
                } else {
                    None
                };
                match jmap_rename_mailbox(&s, &mid, leaf_change, parent_change) {
                    Ok(()) => {
                        let _ = self.refresh_folders(&s);
                    }
                    Err(e) => {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not rename folder: {e}",
                            &[("e", &e)],
                        )));
                        restore_folders(self.cache.as_ref(), self.account_id, &self.emit);
                    }
                }
            }
            MailRequest::SetHiddenFolders { paths } => {
                self.state.hidden = paths;
                if let Some(s) = self.session(true).await {
                    let _ = self.refresh_folders(&s);
                }
            }
            MailRequest::DeleteFolder { path, trash } => {
                let Some(s) = self.session(false).await else {
                    return;
                };
                let Some((_, mid)) = self.state.folders.get(&path).cloned() else {
                    self.emit(WorkerEvent::error(i18n(
                        "Could not delete folder: unknown folder",
                    )));
                    return;
                };
                // Its mail goes to Trash first: deleting the mailbox takes
                // whatever is still in it.
                let trash_mid = trash
                    .as_ref()
                    .and_then(|t| self.state.folders.get(t))
                    .map(|(_, id)| id.clone());
                let moved = match trash_mid {
                    Some(trash_mid) => jmap_all_ids_in(&s, &mid, json!({})).and_then(|ids| {
                        jmap_patch_all(&s, &ids, json!({ "mailboxIds": { trash_mid: true } }))
                    }),
                    None => Ok(()),
                };
                match moved.and_then(|()| jmap_delete_mailbox(&s, &mid)) {
                    Ok(()) => {
                        let _ = self.refresh_folders(&s);
                    }
                    Err(e) => {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not delete folder: {e}",
                            &[("e", &e)],
                        )));
                    }
                }
            }
            MailRequest::DeleteAttachment {
                message_id,
                path,
                uid,
                name,
                size,
            } => {
                let Some(s) = self.session(false).await else {
                    strip_refused(
                        &self.emit,
                        i18n("Could not reach the server"),
                        message_id,
                        name,
                        size,
                    );
                    return;
                };
                self.emit(WorkerEvent::Status(i18n("Removing the attachment…")));
                let Some((jid, blob)) = jmap_resolve(
                    &s,
                    &mut self.state,
                    &path,
                    uid,
                    now_unix(),
                    label_from_timestamp,
                ) else {
                    strip_refused(
                        &self.emit,
                        i18n("The attachment is no longer in the message on the server"),
                        message_id,
                        name,
                        size,
                    );
                    return;
                };
                let date = note_date();
                match jmap_strip_attachment_with(&s, &jid, &blob, |raw| {
                    without_attachment(raw, &name, size, &date).map_err(|e| e.text())
                }) {
                    Ok((new_id, stripped)) => {
                        let new_uid = hash_uid(&new_id);
                        self.state.uids.remove(&uid);
                        if let Some(ref c) = self.cache {
                            c.delete_message(self.account_id, &path, uid);
                            c.save_attachment_meta(self.account_id, &path, uid, &[]);
                        }
                        if let Some((fid, _)) = self.state.folders.get(&path).cloned() {
                            if let Ok(messages) = jmap_load_folder(
                                &s,
                                self.account_id,
                                fid,
                                &path,
                                self.cache.as_ref(),
                                &mut self.state,
                                now_unix(),
                                label_from_timestamp,
                            ) {
                                self.emit(WorkerEvent::Messages {
                                    folder_id: fid,
                                    messages,
                                });
                            }
                        }
                        if let Some(ref c) = self.cache {
                            cache_rewritten(c, self.account_id, &path, new_uid, &stripped);
                        }
                        self.emit(WorkerEvent::AttachmentDeleted {
                            message_id,
                            path,
                            uid,
                            new_uid: Some(new_uid),
                            name,
                            size,
                        });
                    }
                    Err(e) => {
                        strip_refused(
                            &self.emit,
                            i18n_f("Could not remove the attachment: {e}", &[("e", &e)]),
                            message_id,
                            name,
                            size,
                        );
                    }
                }
            }
            MailRequest::SaveDraft {
                mut message,
                folder_id,
                path,
                autosave,
                template,
            } => {
                message.sign = false;
                message.encrypt = false;
                restore_msgid_case(self.cache.as_ref(), &mut message);
                let email = match build_draft(&self.account, &message) {
                    Ok(e) => e,
                    Err(err) => {
                        draft_not_saved(autosave, template, err.to_string(), *message, &self.emit);
                        return;
                    }
                };
                let mid = draft_message_id(&email);
                let Some(s) = self.session(false).await else {
                    draft_not_saved(
                        autosave,
                        template,
                        i18n("Could not reach the server"),
                        *message,
                        &self.emit,
                    );
                    return;
                };
                if autosave.is_none() {
                    self.emit(WorkerEvent::Status(saving_text(template)));
                }
                if template {
                    self.ensure_mailbox(&s, &path);
                }
                let Some((listed_id, mbox_id)) = self.state.folders.get(&path).cloned() else {
                    draft_not_saved(
                        autosave,
                        template,
                        i18n("unknown folder"),
                        *message,
                        &self.emit,
                    );
                    return;
                };
                let folder_id = if template { listed_id } else { folder_id };
                let raw = with_bcc(&email.formatted(), &message.bcc);
                let res = if template {
                    jmap_import_template(&s, &mbox_id, &raw)
                } else {
                    jmap_import_draft(&s, &mbox_id, &raw)
                };
                match res {
                    Ok(_) => {
                        self.drop_draft_origin(&s, &message);
                        if let Ok(messages) = jmap_load_folder(
                            &s,
                            self.account_id,
                            folder_id,
                            &path,
                            self.cache.as_ref(),
                            &mut self.state,
                            now_unix(),
                            label_from_timestamp,
                        ) {
                            self.emit(WorkerEvent::Messages {
                                folder_id,
                                messages,
                            });
                        }
                        self.emit(WorkerEvent::DraftSaved {
                            autosave,
                            message_id: Some(mid),
                            template,
                        });
                    }
                    Err(e) => {
                        draft_not_saved(autosave, template, e, *message, &self.emit);
                    }
                }
            }
            MailRequest::Send {
                mut message,
                sent_path,
                ticket,
            } => {
                restore_msgid_case(self.cache.as_ref(), &mut message);
                if let Some(at) = message.send_at {
                    if at > now_unix() {
                        schedule_send(
                            self.cache.as_ref(),
                            self.account_id,
                            &self.account,
                            &message,
                            sent_path.as_deref(),
                            at,
                            &self.emit,
                        );
                        self.emit(WorkerEvent::SendDone {
                            ticket,
                            sent: false,
                        });
                        if let Some(s) = self.session(true).await {
                            self.drop_draft_origin(&s, &message);
                        }
                        return;
                    }
                }
                let email = match build_email(&self.account, &message) {
                    Ok(e) => e,
                    Err(err) => {
                        send_failed(
                            self.cache.as_ref(),
                            self.account_id,
                            &self.account,
                            &message,
                            sent_path.as_deref(),
                            &err.to_string(),
                            true,
                            &self.emit,
                        );
                        self.emit(WorkerEvent::SendDone {
                            ticket,
                            sent: false,
                        });
                        return;
                    }
                };
                let from = email
                    .envelope()
                    .from()
                    .map(|a| a.to_string())
                    .unwrap_or_else(|| self.account.email.clone());
                let rcpts: Vec<String> = email
                    .envelope()
                    .to()
                    .iter()
                    .map(|a| a.to_string())
                    .collect();
                let raw = with_bcc(&email.formatted(), &message.bcc);
                self.emit(WorkerEvent::Status(i18n("Sending…")));
                let online = reaches_url(&jmap_base_url(&self.account));
                let session = if online {
                    self.session(false).await
                } else {
                    None
                };
                let Some(s) = session else {
                    send_failed(
                        self.cache.as_ref(),
                        self.account_id,
                        &self.account,
                        &message,
                        sent_path.as_deref(),
                        &if online {
                            i18n("Could not reach the server")
                        } else {
                            super::offline_text()
                        },
                        false,
                        &self.emit,
                    );
                    self.emit(WorkerEvent::SendDone {
                        ticket,
                        sent: false,
                    });
                    return;
                };
                let sent_target =
                    match jmap_sent_target(&self.account, sent_path.as_deref(), &self.state) {
                        Ok(t) => t,
                        Err(e) => {
                            send_failed(
                                self.cache.as_ref(),
                                self.account_id,
                                &self.account,
                                &message,
                                sent_path.as_deref(),
                                &e,
                                false,
                                &self.emit,
                            );
                            self.emit(WorkerEvent::SendDone {
                                ticket,
                                sent: false,
                            });
                            return;
                        }
                    };
                let reply_target = reply_copy_path(
                    &self.account,
                    self.account_id,
                    self.cache.as_ref(),
                    &message.in_reply_to,
                    None,
                )
                .and_then(|p| {
                    self.state
                        .folders
                        .get(&p)
                        .map(|(fid, mid)| (*fid, p, mid.clone()))
                });

                match jmap_submit_filed(
                    &s,
                    &raw,
                    &from,
                    &rcpts,
                    &sent_target,
                    reply_target.as_ref(),
                ) {
                    Ok((email_id, fid, filed_path)) => {
                        self.mark_answered(&s, &message.in_reply_to, &message.forwards);
                        self.drop_draft_origin(&s, &message);
                        drop_superseded_outbox(
                            self.cache.as_ref(),
                            self.account_id,
                            &message,
                            &self.emit,
                        );
                        self.index_sent_copy(&s, &email_id, fid, &filed_path);
                        self.emit(WorkerEvent::Sent);
                        self.emit(WorkerEvent::SendDone { ticket, sent: true });
                    }
                    Err(e) => {
                        let refused = e.starts_with(SUBMISSION_REFUSED);
                        send_failed(
                            self.cache.as_ref(),
                            self.account_id,
                            &self.account,
                            &message,
                            sent_path.as_deref(),
                            &e,
                            refused,
                            &self.emit,
                        );
                        self.emit(WorkerEvent::SendDone {
                            ticket,
                            sent: false,
                        });
                    }
                }
            }
            MailRequest::FlushOutbox { id } => {
                let items = match self.cache.as_ref() {
                    Some(c) => due_outbox_items(c, self.account_id, id),
                    None => Vec::new(),
                };
                if items.is_empty() {
                    return;
                }
                let Some(s) = self.session(false).await else {
                    return;
                };
                self.emit(WorkerEvent::Status(i18n("Sending…")));
                let mut sent_any = false;
                for item in items {
                    let sent_target = match jmap_sent_target(
                        &self.account,
                        item.sent_path.as_deref(),
                        &self.state,
                    ) {
                        Ok(t) => t,
                        Err(e) => {
                            if let Some(ref c) = self.cache {
                                c.record_outbox_failure(item.id, &e);
                            }
                            self.emit(WorkerEvent::error(i18n_f(
                                "Still could not send “{subject}”: {e}",
                                &[("subject", &item.subject), ("e", &e)],
                            )));
                            continue;
                        }
                    };
                    let reply_id = raw_in_reply_to(&item.raw);
                    let reply_target = reply_copy_path(
                        &self.account,
                        self.account_id,
                        self.cache.as_ref(),
                        &reply_id,
                        None,
                    )
                    .and_then(|p| {
                        self.state
                            .folders
                            .get(&p)
                            .map(|(fid, mid)| (*fid, p, mid.clone()))
                    });
                    let raw = queued_with_bcc(&item.raw, &item.rcpts);
                    match jmap_submit_filed(
                        &s,
                        &raw,
                        &item.from_addr,
                        &item.rcpts,
                        &sent_target,
                        reply_target.as_ref(),
                    ) {
                        Ok((email_id, fid, filed_path)) => {
                            self.mark_answered(&s, &reply_id, &item.forwards);
                            if let Some(ref c) = self.cache {
                                c.delete_outbox(item.id);
                            }
                            self.index_sent_copy(&s, &email_id, fid, &filed_path);
                            sent_any = true;
                        }
                        Err(e) => {
                            if let Some(ref c) = self.cache {
                                c.record_outbox_failure(item.id, &e);
                            }
                            self.emit(WorkerEvent::error(i18n_f(
                                "Still could not send “{subject}”: {e}",
                                &[("subject", &item.subject), ("e", &e)],
                            )));
                            continue;
                        }
                    }
                }
                if sent_any {
                    self.emit(WorkerEvent::Sent);
                }
                emit_outbox(self.cache.as_ref(), self.account_id, &self.emit);
            }
            MailRequest::LoadOutbox => {
                emit_outbox(self.cache.as_ref(), self.account_id, &self.emit);
            }
            MailRequest::DeleteOutbox { id } => {
                delete_queued(self.cache.as_ref(), self.account_id, id, &self.emit);
            }
            MailRequest::RefreshUnread => {
                if let Some(s) = self.session(true).await {
                    self.refresh_unread(&s);
                    self.auto_empty(&s);
                    self.clean_lists(&s);
                }
            }
            MailRequest::Reconnect => {
                self.state.session = None;
                if let Some(s) = self.session(false).await {
                    let _ = self.refresh_folders(&s);
                    self.emit_identities(&s);
                    self.maybe_start_push(&s, push_tx);
                }
            }
            MailRequest::Locate { message_id } => {
                let cached_hit =
                    self.cache.as_ref().and_then(|c| {
                        c.locate_by_message_id(&message_id).into_iter().find_map(
                            |(aid, path, uid)| (aid == self.account_id).then_some((path, uid)),
                        )
                    });
                let hit = if cached_hit.is_some() {
                    cached_hit
                } else if let Some(s) = self.session(true).await {
                    jmap_locate_msgid(&s, &message_id, &mut self.state)
                        .ok()
                        .flatten()
                } else {
                    None
                };
                self.emit(WorkerEvent::Located { message_id, hit });
            }
            MailRequest::Quota => {
                let quota = if let Some(s) = self.session(true).await {
                    jmap_query_quota(&s).ok().flatten()
                } else {
                    None
                };
                self.emit(WorkerEvent::Quota(quota));
            }
            MailRequest::FindText { gen, terms, paths } => {
                let mut hits = Vec::new();
                if let Some(s) = self.session(true).await {
                    if let Ok(raw_hits) = jmap_find_text(&s, &terms, &paths, &self.state) {
                        let mut by_path: HashMap<String, Vec<u32>> = HashMap::new();
                        for (p, uid) in raw_hits {
                            by_path.entry(p).or_default().push(uid);
                        }
                        for (p, uids) in by_path {
                            let mids: HashMap<u32, String> = self
                                .cache
                                .as_ref()
                                .map(|c| {
                                    c.indexed_message_ids(self.account_id, &p, &uids)
                                        .into_iter()
                                        .collect()
                                })
                                .unwrap_or_default();
                            for uid in uids {
                                let mid = mids.get(&uid).cloned().unwrap_or_default();
                                hits.push((p.clone(), uid, mid));
                            }
                        }
                    }
                }
                self.emit(WorkerEvent::TextFound {
                    gen,
                    hits,
                    done: true,
                });
            }
            MailRequest::AskServer(ask) => {
                self.on_ask_server(ask).await;
            }
            MailRequest::ImportMail { .. } => {}
            MailRequest::ScanAttachments { folder_path } => {
                self.emit(WorkerEvent::AttachmentsScanned {
                    folder_path,
                    added: 0,
                    remaining: 0,
                });
            }
            MailRequest::LoadRelated { message_id, ids } => {
                let messages = self
                    .cache
                    .as_ref()
                    .map(|c| related_from_cache(c, self.account_id, &ids))
                    .unwrap_or_default();
                self.emit(WorkerEvent::Related {
                    message_id,
                    messages,
                });
            }
            MailRequest::LoadThreadSummaries { groups } => {
                let summaries = self
                    .cache
                    .as_ref()
                    .map(|c| thread_summaries_with_members(c, self.account_id, &groups))
                    .unwrap_or_default();
                self.emit(WorkerEvent::ThreadSummaries { summaries });
            }
            MailRequest::RefreshFlags { .. } => {
                self.emit(WorkerEvent::FlagsSynced { paths: Vec::new() });
            }
            MailRequest::Settle { path, uids } => {
                self.emit(WorkerEvent::MovesSettled { path, uids });
            }
        }
    }

    async fn on_ask_server(&mut self, ask: ServerSearch) {
        let Some(s) = self.session(true).await else {
            ask.refuse(self.account_id, "the server cannot be reached right now");
            return;
        };
        match jmap_ask_server(
            &s,
            self.account_id,
            &ask.terms,
            &ask.paths,
            ask.keep,
            self.cache.as_ref(),
            &mut self.state,
            label_from_timestamp,
        ) {
            Ok(res) => {
                let _ = ask.answer.send(ServerFound {
                    account_id: self.account_id,
                    hits: res.hits,
                    found: res.found,
                    trouble: res.trouble,
                    done: true,
                });
            }
            Err(_) => {
                ask.refuse(self.account_id, "the server did not answer the search");
            }
        }
    }
}
